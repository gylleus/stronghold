//! Exercise the real Messages action worker in a disposable Orca worktree.
//! Start each CLI in a fresh <worktree>/.messages-live/<claude|codex>.
//! Create a data subdirectory there and export STRONGHOLD_DATA_DIR=$PWD/data
//! to the CLI (including hooks/stronghold-session-hook.sh on Claude SessionStart).
//! Use that same absolute path for this example. Supply the newly created
//! handle and incarnation from Orca. Never use a regular workspace.
//!
//! cargo run --example messages_live -- HANDLE INCARNATION start
//! In a fresh scratch directory use comment to create a disposable owner
//! and board and check one answer through both thread views. To test a
//! waiting comment, run comment-todo instead. Restart the CLI in the same
//! terminal with a new session and run comment-activate.
//! Then run one, picture, busy (during a sleep), menu (in /model), draft
//! (with unsubmitted text) and restart. After each hold clear the obstruction
//! manually and run resume. For restart kill the process at "kill now" then
//! run resume after the retry deadline (15s Claude, 120s Codex). No automatic keys or menu answers.
//! For a Codex ambiguity test, run start, create and close a second Codex
//! in the same scratch worktree, then run anyway and resume as two processes.
//! Use pair during a long tool call to check two replies in one turn.
//! During nested claude -p run one. For interrupt, press Escape during
//! the sleep and submit an unrelated prompt. For raised, run pending,
//! close the disposable Codex and resume it in a new terminal. After a
//! long turn run raised on the new handle in that same scratch folder.
//! Use pending before closing a test terminal and replacement on its new,
//! still unprompted successor. Neither of these two modes types anything.
//! The separate "ambiguity" command prints aggregate counts from metadata
//! without a data directory, screen reads or terminal input.
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use stronghold::{
    actions::{Action, ActionExecutor, OrcaExecutor},
    clan::ClanData,
    claude::{self, SessionLocator, SubagentWatcher, TurnTracker, UsageTracker},
    codex::{self, CodexTracker},
    control::server::now_ms,
    messages::{Fleet, KARL, Plan, Poller, Sessions, Stage, Store},
    orca::{AgentIdentity, OrcaClient},
};

fn picture(store: &Store) -> Result<PathBuf> {
    // Deliberately omit the answer from both the prompt and the file name.
    let img = image::RgbImage::from_fn(320, 180, |x, y| {
        image::Rgb(
            if (x as i32 - 80).pow(2) + (y as i32 - 90).pow(2) < 60 * 60 {
                [240, 30, 30]
            } else if (180..300).contains(&x) && (30..150).contains(&y) {
                [20, 60, 225]
            } else {
                [255, 255, 255]
            },
        )
    });
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(store.attach_bytes(png.get_ref(), "png")?)
}

fn ambiguity(client: &OrcaClient) -> Result<()> {
    let mut list = client.terminal_list()?;
    ensure!(!list.truncated, "incomplete terminal list");
    let mut processes = client.agent_observations(&list.terminals)?;
    for t in &mut list.terminals {
        (t.agent_process, t.agent_started_ms) = processes.remove(&t.handle).unwrap_or_default();
    }
    list.terminals
        .retain(|t| t.connected && t.effective_identity() == Some(&AgentIdentity::Codex));
    let terms = &list.terminals;
    let recent = codex::RolloutLocator::new(codex::default_sessions_root())
        .recent(now_ms() - claude::sessions::RECENT_WINDOW_MS);
    let matches = Sessions::scan(terms, Path::new(""), recent);
    let ambiguous = matches.ambiguous.len();
    let shared = terms
        .iter()
        .filter(|t| {
            t.worktree_path.is_some()
                && terms
                    .iter()
                    .any(|other| other.handle != t.handle && other.worktree_path == t.worktree_path)
        })
        .count();
    println!(
        "{} connected Codex, {} unique, {ambiguous} ambiguous, {} unmapped, {shared} in shared worktrees",
        terms.len(),
        matches.verified.len(),
        terms.len() - matches.verified.len() - ambiguous
    );
    Ok(())
}

