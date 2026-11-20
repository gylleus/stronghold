//! Mail the noise filter kept from the Envoy: headers only, typed only when shown.

use eframe::egui::{self, Ui};

use super::{DraftAction, DraftsPanel, approval, deliberate_click, local_time, web_link};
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
                for mail in filtered.iter().rev().take(SHOWN) {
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
    ui.horizontal_wrapped(|ui| {
        ui.strong(sender(mail));
        if let Some(time) = local_time(mail.at_ms) {
            ui.label(egui::RichText::new(time).small().weak());
        }
    });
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
        if ui
            .add_enabled(ready, egui::Button::new("Show to Envoy"))
            .on_hover_text("Type this message to the Envoy, like unfiltered mail")
            .clicked()
        {
            action = Some(DraftAction::ShowFiltered(mail.message_id.clone()));
        }
        // A settings change, so a stray double or keyboard press must not add the sender.
        if deliberate_click(
            &ui.add_enabled(ready, egui::Button::new("Always allow sender"))
                .on_hover_text(format!("Always show mail from {} to the Envoy", mail.from)),
        ) {
            action = Some(DraftAction::AllowSender(mail.from.clone()));
        }
    });
    action
}

/// "Name <address>", or the bare address when there is no other name.
fn sender(mail: &FilteredMail) -> String {
    let name = mail.from_name.trim();
    if name.is_empty() || name == mail.from {
        mail.from.clone()
    } else {
        format!("{name} <{}>", mail.from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::{after_clicks, click_labels, texts};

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
                "Weekly digest",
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
        inbox
    }

    fn draw(panel: &DraftsPanel, inbox: &Inbox) -> impl FnMut(&mut Ui) -> Option<DraftAction> {
        move |ui| panel.filtered_mail(ui, inbox, None)
    }

    #[test]
    fn list_starts_collapsed_and_is_absent_without_filtered_mail() {
        let panel = DraftsPanel::default();
        let inbox = inbox();
        let closed = texts(&after_clicks(&[], |ui| {
            panel.filtered_mail(ui, &inbox, None);
        }));
        assert!(
            closed.iter().any(|t| t == "Filtered email (2)"),
            "{closed:?}"
        );
        assert!(!closed.iter().any(|t| t == "Weekly digest"), "{closed:?}");
        let empty = texts(&after_clicks(&[], |ui| {
            panel.filtered_mail(ui, &Inbox::default(), None);
        }));
        assert!(
            !empty.iter().any(|t| t.starts_with("Filtered email")),
            "{empty:?}"
        );
    }

    #[test]
    fn open_rows_show_sender_subject_reason_and_a_gmail_link_newest_first() {
        let panel = DraftsPanel::default();
        let inbox = inbox();
        let open = texts(&after_clicks(&["Filtered email (2)"], |ui| {
            panel.filtered_mail(ui, &inbox, None);
        }));
        let at = |text: &str| open.iter().position(|t| t == text);
        for text in [
            "Example News <news@example.org>",
            "avery@example.org",
            "Weekly digest",
            "Invoice 1042",
            "Filtered: mailing list",
            "Filtered: Promotions tab",
            "Open in Gmail",
        ] {
            assert!(at(text).is_some(), "{text} missing from {open:?}");
        }
        assert!(at("Invoice 1042") < at("Weekly digest"), "newest first");
    }

    #[test]
    fn row_buttons_show_the_message_or_allow_its_sender() {
        let panel = DraftsPanel::default();
        let inbox = inbox();
        let shown = click_labels(
            &["Filtered email (2)", "Show to Envoy"],
            draw(&panel, &inbox),
        );
        assert_eq!(shown, Some(DraftAction::ShowFiltered("b2".into())));
        let allowed = click_labels(
            &["Filtered email (2)", "Always allow sender"],
            draw(&panel, &inbox),
        );
        assert_eq!(
            allowed,
            Some(DraftAction::AllowSender("avery@example.org".into()))
        );
    }

    #[test]
    fn a_show_error_stays_in_the_pane_under_the_list() {
        let mut panel = DraftsPanel::default();
        let inbox = inbox();
        panel.result(
            "filtered",
            Err("Gmail is off or the Envoy isn't running".into()),
        );
        after_clicks(&[], |ui| {
            panel.show(ui, &[], &inbox, false, None);
        });
        assert!(panel.errors.contains_key("filtered"), "the pane keeps it");
        let open = texts(&after_clicks(&[], |ui| {
            panel.filtered_mail(ui, &inbox, Some(true));
        }));
        assert!(
            open.iter()
                .any(|t| t == "Gmail is off or the Envoy isn't running"),
            "{open:?}"
        );
    }

    #[test]
    fn expand_all_opens_the_list() {
        let panel = DraftsPanel::default();
        let inbox = inbox();
        let open = texts(&after_clicks(&[], |ui| {
            panel.filtered_mail(ui, &inbox, Some(true));
        }));
        assert!(open.iter().any(|t| t == "Weekly digest"), "{open:?}");
    }
}
