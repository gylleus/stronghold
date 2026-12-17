//! Card threads are views of the same messages as dwarf threads. Only
//! comments defer addressing until delivery. Replies keep their recipient.
use super::*;
use crate::board::CardId;

impl Store {
    /// Save a comment even on an inactive or unassigned card. The first
    /// delivery reservation records its recipient in Message::to.
    pub fn comment(
        &self,
        card: &str,
        text: &str,
        attachments: Vec<PathBuf>,
        at_ms: i64,
    ) -> io::Result<Message> {
        let id = card.parse::<CardId>().map_err(io::Error::other)?;
        self.outgoing(Message {
            at_ms,
            kind: "comment".into(),
            card: Some(id.to_string()),
            text: text.into(),
            attachments,
            ..Default::default()
        })
    }
}

impl Snapshot {
    /// One chronological list, including an answer shared by several threads
    /// or a report attributed to a different, more recently claimed card.
    pub fn card_thread(&self, card: &str) -> Vec<&Message> {
        let on_card = |m: &Message| m.card.as_deref() == Some(card);
        let mut thread: Vec<_> = self
            .messages
            .iter()
            .filter(|m| {
                on_card(m)
                    || m.reply_to
                        .iter()
                        .chain(self.also_answers.get(&m.id).into_iter().flatten())
                        .any(|id| self.message(id).is_some_and(on_card))
            })
            .collect();
        thread.sort_by_key(|m| m.at_ms);
        thread
    }
}
