//! Keep session reads, history reconciliation and message fsyncs off egui.
//! Only the app wakes parked dwarves and queues actions on the shared runner.
use super::{NodeId, StrongholdApp, now_ms};
use crate::{
    actions::{Action, ActionResult},
    messages::{Fleet, Plan, Store},
};
use crossbeam_channel::{Receiver, Sender};
use std::path::PathBuf;

pub(super) struct Correspondence {
    next: i64,
    polls: Sender<Fleet>,
    plans: Receiver<Plan>,
    chats: Sender<Chat>,
}

struct Chat {
    handle: String,
    text: String,
    at: i64,
    session: Option<(String, PathBuf)>,
}

impl Correspondence {
    pub fn new(dir: PathBuf) -> Self {
        let (polls, rx) = crossbeam_channel::bounded::<Fleet>(1);
        let (tx, plans) = crossbeam_channel::unbounded();
        let (chats, chat) = crossbeam_channel::unbounded::<Chat>();
        std::thread::spawn(move || {
            let store = Store::new(&dir);
            let mut poller = crate::messages::Poller::default();
            while let Ok(fleet) = rx.recv() {
                for c in chat.try_iter() {
                    if let Err(e) = store.chat(&c.handle, &c.text, c.at, c.session) {
                        log::warn!("saving Chat reply: {e}")
                    }
                }
                match poller.poll(&store, &fleet, now_ms()) {
                    Ok(batch) => {
                        for plan in batch {
                            if tx.send(plan).is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) => log::warn!("polling messages: {e}"),
                }
            }
        });
        Self {
            next: 0,
            polls,
            plans,
            chats,
        }
    }
}
impl StrongholdApp {
    pub(super) fn poll_correspondence(&mut self) {
        while let Ok(plan) = self.correspondence.plans.try_recv() {
            match plan {
                Plan::Wake(node) => {
                    self.wake_for_message(&node);
                }
                Plan::Send(envelope) => {
                    let h = &envelope.target.handle;
                    if !self.parking.is_parked(&NodeId::terminal(h))
                        && !self.input.text_pending(h)
                        && !self.control.typing_pending(h)
                    {
                        self.actions.submit(Action::Deliver(envelope));
                    }
                }
            }
        }
        let now = now_ms();
        if now < self.correspondence.next {
            return;
        }
        self.correspondence.next = now + 1000;
        let (Some(data), Some(claude)) = (&self.data, &self.claude_data) else {
            return;
        };
        let mut fleet = Fleet::capture(data, claude, now);
        fleet.owners = self
            .snapshot
            .iter()
            .flat_map(|s| &s.nodes)
            .filter(|n| {
                n.live
                    && !n.is_history()
                    && matches!(
                        n.kind,
                        crate::model::NodeKind::Terminal
                            | crate::model::NodeKind::Coordinator
                            | crate::model::NodeKind::Worker
                    )
            })
            .filter_map(crate::board::Owner::of)
            .collect();
        for t in &fleet.terminals {
            let h = &t.handle;
            if self.parking.is_parked(&NodeId::terminal(h)) {
                fleet.parked.insert(h.clone());
            }
            if self.input.text_pending(h) || self.control.typing_pending(h) {
                fleet.busy_input.insert(h.clone());
            }
        }
        let _ = self.correspondence.polls.try_send(fleet);
    }
    pub(super) fn record_chat(&self, result: &ActionResult) {
        let Action::CheckedSend { handle, inputs, .. } = &result.action else {
            return;
        };
        let [input] = inputs.as_slice() else { return };
        let Some(text) = input
            .text
            .as_deref()
            .filter(|s| input.enter && !s.trim().is_empty() && !s.starts_with('!'))
        else {
            return;
        };
        let Some((_, at)) = self
            .input
            .text_sends(handle)
            .find(|(id, _)| *id == result.id)
        else {
            return;
        };
        let session = self
            .data
            .as_ref()
            .zip(self.claude_data.as_ref())
            .and_then(|(data, claude)| Fleet::capture(data, claude, at).sessions.remove(handle));
        let _ = self.correspondence.chats.send(Chat {
            handle: handle.clone(),
            text: text.into(),
            at,
            session,
        });
    }
}
