//! A dwarf's note on a Board card, left with `board_move_card` and no lane. It goes on the card's
//! thread for Karl to read and is never typed to anyone: only Karl's messages are delivered.
use super::*;
use crate::board::CardId;

impl Store {
    /// Saves `text` from the dwarf at `from_node` (`term:<handle>`) on `card`'s thread.
    pub fn card_note(
        &self,
        card: &str,
        from_node: &str,
        text: &str,
        at_ms: i64,
    ) -> io::Result<Message> {
        let card = card.parse::<CardId>().map_err(io::Error::other)?;
        if !from_node.starts_with("term:") {
            return Err(io::Error::other("expected a dwarf node"));
        }
        let text = text.trim();
        if text.is_empty() || text.chars().any(|c| c.is_control() && c != '\n') {
            return Err(io::Error::other(
                "empty note or terminal control characters",
            ));
        }
        self.write(|w| {
            let id = w.add(Message {
                at_ms,
                from: from_node.into(),
                to: KARL.into(),
                kind: "note".into(),
                card: Some(card.to_string()),
                text: text.into(),
                ..Default::default()
            })?;
            Ok(w.view.message(&id).expect("just added").clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_lands_on_its_card_and_is_never_delivered() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let note = store
            .card_note("B-4", "term:t_solveig", " Found the bug in render.rs ", 5)
            .unwrap();
        assert_eq!(
            (note.kind.as_str(), note.text.as_str()),
            ("note", "Found the bug in render.rs")
        );
        let snapshot = store.read().unwrap();
        let thread = snapshot.card_thread("B-4");
        assert_eq!(thread.len(), 1);
        assert!(snapshot.deliveries.is_empty());
        assert!(!snapshot.is_open(thread[0]), "a note waits on nobody");
        for (card, from, text) in [
            ("card", "term:t", "x"),
            ("B-4", "Karl", "x"),
            ("B-4", "term:t", "  "),
            ("B-4", "term:t", "a\u{1b}[2J"),
        ] {
            assert!(
                store.card_note(card, from, text, 6).is_err(),
                "{card} {from} {text:?}"
            );
        }
    }
}
