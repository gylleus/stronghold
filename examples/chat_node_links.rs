//! Synthetic King replies, rendered offscreen with no window or live clan access.
//! cargo run --example chat_node_links -- artifacts/chat-node-links
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    chat::{ChatItem, SessionState, Transcript},
    model::{ClanSnapshot, NodeId, NodeKind},
    ui::{
        chat::{ChatPanelState, ChatView, chat_ui, node_labels, node_names},
        theme,
    },
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    stronghold::user::set(&stronghold::user::UserSettings {
        name: Some("Karl".into()),
    });
    let mut snapshot = ClanSnapshot::default();
    snapshot.add_king();
    let template = snapshot.nodes[0].clone();
    for (handle, label) in [
        ("sigurd", "Sigurd Keyreader"),
        ("tova", "Tóva Flint"),
        ("envoy", "Envoy"),
        ("generic", "Codex ready"),
        ("dup1", "Bram Stonehand"),
        ("dup2", "Bram Stonehand"),
    ] {
        let mut node = template.clone();
        node.id = NodeId::terminal(handle);
        node.kind = NodeKind::Terminal;
        node.label = label.into();
        node.live = true;
        snapshot.nodes.push(node);
    }
    snapshot.add_king();
    let labels = node_labels(Some(&snapshot));
    let names = node_names(Some(&snapshot));
    assert_eq!(
        names(&NodeId::terminal("sigurd")).as_deref(),
        Some("Sigurd Keyreader")
    );
    let mut transcript = Transcript::default();
    transcript.items = vec![
            ChatItem::User("How are Sigurd Keyreader and Tóva Flint doing?".into()),
            ChatItem::Assistant {
                text: "Sigurd Keyreader is checking the keys. **Tóva Flint** is testing the fix.\n\nThe [key reader](term:sigurd) has a report ready. You can also reach him at `term:sigurd`.\n\nLiteral code: `Sigurd Keyreader`. Existing link: [Sigurd Keyreader](https://example.com).\n\nAmbiguous or generic labels stay plain: Bram Stonehand, Envoy, Codex ready.\n\nUnknown destination: [Missing dwarf](term:missing).".into(),
                streaming: false,
            },
    ];
    let gpu = headless::Gpu::new();
    for size in [[900, 800], [390, 900]] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.set_theme(egui::Theme::Dark);
        let mut state = ChatPanelState::default();
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        capture.idle(0.8, |ui| {
            chat_ui(
                ui,
                &mut state,
                ChatView {
                    transcript: &transcript,
                    state: &SessionState::Ready,
                    node_name: &names,
                    node_labels: &labels,
                    auto_mode: false,
                    speak_replies: false,
                },
            );
        });
        capture.shot(&format!("{out}/chat-{}.png", size[0]));
    }
}
