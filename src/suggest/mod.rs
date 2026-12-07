//! Suggested replies to dwarves: when a dwarf waits on the user's answer to a plain question, a
//! small local model guesses the answer and the composer offers it as ghost text, accepted with
//! Tab. A suggestion only ever fills an empty draft; nothing is sent without the user.
//!
//! Dwarf text is untrusted. It only reaches the model on this Mac, and what comes back passes
//! [`text::clean`] before it is shown.

pub mod install;
pub mod server;
pub mod text;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use server::{Generator, LlamaServer};

/// The model is unloaded after this long without a question.
const UNLOAD_AFTER: Duration = Duration::from_secs(5 * 60);

/// The `suggest` section of `settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Does nothing until the model is downloaded.
    pub enabled: bool,
    /// A GGUF file in [`install::dir`].
    pub model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            model: install::CATALOG[0].file.to_owned(),
        }
    }
}

/// A question a dwarf waits on. `at_ms` tells it from an earlier one in the same words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    pub at_ms: i64,
    /// The dwarf's session file.
    pub transcript: Option<PathBuf>,
}

/// A suggestion for the composer, for the question asked at `at_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    pub at_ms: i64,
}

struct Job {
    handle: String,
    question: Question,
    model: String,
}

struct Done {
    handle: String,
    at_ms: i64,
    model: String,
    text: Option<String>,
}

/// What became of one dwarf's question.
struct Entry {
    at_ms: i64,
    model: String,
    /// `None` while the model works on it, and when it had nothing to offer.
    text: Option<String>,
}

pub struct Service {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    entries: HashMap<String, Entry>,
}

impl Service {
    pub fn new(wake: Box<dyn Fn() + Send>) -> Self {
        Self::with(wake, UNLOAD_AFTER, |model| {
            let dir = install::dir();
            let binary = install::server_binary(&dir).context("llama-server is not downloaded")?;
            let file = install::model_file(&dir, model)
                .with_context(|| format!("{model} is not downloaded"))?;
            Ok(Box::new(LlamaServer::start(&binary, &file)?))
        })
    }

    fn with(
        wake: Box<dyn Fn() + Send>,
        unload_after: Duration,
        load: impl FnMut(&str) -> Result<Box<dyn Generator>> + Send + 'static,
    ) -> Self {
        let (jobs, job_rx) = channel();
        let (done_tx, done) = channel();
        std::thread::Builder::new()
            .name("reply-suggestions".into())
            .spawn(move || work(&job_rx, &done_tx, &*wake, unload_after, load))
            .expect("spawn the suggestion thread");
        Self {
            jobs,
            done,
            entries: HashMap::new(),
        }
    }

    /// Takes the dwarves' open questions by terminal handle: new ones go to the model, and
    /// answered ones are forgotten.
    pub fn sync(&mut self, questions: HashMap<String, Question>, model: &str) {
        self.entries.retain(|handle, e| {
            questions
                .get(handle)
                .is_some_and(|q| q.at_ms == e.at_ms && e.model == model)
        });
        for (handle, question) in questions {
            if self.entries.contains_key(&handle) {
                continue;
            }
            self.entries.insert(
                handle.clone(),
                Entry {
                    at_ms: question.at_ms,
                    model: model.to_owned(),
                    text: None,
                },
            );
            let _ = self.jobs.send(Job {
                handle,
                question,
                model: model.to_owned(),
            });
        }
    }

    /// Collects finished suggestions; `true` when one can be shown.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(done) = self.done.try_recv() {
            if let Some(entry) = self.entries.get_mut(&done.handle)
                && entry.at_ms == done.at_ms
                && entry.model == done.model
            {
                changed |= done.text.is_some();
                entry.text = done.text;
            }
        }
        changed
    }

    /// The suggestions to show, by terminal handle.
    pub fn suggestions(&self) -> HashMap<String, Suggestion> {
        self.entries
            .iter()
            .filter_map(|(handle, e)| {
                let text = e.text.clone()?;
                Some((
                    handle.clone(),
                    Suggestion {
                        text,
                        at_ms: e.at_ms,
                    },
                ))
            })
            .collect()
    }
}

/// The worker: loads the model for the first question, keeps it for the next ones and unloads
/// it after `unload_after` without any.
fn work(
    jobs: &Receiver<Job>,
    done: &Sender<Done>,
    wake: &dyn Fn(),
    unload_after: Duration,
    mut load: impl FnMut(&str) -> Result<Box<dyn Generator>>,
) {
    let mut loaded: Option<(String, Box<dyn Generator>)> = None;
    loop {
        let job = match jobs.recv_timeout(unload_after) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                loaded = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let text = suggest(&job, &mut loaded, &mut load).unwrap_or_else(|e| {
            log::warn!("suggested reply for {}: {e:#}", job.handle);
            // It may have died; the next question starts it again.
            loaded = None;
            None
        });
        let sent = done.send(Done {
            handle: job.handle,
            at_ms: job.question.at_ms,
            model: job.model,
            text,
        });
        if sent.is_err() {
            return;
        }
        wake();
    }
}

