use std::path::PathBuf;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use super::{Cache, TIMEOUT, fetch};
use crate::orca::OrcaClient;
use crate::poller::Repaint;

const INTERVAL: Duration = Duration::from_secs(300);

pub struct Update {
    pub cache: Option<Cache>,
    pub error: Option<String>,
}

pub struct LinearPoller {
    refresh: Sender<()>,
    updates: Receiver<Update>,
}

impl LinearPoller {
    pub fn spawn(path: PathBuf, repaint: Repaint) -> Self {
        Self::start(path, repaint, INTERVAL, || {
            fetch(&OrcaClient::new().timeout(TIMEOUT))
        })
    }

    fn start(
        path: PathBuf,
        repaint: Repaint,
        interval: Duration,
        fetch: impl Fn() -> Result<Vec<super::Issue>, String> + Send + 'static,
    ) -> Self {
        let (refresh, requests) = crossbeam_channel::bounded(1);
        let (tx, updates) = crossbeam_channel::unbounded();
        let errors = tx.clone();
        let repaint: std::sync::Arc<dyn Fn() + Send + Sync> = repaint.into();
        let on_error = repaint.clone();
        let started = std::thread::Builder::new()
            .name("linear-poller".into())
            .spawn(move || {
                loop {
                    let update = match fetch() {
                        Ok(issues) => {
                            log::debug!("linear: fetched {} active issues", issues.len());
                            let cache = Cache {
                                issues,
                                fetched_at_ms: Some(crate::control::server::now_ms()),
                            };
                            let error = cache
                                .save(&path)
                                .err()
                                .map(|_| "Could not save the Linear cache".into());
                            Update {
                                cache: Some(cache),
                                error,
                            }
                        }
                        Err(error) => Update {
                            cache: None,
                            error: Some(error),
                        },
                    };
                    if tx.send(update).is_err() {
                        return;
                    }
                    repaint();
                    // Requests arriving during this fetch are already satisfied by it.
                    while requests.try_recv().is_ok() {}
                    match requests.recv_timeout(interval) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
        if started.is_err() {
            let _ = errors.send(Update {
                cache: None,
                error: Some("Could not start the Linear background reader".into()),
            });
            on_error();
        }
        Self { refresh, updates }
    }

    pub fn refresh(&self) {
        let _ = self.refresh.try_send(());
    }

    pub fn updates(&self) -> impl Iterator<Item = Update> + '_ {
        self.updates.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn starts_refreshes_keeps_cache_on_error_and_stops_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("linear.json");
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let poller = LinearPoller::start(
            path.clone(),
            Box::new(|| {}),
            Duration::from_millis(100),
            move || {
                if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                    Ok(vec![])
                } else {
                    Err("offline".into())
                }
            },
        );
        assert!(
            poller
                .updates
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .cache
                .is_some()
        );
        let saved = Cache::load(&path).unwrap();
        std::thread::sleep(Duration::from_millis(10));
        poller.refresh();
        let failed = poller.updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(failed.cache.is_none());
        assert_eq!(failed.error.as_deref(), Some("offline"));
        assert_eq!(Cache::load(&path).unwrap(), saved);
        assert!(poller.updates.recv_timeout(Duration::from_secs(2)).is_ok());
        drop(poller);
        std::thread::sleep(Duration::from_millis(30));
        let stopped = calls.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(calls.load(Ordering::SeqCst), stopped);
    }
}
