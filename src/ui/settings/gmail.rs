//! Settings → Envoy → Gmail: the read-only Gmail login (client id and secret, Connect, Disconnect).
use crate::envoy::gmail_client::{self, GmailClient};
use crate::mcp_auth::{
    ClientSecret, Error, StaticProvider, Status,
    ui::{RowState, Runtime},
};
use crossbeam_channel::Receiver;
use eframe::egui;
use std::{fmt, sync::LazyLock};

static GMAIL: LazyLock<StaticProvider> = LazyLock::new(StaticProvider::gmail);

const HINT: &str = "Needs a Desktop app OAuth client from a Google Cloud project with the \
Gmail API enabled and an Internal consent screen. Access is read-only.";

pub struct View {
    pub state: RowState,
    pub stored: bool,
    pub address: Option<String>,
}

/// The pasted client id and secret until Connect takes them.
#[derive(Default)]
pub struct Form {
    pub client_id: String,
    pub client_secret: String,
    pub error: Option<Error>,
}
impl Form {
    fn typed(&self) -> bool {
        !self.client_id.trim().is_empty() || !self.client_secret.trim().is_empty()
    }
}
impl fmt::Debug for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Form([redacted])")
    }
}

#[derive(Debug)]
pub enum Action {
    Connect(Option<ClientSecret>),
    Disconnect,
}

fn status_line(view: &View) -> String {
    match &view.state {
        RowState::Status(Status::LoggedIn { .. }) => match &view.address {
            Some(address) => format!("Connected as {address}"),
            None => "Connected".into(),
        },
        RowState::Status(Status::NeedsLogin) if view.stored => Error::NeedsLogin.to_string(),
        RowState::Status(Status::NeedsLogin) | RowState::LoggedOut(None) => "Not connected".into(),
        RowState::LoggedOut(Some(e)) => format!("Disconnected · {e}"),
        RowState::Status(Status::Error(e)) | RowState::Error(e) => e.to_string(),
        RowState::Working(text) => text.clone(),
    }
}

/// Draws the login block and returns the user's action.
pub fn block(ui: &mut egui::Ui, view: &View, form: &mut Form) -> Option<Action> {
    let busy = matches!(view.state, RowState::Working(_));
    let connected = matches!(view.state, RowState::Status(Status::LoggedIn { .. }));
    let mut action = None;
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
            }
            ui.add(egui::Label::new(status_line(view)).wrap());
        });
        if !connected {
            let stored = if view.stored {
                " (stored in Keychain)"
            } else {
                ""
            };
            for (value, hint) in [
                (&mut form.client_id, "Client id"),
                (&mut form.client_secret, "Client secret"),
            ] {
                ui.add_enabled(
                    !busy,
                    egui::TextEdit::singleline(value)
                        .password(true)
                        .hint_text(format!("{hint}{stored}")),
                );
            }
        }
        ui.horizontal(|ui| {
            if !connected
                && ui
                    .add_enabled(
                        !busy && (form.typed() || view.stored),
                        egui::Button::new("Connect"),
                    )
                    .clicked()
            {
                action = connect(form, view.stored);
            }
            if view.stored
                && ui
                    .add_enabled(!busy, egui::Button::new("Disconnect"))
                    .clicked()
            {
                action = Some(Action::Disconnect);
            }
        });
        if let Some(error) = form.error {
            ui.colored_label(ui.visuals().warn_fg_color, error.to_string());
        }
        ui.add(egui::Label::new(egui::RichText::new(HINT).weak().small()).wrap());
    });
    action
}

// Empty fields with a stored login reconnect with the stored client; the fields never refill.
fn connect(form: &mut Form, stored: bool) -> Option<Action> {
    if !form.typed() && stored {
        form.error = None;
        return Some(Action::Connect(None));
    }
    match ClientSecret::new(&form.client_id, &form.client_secret) {
        Ok(client) => {
            *form = Form::default();
            Some(Action::Connect(Some(client)))
        }
        Err(error) => {
            form.error = Some(error);
            None
        }
    }
}

