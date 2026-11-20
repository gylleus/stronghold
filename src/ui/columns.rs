//! What the conversation pane shows: the King's chat, or the selected agent's screen and
//! input; the King's chat when nothing is selected, unless ⌘J hid it. The panes themselves
//! are dock tabs, see [`super::dock`].

/// What the selection is, for the conversation column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    Nothing,
    King,
    /// One agent, or several nodes.
    Other,
}

/// Whether the conversation column shows the King's chat: when he is selected, or when
/// nothing is and the user has not hidden it.
pub fn shows_chat(picked: Picked, chat_hidden: bool) -> bool {
    match picked {
        Picked::King => true,
        Picked::Nothing => !chat_hidden,
        Picked::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_shows_by_default_until_hidden() {
        assert!(shows_chat(Picked::Nothing, false));
        assert!(!shows_chat(Picked::Nothing, true));
        assert!(
            shows_chat(Picked::King, true),
            "selecting him always shows it"
        );
        assert!(!shows_chat(Picked::Other, false));
    }
}
