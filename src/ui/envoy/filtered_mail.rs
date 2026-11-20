//! Mail the noise filter kept from the Envoy: headers only, typed only when shown.

use eframe::egui::{self, Ui};

use super::{DraftAction, DraftsPanel, approval, deliberate_click, timestamps, web_link};
use crate::envoy::gmail::FilteredMail;
use crate::envoy::inbox::Inbox;

/// Rows drawn at most; the list itself keeps up to 500 for a week.
const SHOWN: usize = 100;

impl DraftsPanel {
    /// The collapsed Filtered email list, newest first; nothing when no mail was filtered.
    pub(super) fn filtered_mail(
        &self,
        ui: &mut Ui,
        inbox: &Inbox,
        expand_all: Option<bool>,
    ) -> Option<DraftAction> {
        let filtered = &inbox.gmail.filtered;
        if filtered.is_empty() {
            return None;
        }
        let ready = self.cooldown_ready(ui);
        let mut action = None;
        egui::CollapsingHeader::new(format!("Filtered email ({})", filtered.len()))
            .id_salt("envoy_filtered_mail")
            .open(expand_all)
            .default_open(false)
            .show(ui, |ui| {
                ui.weak("Kept 7 days, without bodies; the Envoy sees only those you show it.");
                if let Some(error) = self.errors.get("filtered") {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let mut newest: Vec<_> = filtered.iter().collect();
                newest.sort_by_key(|m| std::cmp::Reverse(m.at_ms));
                for mail in newest.into_iter().take(SHOWN) {
                    ui.push_id(&mail.message_id, |ui| {
                        if let Some(next) = row(ui, mail, &inbox.gmail.address, ready) {
                            action = Some(next);
                        }
                    });
                    ui.separator();
                }
                let hidden = filtered.len().saturating_sub(SHOWN);
                if hidden > 0 {
                    ui.weak(format!("{hidden} older not listed"));
                }
            });
        action
    }
}

fn row(ui: &mut Ui, mail: &FilteredMail, account: &str, ready: bool) -> Option<DraftAction> {
    let mut action = None;
    let sender = approval::sender(&mail.from_name, &mail.from);
    timestamps::header(ui, sender, Some(mail.at_ms), None);
    let subject = mail.subject.trim();
    ui.add(
        egui::Label::new(if subject.is_empty() {
            "(no subject)"
        } else {
            subject
        })
        .wrap(),
    );
    ui.weak(format!("Filtered: {}", mail.reason));
    ui.horizontal_wrapped(|ui| {
        let link = crate::envoy::gmail::link(&mail.thread_id, account);
        web_link(ui, approval::link_text("gmail"), Some(&link));
        // Both have effects (typed mail, a settings change): ignore double and keyboard presses.
        if deliberate_click(
            &ui.add_enabled(ready, egui::Button::new("Show to Envoy"))
                .on_hover_text("Type this message to the Envoy, like unfiltered mail"),
        ) {
            action = Some(DraftAction::ShowFiltered(mail.message_id.clone()));
        }
        if deliberate_click(
            &ui.add_enabled(ready, egui::Button::new("Always allow sender"))
                .on_hover_text(format!("Always show mail from {} to the Envoy", mail.from)),
        ) {
            action = Some(DraftAction::AllowSender(mail.from.clone()));
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::{after_clicks, click_labels, texts};

    const HEADER: &str = "Filtered email (2)";

    fn mail(id: &str, from: &str, name: &str, subject: &str, reason: &str) -> FilteredMail {
        FilteredMail {
            message_id: id.into(),
            thread_id: format!("t{id}"),
            from: from.into(),
            from_name: name.into(),
            subject: subject.into(),
            reason: reason.into(),
            at_ms: 1_790_000_000_000,
        }
    }

    fn inbox() -> Inbox {
        let mut inbox = Inbox::default();
        inbox.gmail.address = "owner@example.com".into();
        inbox.gmail.filtered = vec![
            mail(
                "a1",
                "news@example.org",
                "Example News",
                "Digest",
                "mailing list",
            ),
            mail(
                "b2",
                "avery@example.org",
                "",
                "Invoice 1042",
                "Promotions tab",
            ),
        ];
        // The newest message sits first, so position alone would list it last.
        inbox.gmail.filtered[1].at_ms += 60_000;
        inbox.gmail.filtered.swap(0, 1);
        inbox
    }

    /// The texts the list draws after clicking `clicks`.
    fn shown(
        panel: &DraftsPanel,
        inbox: &Inbox,
        clicks: &[&str],
        expand: Option<bool>,
    ) -> Vec<String> {
        texts(&after_clicks(clicks, |ui| {
            panel.filtered_mail(ui, inbox, expand);
        }))
    }

    #[test]
    fn list_starts_collapsed_and_is_absent_without_filtered_mail() {
        let panel = DraftsPanel::default();
        let closed = shown(&panel, &inbox(), &[], None);
        assert!(closed.iter().any(|t| t == HEADER), "{closed:?}");
        assert!(!closed.iter().any(|t| t == "Digest"), "{closed:?}");
        let empty = shown(&panel, &Inbox::default(), &[], None);
        assert!(empty.is_empty(), "{empty:?}");
    }

    #[test]
    fn open_rows_show_sender_subject_reason_and_a_gmail_link_newest_first() {
        let open = shown(&DraftsPanel::default(), &inbox(), &[HEADER], None);
        let at = |text: &str| open.iter().position(|t| t == text);
        for text in [
            "Example News <news@example.org>",
            "avery@example.org",
            "Digest",
            "Invoice 1042",
            "Filtered: mailing list",
            "Filtered: Promotions tab",
            "Open in Gmail",
        ] {
            assert!(at(text).is_some(), "{text} missing from {open:?}");
        }
        assert!(at("Invoice 1042") < at("Digest"), "newest first");
    }

    #[test]
    fn row_buttons_show_the_message_or_allow_its_sender() {
        let (panel, inbox) = (DraftsPanel::default(), inbox());
        let click = |button| {
            click_labels(&[HEADER, button], |ui| {
                panel.filtered_mail(ui, &inbox, None)
            })
        };
        assert_eq!(
            click("Show to Envoy"),
            Some(DraftAction::ShowFiltered("b2".into()))
        );
        assert_eq!(
            click("Always allow sender"),
            Some(DraftAction::AllowSender("avery@example.org".into()))
        );
    }

    #[test]
    fn expand_all_opens_the_list_with_a_show_error_the_pane_kept() {
        let (mut panel, inbox) = (DraftsPanel::default(), inbox());
        let error = "Gmail is off or the Envoy isn't running";
        panel.result("filtered", Err(error.into()));
        after_clicks(&[], |ui| {
            panel.show(ui, &[], &inbox, false, None);
        });
        let open = shown(&panel, &inbox, &[], Some(true));
        assert!(open.iter().any(|t| t == error), "{open:?}");
        assert!(open.iter().any(|t| t == "Digest"), "{open:?}");
    }
}