fn target(
    client: &OrcaClient,
    handle: &str,
    incarnation: &str,
    dir: &Path,
    case: &str,
) -> Result<Fleet> {
    let mut list = client.terminal_list()?;
    ensure!(!list.truncated, "incomplete terminal list");
    let t = list
        .terminals
        .iter_mut()
        .find(|t| t.handle == handle)
        .context("terminal missing")?;
    ensure!(
        t.incarnation_id.as_deref() == Some(incarnation),
        "changed incarnation"
    );
    (t.agent_process, t.agent_started_ms) = client
        .agent_observations(std::slice::from_ref(t))?
        .remove(handle)
        .context("missing process")?;
    let agent = t.effective_identity().context("missing agent")?;
    let root = Path::new(t.worktree_path.as_deref().context("no worktree")?);
    ensure!(
        dir == root
            .join(".messages-live")
            .join(agent.as_str())
            .join("data"),
        "wrong test folder"
    );
    let now = now_ms();
    let mut recent = vec![];
    let mut sessions = match agent {
        AgentIdentity::Claude => claude::worker::collect(
            &SessionLocator::default(),
            &mut SubagentWatcher::new(),
            &mut UsageTracker::new(),
            &mut TurnTracker::new(),
            std::slice::from_ref(t),
            &claude::hook::load_hook_mappings(&dir.join(claude::hook::SESSION_MAP_FILE)),
            now,
        ),
        AgentIdentity::Codex => {
            let mut data = claude::ClaudeData::default();
            data.identity_terminals = vec![t.clone()];
            (data.codex, recent) = CodexTracker::new(codex::default_sessions_root())
                .refresh_with_rollouts(std::slice::from_ref(t), now);
            data
        }
        _ => bail!("unsupported test agent"),
    };
    sessions.message_sessions = Sessions::scan(
        std::slice::from_ref(t),
        &dir.join(claude::hook::SESSION_MAP_FILE),
        recent,
    );
    sessions.apply_identities(std::slice::from_mut(t));
    if case == "replacement" {
        ensure!(
            !sessions.message_sessions.verified.contains_key(handle),
            "a stale rollout was accepted"
        );
    } else if sessions.message_sessions.ambiguous.contains(handle) {
        ensure!(
            matches!(case, "anyway" | "resume" | "pending"),
            "session ambiguous"
        );
    } else {
        ensure!(case != "anyway", "expected ambiguous Codex sessions");
        let (_, path) = sessions
            .message_sessions
            .verified
            .get(handle)
            .context("session missing")?;
        eprintln!("transcript {}", path.display());
        if case == "raised" {
            let display = sessions
                .codex
                .get(handle)
                .context("missing display session")?;
            ensure!(
                display.rollout.rollout.path == *path && display.usage.is_some(),
                "chat or usage missing"
            );
            let log = std::fs::read_to_string(path)?;
            let pos = log
                .rfind("\"type\":\"task_started\"")
                .context("missing turn start")?;
            ensure!(log.len() - pos > 512 * 1024, "turn too short");
            eprintln!(
                "display, usage and delivery agree, {} bytes after task_started",
                log.len() - pos
            );
        }
    }
    let data = ClanData {
        terminals: vec![t.clone()],
        terminals_polled_at_ms: Some(now),
        fresh_at_ms: Some(now),
        ..Default::default()
    };
    Ok(Fleet::capture(&data, &sessions, now))
}

