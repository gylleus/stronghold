//! The graveyard's read, consult, pin and forget requests, shared by the MCP tools and the
//! control API: one parser and one implementation, answering with JSON for the API and
//! chat-ready text for MCP.

use std::time::Duration;

use serde_json::{Value, json};

pub use super::browse::{DEFAULT_LIMIT, MAX_LIMIT};

use super::browse::{self, Filter, GhostDetail, GhostLine};
use super::consult::{Consultation, Runner};
use super::epitaph::local_time;
use super::{Graveyard, Sources, default_root};
use crate::control::protocol::{ControlError, Params};
use crate::control::server::now_ms;

/// Longest question a ghost is asked, in characters.
const MAX_QUESTION: usize = 8000;
/// A consultation's deadline plus the time to unpack or restore its soul, under the control
/// client's 200 s.
const CONSULT_REPLY_TIMEOUT: Duration = Duration::from_secs(195);
/// Index and manifest reads and writes.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    List,
    Get,
    Consult,
    Pin,
    Forget,
}

/// Each request's MCP tool and control method.
const NAMES: [(Op, &str, &str); 5] = [
    (Op::List, "graveyard", "graveyard_list"),
    (Op::Get, "get_ghost", "graveyard_get"),
    (Op::Consult, "consult_ghost", "graveyard_consult"),
    (Op::Pin, "pin_ghost", "graveyard_pin"),
    (Op::Forget, "forget_ghost", "graveyard_forget"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraveyardRequest {
    List(Filter),
    Get {
        ghost_id: String,
    },
    Consult {
        ghost_id: String,
        question: String,
        model: Option<String>,
    },
    Pin {
        ghost_id: String,
        pinned: bool,
    },
    Forget {
        ghost_id: String,
        keep_epitaph: bool,
    },
}

#[cfg(test)]
mod tests;

impl GraveyardRequest {
    /// The request for MCP tool `name`; `None` for other tools.
    pub fn from_tool(name: &str, args: &Value) -> Option<Result<Self, ControlError>> {
        let (op, ..) = NAMES.iter().find(|(_, tool, _)| *tool == name)?;
        Some(Self::parse(*op, args))
    }

    /// The request for control method `method`; `None` for other methods.
    pub fn from_method(method: &str, params: &Value) -> Option<Result<Self, ControlError>> {
        let (op, ..) = NAMES.iter().find(|(.., m)| *m == method)?;
        Some(Self::parse(*op, params))
    }

    fn parse(op: Op, args: &Value) -> Result<Self, ControlError> {
        let invalid = ControlError::invalid_params;
        let p = Params::new(args);
        let ghost_id = || p.required_str("ghost_id").map(|id| id.trim().to_owned());
        let text = |key| -> Result<Option<String>, ControlError> {
            Ok(p.str(key)?
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned))
        };
        Ok(match op {
            Op::List => Self::List(Filter {
                query: text("query")?,
                repo: text("repo")?,
                since_ms: text("since")?
                    .map(|s| browse::parse_since(&s, now_ms()))
                    .transpose()
                    .map_err(invalid)?,
                cause: text("cause")?
                    .map(|c| {
                        browse::parse_cause(&c).ok_or_else(|| {
                            invalid(format!(
                                "unknown cause {c:?}; use closed, finished, worktree_removed, \
                                 vanished, aging, manual or snapshot"
                            ))
                        })
                    })
                    .transpose()?,
                limit: p
                    .usize("limit")?
                    .unwrap_or(DEFAULT_LIMIT)
                    .clamp(1, MAX_LIMIT),
            }),
            Op::Get => Self::Get {
                ghost_id: ghost_id()?,
            },
            Op::Consult => {
                let question = p.required_str("question")?.trim().to_owned();
                if question.chars().count() > MAX_QUESTION {
                    return Err(invalid(format!(
                        "the question is longer than {MAX_QUESTION} characters"
                    )));
                }
                let model = text("model")?;
                if let Some(m) = &model
                    && (m.starts_with('-') || !crate::spawn::valid_model(m))
                {
                    return Err(invalid(format!("odd model {m:?}")));
                }
                Self::Consult {
                    ghost_id: ghost_id()?,
                    question,
                    model,
                }
            }
            Op::Pin => Self::Pin {
                ghost_id: ghost_id()?,
                pinned: p
                    .bool("pinned")?
                    .ok_or_else(|| invalid("missing \"pinned\"".into()))?,
            },
            Op::Forget => Self::Forget {
                ghost_id: ghost_id()?,
                keep_epitaph: p.bool("keep_epitaph")?.unwrap_or(true),
            },
        })
    }

    /// How long the control API waits for the reply.
    pub fn reply_timeout(&self) -> Duration {
        match self {
            Self::Consult { .. } => CONSULT_REPLY_TIMEOUT,
            _ => REPLY_TIMEOUT,
        }
    }

    /// Carries the request out on the real graveyard, session dirs and CLIs. Consulting runs a
    /// model for up to three minutes: never call this on the UI thread.
    pub fn run(&self) -> Result<GraveyardReply, ControlError> {
        let root = default_root()
            .ok_or_else(|| ControlError::failed("no home directory for the graveyard"))?;
        let graveyard = Graveyard::open(root).map_err(failed)?;
        self.run_in(&graveyard, &Sources::from_env(), &Runner::from_env())
    }

    pub(crate) fn run_in(
        &self,
        graveyard: &Graveyard,
        sources: &Sources,
        runner: &Runner,
    ) -> Result<GraveyardReply, ControlError> {
        let missing = |id: &str| ControlError::not_found(format!("no ghost {id}"));
        match self {
            Self::List(filter) => graveyard
                .lines(filter)
                .map(GraveyardReply::List)
                .map_err(failed),
            Self::Get { ghost_id } => graveyard
                .detail(ghost_id)
                .map_err(failed)?
                .map(|d| GraveyardReply::Ghost(Box::new(d)))
                .ok_or_else(|| missing(ghost_id)),
            Self::Consult {
                ghost_id,
                question,
                model,
            } => graveyard
                .consult(ghost_id, question, model.as_deref(), sources, runner)
                .map_err(failed)?
                .map(GraveyardReply::Consult)
                .ok_or_else(|| missing(ghost_id)),
            Self::Pin { ghost_id, pinned } => {
                require(graveyard, ghost_id)?;
                graveyard.set_pinned(ghost_id, *pinned).map_err(failed)?;
                Ok(GraveyardReply::Pinned {
                    ghost_id: ghost_id.clone(),
                    pinned: *pinned,
                })
            }
            Self::Forget {
                ghost_id,
                keep_epitaph,
            } => {
                require(graveyard, ghost_id)?;
                graveyard.forget(ghost_id, *keep_epitaph).map_err(failed)?;
                Ok(GraveyardReply::Forgot {
                    ghost_id: ghost_id.clone(),
                    keep_epitaph: *keep_epitaph,
                })
            }
        }
    }
}

fn failed(e: anyhow::Error) -> ControlError {
    ControlError::failed(format!("{e:#}"))
}

/// Fails with not-found unless `ghost_id` is a living ghost.
fn require(graveyard: &Graveyard, ghost_id: &str) -> Result<(), ControlError> {
    if graveyard
        .list()
        .map_err(failed)?
        .iter()
        .any(|e| e.ghost_id == ghost_id)
    {
        Ok(())
    } else {
        Err(ControlError::not_found(format!("no ghost {ghost_id}")))
    }
}

/// What a request answers.
#[derive(Debug, Clone, PartialEq)]
pub enum GraveyardReply {
    List(Vec<GhostLine>),
    Ghost(Box<GhostDetail>),
    Consult(Consultation),
    Pinned {
        ghost_id: String,
        pinned: bool,
    },
    Forgot {
        ghost_id: String,
        keep_epitaph: bool,
    },
}

impl GraveyardReply {
    pub fn json(&self) -> Value {
        match self {
            Self::List(lines) => json!({"count": lines.len(), "ghosts": lines}),
            Self::Ghost(detail) => json!(detail),
            Self::Consult(consultation) => json!(consultation),
            Self::Pinned { ghost_id, pinned } => json!({"ghost_id": ghost_id, "pinned": pinned}),
            Self::Forgot {
                ghost_id,
                keep_epitaph,
            } => json!({"ghost_id": ghost_id, "forgotten": true, "epitaph_kept": keep_epitaph}),
        }
    }

    /// Chat-ready text.
    pub fn text(&self) -> String {
        match self {
            Self::List(lines) if lines.is_empty() => "No ghosts match.".into(),
            Self::List(lines) => {
                let mut out = format!("{} ghosts, newest first:", lines.len());
                for line in lines {
                    out.push('\n');
                    out.push_str(&line_text(line));
                }
                out
            }
            Self::Ghost(detail) => ghost_text(detail),
            Self::Consult(c) => consult_text(c),
            Self::Pinned { ghost_id, pinned } => {
                if *pinned {
                    format!("Pinned {ghost_id}: its soul is never pruned.")
                } else {
                    format!("Unpinned {ghost_id}: its soul is pruned with the others.")
                }
            }
            Self::Forgot {
                ghost_id,
                keep_epitaph: true,
            } => format!("Forgot the soul of {ghost_id}; its epitaph stays."),
            Self::Forgot { ghost_id, .. } => {
                format!("Forgot {ghost_id} entirely; automatic burials won't bring it back.")
            }
        }
    }
}

fn line_text(l: &GhostLine) -> String {
    let mut parts = vec![match &l.name {
        Some(name) if name != &l.label => format!("{name} ({})", l.label),
        _ => l.label.clone(),
    }];
    parts.extend(l.repo.clone());
    let outcome = l
        .outcome
        .map(|o| format!(", {}", o.verb().to_lowercase()))
        .unwrap_or_default();
    parts.push(format!(
        "died {} ({}{outcome})",
        local_time(l.died_at_ms),
        l.cause.label()
    ));
    parts.extend(l.branch.clone());
    parts.extend(l.prs.iter().map(|pr| format!("PR {pr}")));
    parts.push(
        if l.soul_kept {
            "soul kept"
        } else {
            "soul pruned"
        }
        .into(),
    );
    if l.pinned {
        parts.push("pinned".into());
    }
    if !l.headline.is_empty() {
        parts.push(format!("“{}”", l.headline));
    }
    parts.push(format!("ghost_id {}", l.ghost_id));
    format!("- {}", parts.join(" · "))
}

fn ghost_text(d: &GhostDetail) -> String {
    let g = &d.ghost;
    let soul = if g.soul_kept {
        format!("soul kept ({:.1} MB compressed)", g.soul_bytes as f64 / 1e6)
    } else {
        "soul pruned".into()
    };
    let pinned = if g.pinned { ", pinned" } else { "" };
    let mut out = format!("Ghost {}: {soul}{pinned}.\n", g.ghost_id);
    if let Some(eulogy) = &d.eulogy {
        out.push_str(&format!("\n## Eulogy\n\n{eulogy}\n"));
    }
    out.push('\n');
    out.push_str(d.epitaph.trim_end());
    out
}

fn consult_text(c: &Consultation) -> String {
    let mut out = match (&c.answer, &c.epitaph) {
        (Some(answer), _) => format!("{} answers:\n\n{answer}", c.name),
        (None, Some(epitaph)) => format!(
            "The soul of {} was pruned, so it can't be consulted. Its epitaph:\n\n{}",
            c.name,
            epitaph.trim_end()
        ),
        (None, None) => format!("{} gave no answer.", c.name),
    };
    for note in &c.notes {
        out.push_str(&format!("\n\nNote: {note}"));
    }
    out
}