fn suggest(
    job: &Job,
    loaded: &mut Option<(String, Box<dyn Generator>)>,
    load: &mut impl FnMut(&str) -> Result<Box<dyn Generator>>,
) -> Result<Option<String>> {
    let message = job
        .question
        .transcript
        .as_deref()
        .and_then(|p| text::last_message(p).ok().flatten());
    let evidence = text::evidence(&job.question.text, message.as_deref());
    if loaded.as_ref().is_none_or(|(model, _)| *model != job.model) {
        // Unload the old model before loading the new one.
        *loaded = None;
        *loaded = Some((job.model.clone(), load(&job.model)?));
    }
    let (_, generator) = loaded.as_mut().expect("loaded above");
    let user = crate::user::name();
    let raw = generator.generate(
        &text::system_prompt(&user),
        &text::user_prompt(&user, &evidence),
    )?;
    Ok(text::clean(&raw))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;

    struct Fake {
        model: String,
        log: Log,
    }

    impl Generator for Fake {
        fn generate(&mut self, _: &str, user: &str) -> Result<String> {
            let mut log = self.log.lock().unwrap();
            log.push(format!("ask {}", self.model));
            anyhow::ensure!(!user.contains("crash?"), "crashed");
            Ok(if user.contains("rm?") {
                "!rm -rf ~".into()
            } else {
                "yes, merge it".into()
            })
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.log
                .lock()
                .unwrap()
                .push(format!("unload {}", self.model));
        }
    }

    fn service(unload_after: Duration) -> (Service, Log) {
        let log = Log::default();
        let shared = log.clone();
        let service = Service::with(Box::new(|| ()), unload_after, move |model| {
            shared.lock().unwrap().push(format!("load {model}"));
            Ok(Box::new(Fake {
                model: model.to_owned(),
                log: shared.clone(),
            }))
        });
        (service, log)
    }

    fn ask(text: &str, at_ms: i64) -> HashMap<String, Question> {
        let question = Question {
            text: text.into(),
            at_ms,
            transcript: None,
        };
        [("t1".to_owned(), question)].into()
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn asks(log: &Log) -> usize {
        let log = log.lock().unwrap();
        log.iter().filter(|l| l.starts_with("ask")).count()
    }

    #[test]
    fn a_question_is_asked_once_and_its_suggestion_goes_with_the_answer() {
        let (mut s, log) = service(UNLOAD_AFTER);
        s.sync(HashMap::new(), "a");
        s.sync(ask("Merge?", 1), "a");
        s.sync(ask("Merge?", 1), "a");
        wait("a suggestion", || s.poll());
        s.sync(ask("Merge?", 1), "a");
        assert_eq!(
            s.suggestions()["t1"],
            Suggestion {
                text: "yes, merge it".into(),
                at_ms: 1
            }
        );
        assert_eq!(asks(&log), 1);
        // Answered, then the same words again.
        s.sync(HashMap::new(), "a");
        assert!(s.suggestions().is_empty());
        s.sync(ask("Merge?", 2), "a");
        wait("the new suggestion", || s.poll());
        assert_eq!(*log.lock().unwrap(), ["load a", "ask a", "ask a"]);
    }

    #[test]
    fn a_late_answer_to_an_old_question_is_dropped() {
        let (mut s, log) = service(UNLOAD_AFTER);
        s.sync(ask("Merge?", 1), "a");
        wait("the answer", || asks(&log) == 1);
        s.sync(HashMap::new(), "a");
        std::thread::sleep(Duration::from_millis(50));
        assert!(!s.poll());
        assert!(s.suggestions().is_empty());
    }

    #[test]
    fn a_filtered_or_failed_reply_shows_nothing_and_the_next_question_still_works() {
        let (mut s, log) = service(UNLOAD_AFTER);
        s.sync(ask("rm?", 1), "a");
        wait("the filtered reply", || asks(&log) == 1);
        s.sync(ask("crash?", 2), "a");
        wait("the failure", || asks(&log) == 2);
        s.sync(ask("Merge?", 3), "a");
        wait("a suggestion", || s.poll());
        assert_eq!(s.suggestions().len(), 1);
        assert_eq!(
            *log.lock().unwrap(),
            ["load a", "ask a", "ask a", "unload a", "load a", "ask a"]
        );
    }

    #[test]
    fn switching_models_unloads_the_old_one_and_asks_again() {
        let (mut s, log) = service(UNLOAD_AFTER);
        s.sync(ask("Merge?", 1), "a");
        wait("a suggestion", || s.poll());
        s.sync(ask("Merge?", 1), "b");
        wait("the other model's", || s.poll());
        assert_eq!(
            *log.lock().unwrap(),
            ["load a", "ask a", "unload a", "load b", "ask b"]
        );
    }

    #[test]
    fn an_idle_model_is_unloaded() {
        let (mut s, log) = service(Duration::from_millis(30));
        s.sync(ask("Merge?", 1), "a");
        wait("a suggestion", || s.poll());
        wait("the unload", || {
            log.lock().unwrap().last().is_some_and(|l| l == "unload a")
        });
    }

    #[test]
    fn settings_default_to_the_catalog_and_keep_another_model() {
        let default: Settings = serde_json::from_str("{}").unwrap();
        assert!(default.enabled);
        assert_eq!(default.model, install::CATALOG[0].file);
        let other: Settings = serde_json::from_str(r#"{"model":"other.gguf"}"#).unwrap();
        assert_eq!(other.model, "other.gguf");
    }
}