fn main() -> Result<()> {
    let client = OrcaClient::new().without_sender_identity();
    if env::args().skip(1).eq(["ambiguity"]) {
        return ambiguity(&client);
    }
    let [handle, incarnation, case]: [String; 3] = env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected HANDLE INCARNATION CASE"))?;
    let dir = PathBuf::from(env::var("STRONGHOLD_DATA_DIR")?).canonicalize()?;
    ensure!(
        dir == claude::hook::data_dir().canonicalize()?,
        "data mismatch"
    );
    let fleet = target(&client, &handle, &incarnation, &dir, &case)?;
    let store = Store::new(&dir);
    let node = format!("term:{handle}");
    let view = store.read()?;
    if case == "replacement" {
        let pending = view.messages.last().context("missing pending message")?;
        ensure!(
            pending.from == KARL && pending.to != node,
            "expected another terminal"
        );
        ensure!(
            Poller::default().poll(&store, &fleet, now_ms())?.is_empty(),
            "planned a foreign send"
        );
        let v = store.read()?;
        ensure!(
            v.latest(&pending.to) == pending.to && v.deliveries[&pending.id].attempts == 0,
            "linked or typed into replacement"
        );
        println!("replacement has no session, pending reply stays on original terminal");
        return Ok(());
    }
    if case == "raised" {
        use stronghold::risen::{FILE, RisenAgent, Risings};
        let pending = view.messages.last().context("missing pending")?;
        ensure!(
            pending.from == KARL
                && pending.to != node
                && pending.text == "Respond only LIVE-PENDING",
            "expected pending reply in old terminal"
        );
        Risings::load(dir.join(FILE))
            .mark(RisenAgent {
                node_id: node.clone(),
                handle: handle.clone(),
                ghost_id: String::new(),
                original_node_id: pending.to.clone(),
                name: String::new(),
                label: String::new(),
                risen_at_ms: now_ms(),
                died_at_ms: 0,
                marked_at_ms: 0,
            })
            .map_err(anyhow::Error::msg)?;
    }
    if case == "comment-activate" {
        use stronghold::board::{Actor, BOARD_FILE, Board, CardId};
        let path = dir.join(BOARD_FILE);
        let mut board = Board::load(&path).map_err(anyhow::Error::msg)?;
        let card = board.card(CardId(1)).context("missing test card")?;
        let [m] = view.messages.as_slice() else {
            bail!("expected a single test comment")
        };
        ensure!(
            card.lane == "todo"
                && card.title == "Delivery test"
                && card.owner.as_ref().and_then(|o| o.terminal.as_ref()) == Some(&handle)
                && m.kind == "comment"
                && m.card.as_deref() == Some("B-1")
                && m.to.is_empty()
                && m.text == "Respond only LIVE-COMMENT",
            "expected the waiting test comment"
        );
        let original = view.session(&node).context("missing original session")?;
        ensure!(
            Poller::default().poll(&store, &fleet, now_ms())?.is_empty(),
            "sent on To do"
        );
        let held = store.read()?;
        ensure!(
            held.session(&node).is_some_and(|s| s != original)
                && held.deliveries[&m.id].stage == Stage::ToDo
                && held.deliveries[&m.id].attempts == 0,
            "restart the CLI with a fresh session"
        );
        println!("Fresh CLI, still To do, no attempts. Moving to In progress.");
        board
            .move_card(CardId(1), "in_progress", None, Actor::User, now_ms())
            .map_err(anyhow::Error::msg)?;
        board.save(&path)?;
    } else {
        ensure!(
            case == "raised" || view.messages.iter().all(|m| m.dwarf() == node),
            "foreign messages in test directory"
        );
        ensure!(
            matches!(case.as_str(), "resume" | "raised")
                || view.messages.iter().filter(|m| m.from == KARL).all(|m| view
                    .deliveries
                    .get(&m.id)
                    .is_some_and(|d| d.stage == Stage::Answered)),
            "resume the previous delivery first"
        );
    }
    let now = now_ms();
    let m = match case.as_str() {
        "comment" | "comment-todo" => {
            use stronghold::board::{Actor, BOARD_FILE, Board, CardDraft, Owner};
            let path = dir.join(BOARD_FILE);
            ensure!(
                !path.try_exists()? && !path.with_extension("json.tmp").try_exists()?,
                "expected a fresh disposable board"
            );
            let mut board = Board::default();
            let id = board
                .create(
                    CardDraft {
                        title: "Delivery test".into(),
                        lane: if case == "comment-todo" {
                            "todo"
                        } else {
                            "in_progress"
                        }
                        .into(),
                        ..Default::default()
                    },
                    Actor::User,
                    now,
                )
                .map_err(anyhow::Error::msg)?;
            board
                .assign(
                    id,
                    Some(Owner {
                        name: "Delivery test".into(),
                        terminal: Some(handle.clone()),
                    }),
                    Actor::User,
                    now,
                )
                .map_err(anyhow::Error::msg)?;
            board.save(&path)?;
            let m = store.comment(&id.to_string(), "Respond only LIVE-COMMENT", vec![], now)?;
            ensure!(m.to.is_empty(), "comment already addressed");
            if case == "comment-todo" {
                ensure!(
                    Poller::default().poll(&store, &fleet, now_ms())?.is_empty(),
                    "sent on To do"
                );
                let held = store.read()?;
                ensure!(
                    held.deliveries[&m.id].stage == Stage::ToDo
                        && held.deliveries[&m.id].attempts == 0,
                    "expected To do hold"
                );
                println!("Held on To do, no attempts. Restart the CLI and run comment-activate.");
                return Ok(());
            }
            m
        }
        "start" => store.send(
            &node,
            "Respond with exactly the question: Ready for delivery?",
            vec![],
            now,
        )?,
        "pending" | "pair" => {
            let parent = view
                .messages
                .iter()
                .rev()
                .find(|m| m.from == node)
                .context("run start first")?;
            if case == "pending" {
                store.reply(&parent.id, "Respond only LIVE-PENDING", vec![], now)?;
                return Ok(());
            }
            store.reply(
                &parent.id,
                "First of two instructions. Reply to both together with LIVE-BOTH.",
                vec![],
                now,
            )?;
            store.reply(
                &parent.id,
                "Second instruction. Respond only LIVE-BOTH",
                vec![],
                now,
            )?
        }
        "one" | "picture" | "anyway" => {
            let parent = view
                .messages
                .iter()
                .rev()
                .find(|m| m.from == node)
                .context("run start first")?;
            if case != "picture" {
                store.reply(&parent.id, "Respond with exactly LIVE-ONE", vec![], now)?
            } else {
                let prompt = "Open the PNG below with your image reading tool.\n\
                              Name each shape and its color from left to right.\n\
                              Answer on one line beginning LIVE-PICTURE.";
                store.reply(&parent.id, prompt, vec![picture(&store)?], now)?
            }
        }
        "interrupt" => store.send(
            &node,
            "Run sleep 45 with Bash before replying LIVE-INTERRUPT",
            vec![],
            now,
        )?,
        "resume" | "raised" | "comment-activate" => view
            .messages
            .iter()
            .rev()
            .find(|m| m.from == KARL)
            .context("no outgoing message")?
            .clone(),
        "busy" | "draft" | "menu" | "restart" => store.send(
            &node,
            &format!("Respond only LIVE-{}", case.to_ascii_uppercase()),
            vec![],
            now,
        )?,
        _ => bail!("unknown case"),
    };
    let executor = OrcaExecutor::new(client);
    let mut poller = Poller::default();
    let started = Instant::now();
    let mut last = None;
    while started.elapsed() < Duration::from_secs(150) {
        for plan in poller.poll(&store, &fleet, now_ms())? {
            ensure!(case != "anyway", "unexpected send before approval");
            let Plan::Send(envelope) = plan else {
                bail!("unexpected wake")
            };
            ensure!(
                envelope.target.handle == handle && envelope.target.incarnation_id == incarnation,
                "foreign target"
            );
            executor
                .execute(&Action::Deliver(envelope))
                .map_err(anyhow::Error::msg)?;
        }
        let v = store.read()?;
        if case == "pair" && !v.deliveries.contains_key(&m.id) {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        let d = v.deliveries.get(&m.id).context("no delivery")?;
        if last != Some(d.stage) {
            eprintln!(
                "{} {:?}, attempts {}, read {:?}",
                m.id, d.stage, d.attempts, d.read_at_ms
            );
            last = Some(d.stage);
        }
        if case == "anyway" {
            ensure!(d.can_send_anyway(), "no actionable hold");
            store.send_anyway(&m.id, now_ms())?;
            ensure!(
                store.send_anyway(&m.id, now_ms()).is_err(),
                "accepted two clicks"
            );
            println!("{} approved once, run resume", m.id);
            return Ok(());
        }
        if case == "restart" && d.stage == Stage::Sent {
            eprintln!("kill now, pid {}", std::process::id());
            loop {
                std::thread::park();
            }
        }
        if matches!(case.as_str(), "menu" | "draft") {
            let expected = if case == "menu" {
                Stage::Prompt
            } else {
                Stage::Draft
            };
            ensure!(
                d.stage == expected && d.read_at_ms.is_none(),
                "expected {expected:?}"
            );
            return Ok(());
        }
        match d.stage {
            Stage::Answered => {
                ensure!(d.read_at_ms.is_some(), "no read receipt");
                if case == "pair" {
                    let first = &v.messages[view.messages.len()];
                    ensure!(
                        v.deliveries[&first.id].stage == Stage::Answered
                            && v.messages
                                .iter()
                                .filter(|a| a.from == node
                                    && a.at_ms >= now
                                    && a.text.trim() == "LIVE-BOTH")
                                .count()
                                == 1,
                        "expected one closing message for two replies"
                    );
                    println!("{} and {} answered together", first.id, m.id);
                    return Ok(());
                }
                let mut children = v
                    .messages
                    .iter()
                    .filter(|p| p.reply_to.as_ref() == Some(&m.id));
                let child = children.next().context("missing child")?;
                ensure!(
                    children.next().is_none() && v.latest(&child.from) == node,
                    "unexpected answers"
                );
                if matches!(case.as_str(), "comment" | "comment-activate") {
                    let thread = v.card_thread("B-1");
                    ensure!(
                        d.attempts == 1
                            && thread.len() == 2
                            && thread[0].to == node
                            && thread[1] == child
                            && v.threads(&node).iter().any(|t| t.messages == thread),
                        "expected one matching card and dwarf thread"
                    );
                    println!("B-1 and the recipient share one thread");
                }
                println!("{} -> {}: {}", m.id, child.id, child.text);
                let answer = child.text.to_ascii_lowercase();
                if m.attachments.is_empty() {
                    let expected = m
                        .text
                        .split_once(": ")
                        .map(|(_, question)| question)
                        .or_else(|| m.text.split_whitespace().last())
                        .context("empty prompt")?;
                    ensure!(child.text.trim() == expected, "unexpected answer");
                } else {
                    ensure!(
                        answer.starts_with("live-picture")
                            && answer.contains("red circle")
                            && answer.contains("blue square"),
                        "unexpected picture answer"
                    );
                }
                return Ok(());
            }
            Stage::Interrupted if case == "interrupt" => {
                ensure!(
                    !v.messages.iter().any(|a| v.answers(a, &m.id)),
                    "unexpected answer"
                );
                return Ok(());
            }
            Stage::Interrupted
            | Stage::NoReceipt
            | Stage::MultipleReceipts
            | Stage::Unverified
            | Stage::Dead
            | Stage::Lost
            | Stage::Prompt
            | Stage::Draft => bail!("delivery stopped at {:?}", d.stage),
            _ => std::thread::sleep(Duration::from_millis(450)),
        }
    }
    bail!("timeout")
}