/// The block's state in the Settings window: the unsent form and the looked-up address.
#[derive(Default)]
pub struct Gmail {
    form: Form,
    address: Option<String>,
    // One profile lookup per login; kept after it answers so it isn't repeated.
    lookup: Option<Receiver<Option<String>>>,
}

/// Whether Gmail is signed in, as the login runtime last read it.
pub(super) fn connected(auth: &Runtime) -> bool {
    matches!(
        auth.state(&GMAIL.identity).0,
        RowState::Status(Status::LoggedIn { .. })
    )
}

/// Draws the Gmail login and starts its jobs on the shared MCP login runtime.
pub(super) fn section(ui: &mut egui::Ui, auth: &mut Runtime, gmail: &mut Gmail) {
    auth.watch(&GMAIL.identity, ui.ctx());
    let (state, stored) = auth.state(&GMAIL.identity);
    if let Some(lookup) = &gmail.lookup
        && let Ok(address) = lookup.try_recv()
    {
        gmail.address = address;
    }
    if !matches!(state, RowState::Status(Status::LoggedIn { .. })) {
        gmail.address = None;
        gmail.lookup = None;
    } else if gmail.lookup.is_none()
        && let Some(service) = auth.service()
    {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let mut client = GmailClient::new(service);
            let _ = client.get("users/me/profile", &[]);
            let address = match client.status() {
                gmail_client::Status::Connected { address } => address,
                _ => None,
            };
            let _ = tx.send(address);
            ctx.request_repaint();
        });
        gmail.lookup = Some(rx);
    }
    let view = View {
        state,
        stored,
        address: gmail.address.clone(),
    };
    match block(ui, &view, &mut gmail.form) {
        Some(Action::Connect(client)) => auth.login_static(GMAIL.clone(), client, ui.ctx().clone()),
        Some(Action::Disconnect) => auth.logout(GMAIL.identity.clone(), ui.ctx().clone()),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(state: RowState, stored: bool, address: Option<&str>) -> View {
        View {
            state,
            stored,
            address: address.map(Into::into),
        }
    }

    #[test]
    fn gmail_block_shows_each_status_and_clears_the_form() {
        let logged_in = RowState::Status(Status::LoggedIn {
            expires_at: 0,
            lifetime: None,
        });
        for (view, line) in [
            (
                view(RowState::Status(Status::NeedsLogin), false, None),
                "Not connected",
            ),
            (
                view(logged_in.clone(), true, Some("someone@example.com")),
                "Connected as someone@example.com",
            ),
            (view(logged_in, true, None), "Connected"),
            (
                view(RowState::Status(Status::NeedsLogin), true, None),
                "Needs login",
            ),
            (
                view(
                    RowState::Status(Status::Error(Error::Unavailable)),
                    true,
                    None,
                ),
                "Keychain unavailable",
            ),
            (
                view(RowState::LoggedOut(None), false, None),
                "Not connected",
            ),
            (
                view(RowState::LoggedOut(Some(Error::Network)), false, None),
                "Disconnected · OAuth request failed",
            ),
            (
                view(RowState::Error(Error::NoClient), false, None),
                "Paste a valid client id and secret",
            ),
        ] {
            assert_eq!(status_line(&view), line);
        }
        let mut form = Form {
            client_id: " fake-id.apps.example.com ".into(),
            client_secret: "fake-secret".into(),
            error: None,
        };
        assert!(matches!(
            connect(&mut form, false),
            Some(Action::Connect(Some(_)))
        ));
        assert!(form.client_id.is_empty() && form.client_secret.is_empty());
        assert!(matches!(
            connect(&mut form, true),
            Some(Action::Connect(None))
        ));
        form.client_id = "only-the-id".into();
        assert!(connect(&mut form, true).is_none());
        assert_eq!(form.error, Some(Error::NoClient));
        assert_eq!(form.client_id, "only-the-id");
        assert_eq!(format!("{form:?}"), "Form([redacted])");
    }
}
