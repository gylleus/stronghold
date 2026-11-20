//! The eframe `App`: owns UI state and draws the panels each frame.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;

mod attention;
mod chat;
mod chronicle;
mod control;
mod dictation;
pub mod envoy;
mod envoy_session;
mod envoy_visuals;
mod files;
mod gates;
mod graveyard;
mod health;
mod input_focus;
mod inspector;
mod lifecycle;
mod linear;
mod lorekeeper;
mod needs;
mod notifications;
mod palette;
mod pane_windows;
mod panes;
mod park;
mod playbook;
mod quick_commands;
mod review;
mod settings;
mod spawn;
mod status_summary;
mod talk;
mod traffic;
mod whip_now;
mod wrap_up;
use crate::actions::{ActionRunner, OrcaExecutor};
use crate::clan::ClanData;
use crate::claude::{ClaudeData, ClaudeWorker, SubagentInfo};
use crate::hotkey::Hotkey;
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use crate::notify::{NeedsInputDetector, Notifier};
use crate::orca::OrcaClient;
use crate::persist::PersistedState;
use crate::poller::{Poller, PollerCommand, PollerConfig, ScreenUpdate};
use crate::quota::{QuotaPoller, Quotas};
use crate::ui;
use crate::ui::clan_view::ClanView;
use crate::ui::sidebar::ClanFilter;
use crate::whip::{self, WhipInput, WhipRunner, WhipStatus};

/// How often the UI redraws without new data, so relative times keep ticking.
const TICK: Duration = Duration::from_secs(1);
/// Delay of [`repaint_once`]: any non-zero delay makes egui draw a single frame.
const REPAINT_SOON: Duration = Duration::from_millis(1);
/// How often UI state is saved while running (it is also saved on exit).
const AUTOSAVE: Duration = Duration::from_secs(5);

fn prompt_reference(
    claude: &ClaudeData,
    terminal: &crate::orca::Terminal,
) -> Option<crate::prompt::TranscriptRef> {
    if !terminal.connected
        || !claude.identity_terminals.iter().any(|observed| {
            observed.handle == terminal.handle
                && observed.incarnation_id == terminal.incarnation_id
                && observed.pty_id == terminal.pty_id
        })
    {
        return None;
    }
    Some(crate::prompt::TranscriptRef {
        path: claude
            .prompt_conversation_path(&terminal.handle)?
            .to_path_buf(),
    })
}

/// Top-level application state.
pub struct StrongholdApp {
    /// Global show-window hotkey; `None` if registration failed.
    hotkey: Option<Hotkey>,
    poller: Poller,
    /// Newest snapshot; `None` until the first poll completes.
    data: Option<ClanData>,
    /// Clan snapshot built from `data`.
    snapshot: Option<ClanSnapshot>,
    clan: ClanView,
    farm: ui::farm::FarmView,
    files: ui::file_viewer::FileViewer,
    /// Node selected in the clan, shared with the side panels.
    selected: Option<NodeId>,
    /// Selection focus applied after the dock panes finish drawing.
    hold_focus_request: Option<input_focus::Request>,
    /// Applied when Conversation draws in its own viewport.
    conversation_focus_requested: bool,
    /// The nodes selected so far, for back/forward.
    history: ui::history::SelectionHistory,
    /// The dock's pane arrangement: sidebar, farm, details and conversation.
    panes: ui::dock::PaneLayout,
    /// A pane to bring to the front of its tab group next frame (the dock is out of `panes`
    /// while it draws).
    bring_forward: Option<ui::dock::Pane>,
    /// ⌘J hid the King's chat, which otherwise fills the conversation pane when nothing
    /// is selected.
    chat_hidden: bool,
    /// Left edge of the conversation pane's content last frame, `None` while it is not drawn;
    /// the top bar puts the King's quick actions above it.
    conversation_left: Option<f32>,
    /// Width of the top bar's King quick actions last frame.
    quick_actions_width: f32,
    /// Terminal whose screen the poller is reading (the selected node's, if live).
    watched_screen: Option<String>,
    /// Newest screen of `watched_screen`.
    screen: Option<ScreenUpdate>,
    /// Which nodes the clan shows; edited in the sidebar.
    filter: ClanFilter,
    /// Maps terminals to Claude sessions and scans subagents off the UI thread.
    claude: ClaudeWorker,
    claude_data: Option<ClaudeData>,
    /// The selected agent's or subagent's conversation, read from its session transcript.
    transcript: Option<ui::chat::TranscriptView>,
    /// The King's details: clan summary and the broadcast composer.
    king: ui::king::KingPanel,
    /// Pending decisions and asynchronous resolution results.
    gates: gates::AppGates,
    /// Runs terminal sends and tab switches off the UI thread.
    actions: ActionRunner,
    /// Input box drafts and send statuses, per terminal.
    input: ui::terminal::InputPanelState,
    /// Cmd+K node search.
    search: ui::search::SearchPalette,
    quick_commands: quick_commands::AppQuickCommands,
    linear: linear::AppLinear,
    /// Keyboard shortcut overlay.
    help_open: bool,
    /// Runs the whip on its own thread against the newest data.
    whip: WhipRunner,
    whip_status: WhipStatus,
    /// Whip action history for the sidebar.
    whip_log: ui::whip_log::WhipLog,
    /// Sidebar rows and counts derived from `snapshot`.
    sidebar_cache: ui::sidebar::SidebarCache,
    /// The Settings window (King, Whip, Voice, General); owns `settings.json`.
    whip_window: ui::settings::SettingsPane,
    /// Pops up and sounds notifications; shared with the whip's executors, which raise theirs
    /// through it.
    notifier: Arc<Notifier>,
    needs_input_detector: NeedsInputDetector,
    /// Questions agents asked the user with `ask_user`, until answered.
    asks: crate::ask::Asks,
    /// Sessions that ended themselves with `finish_session`, shown done while they fade.
    finished: crate::finish::FinishLog,
    /// Agents the user parked in the resting area ([`crate::park`]).
    parking: crate::park::Parking,
    /// Saves live identity and detects fallen sessions off the UI thread.
    recovery: crate::recovery::tracker::Tracker,
    /// Agents summoned back from the graveyard ([`crate::risen`]).
    risen: crate::risen::Risings,
    /// Dwarves the user lined up to attend to next.
    attention: crate::attention::AttentionQueue,
    reports_panel: ui::agent_reports::Panel,
    chronicle: chronicle::Chronicle,
    /// Self-finished terminals waiting to be closed, once the agent got its reply.
    finish_closes: Vec<lifecycle::PendingClose>,
    /// Asks or finished sessions changed: rebuild the snapshot.
    overlays_changed: bool,
    /// Messages between agents, for the farm to draw.
    traffic: crate::traffic::Traffic,
    envoy_items: envoy_visuals::Items,
    /// Agents' state changes, for the farm to pop.
    state_changes: crate::ui::state_pop::Transitions,
    /// Every notification's dispatcher, the saved inbox, toasts and node badges.
    notifications: notifications::AppNotifications,
    /// Debug-logged frames per second and repaint causes.
    frame_stats: ui::frame_stats::FrameStats,
    /// Polls `orca account list` for plan quotas every few minutes.
    quota: QuotaPoller,
    quotas: Quotas,
    quota_alerts: crate::quota::alerts::ThresholdAlerts,
    spend: crate::spend::SpendWorker,
    /// Control API server, its published status view and commands in flight.
    control: control::AppControl,
    /// "Close session" confirmation dialog and the log of closes.
    close: ui::close::CloseDialog,
    /// Worktree count in the top bar, the cleanup panel and its hammer.
    worktrees: ui::worktrees::WorktreePanel,
    wrap_up: wrap_up::WrapUp,
    automations: ui::automations::AutomationsPanel,
    /// The farm drew the rubble (and the hammer breaking it) this frame, so the hammer skips the
    /// window's bottom edge.
    cleanup_in_farm: bool,
    /// Who fetched which playbook version, re-read off the UI thread.
    playbook_watch: playbook::PlaybookWatch,
    /// What the Ledger's folder holds, for its chamber in the hold.
    ledger: crate::ledger::ShelfWatch,
    /// The dead in the graveyard, for its stones in the hold and its window.
    graveyard: crate::graveyard::watch::Watch,
    /// The King's chat, drawn in the conversation column.
    chat: chat::AppChat,
    /// Manual whips in flight, their confirmation popover and result toast.
    whip_now: whip_now::WhipNowState,
    /// "New dwarf…" dialog, spawns in flight and the new node to select.
    spawn: spawn::AppSpawn,
    /// ⌘E push-to-talk dictation.
    dictation: dictation::AppDictation,
    /// Hold-to-talk to the King (global hotkey) and his spoken replies.
    talk: talk::AppTalk,
    /// PRs agents marked ready for review, their GitHub state and the poller reading it.
    review: review::AppReview,
    review_open_requested: bool,
    envoy_session: crate::envoy::session::Session,
    pub envoy_core: envoy::AppEnvoy,
    envoy_panel: ui::envoy::DraftsPanel,
    needs: needs::AppNeeds,
    graveyard_panel: ui::graveyard::GraveyardModal,
    recovery_panel: ui::recovery::RecoveryPanel,
    ledger_panel: ui::ledger::LedgerModal,
    lorekeeper: lorekeeper::AppLorekeeper,
    inspector: inspector::AppInspector,
    status_summaries: crate::status_summary::Service,
    /// Turns death certificates into ghosts in the background.
    embalmer: crate::graveyard::embalm::Embalmer,
    /// Health checks for silent misconfigurations, and the badge showing them.
    health: health::AppHealth,
    updates: ui::update::UpdatePill,
}

impl StrongholdApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        ui::theme::install(&cc.egui_ctx);
        let hotkey = Hotkey::register(&cc.egui_ctx)
            .inspect_err(|err| log::warn!("global hotkey unavailable: {err:#}"))
            .ok();
        let ctx = &cc.egui_ctx;
        let claude = ClaudeWorker::spawn(Some(repaint_once(ctx)));
        let actions = ActionRunner::spawn(OrcaExecutor::default(), Some(repaint_once(ctx)));
        let poller = Poller::spawn(
            OrcaClient::new(),
            PollerConfig::default(),
            Some(repaint_once(ctx)),
        );
        let whip_window = ui::settings::SettingsPane::load(whip::Settings::path());
        let notifier = Arc::new(Notifier::spawn(Some(repaint_once(ctx))));
        let whip_notifier = notifier.clone();
        let whip = WhipRunner::spawn_with_store(
            whip_window.whip().clone(),
            Box::new(move || {
                Box::new(whip::OrcaExecutor::default().with_notifier(whip_notifier.clone()))
            }),
            Some(repaint_once(ctx)),
            whip::Settings::path().map(|p| p.with_file_name(whip::forward::FORWARDED_FILE)),
        );
        let quota = QuotaPoller::spawn(
            OrcaClient::new(),
            crate::quota::POLL_INTERVAL,
            Some(repaint_once(ctx)),
        );
        let chat = chat::AppChat::start(ctx, whip_window.king());
        let talk = talk::AppTalk::new(ctx, whip_window.voice());
        let envoy_session = crate::envoy::session::Session::load(
            crate::claude::hook::data_dir().join("envoy-session.json"),
            whip_window.envoy(),
        );
        let control = control::AppControl::start(ctx);
        // The Graveyard window summons through the control API's own path into the app.
        let graveyard_acts = ui::graveyard::ActEnv::live(control.summon_spawn());
        let recovery_panel = ui::recovery::RecoveryPanel::new(std::sync::Arc::new(
            ui::recovery::port::LiveRecovery::new(control.recovery_spawn()),
        ));
        let mut app = Self {
            recovery_panel,
            envoy_session,
            control,
            quota,
            quotas: Quotas::default(),
            quota_alerts: crate::quota::alerts::ThresholdAlerts::load(
                &crate::claude::hook::data_dir().join("quota-alerts.json"),
            ),
            hotkey,
            poller,
            data: None,
            snapshot: None,
            clan: ClanView::new(),
            files: ui::file_viewer::FileViewer::default(),
            farm: {
                let mut farm = ui::farm::FarmView::new();
                farm.three_d.set_render_state(cc.wgpu_render_state.clone());
                farm
            },
            selected: None,
            hold_focus_request: None,
            conversation_focus_requested: false,
            history: ui::history::SelectionHistory::default(),
            panes: ui::dock::PaneLayout::default(),
            bring_forward: None,
            chat_hidden: false,
            conversation_left: None,
            quick_actions_width: 0.0,
            watched_screen: None,
            screen: None,
            filter: ClanFilter::default(),
            claude,
            claude_data: None,
            transcript: None,
            king: ui::king::KingPanel::default(),
            gates: gates::AppGates::default(),
            actions,
            input: ui::terminal::InputPanelState::default(),
            whip,
            whip_status: WhipStatus::default(),
            whip_log: ui::whip_log::WhipLog::default(),
            sidebar_cache: ui::sidebar::SidebarCache::default(),
            whip_window,
            notifier,
            needs_input_detector: NeedsInputDetector::new(),
            asks: inspector::restored_asks(),
            finished: crate::finish::FinishLog::load(
                crate::finish::FinishLog::default_path(),
                now_ms() - crate::model::RELEASED_FADE_MS,
            ),
            parking: crate::park::Parking::load(crate::park::Parking::default_path()),
            recovery: crate::recovery::tracker::Tracker::new(),
            risen: crate::risen::Risings::load(crate::risen::Risings::default_path()),
            attention: crate::attention::AttentionQueue::load(
                crate::attention::AttentionQueue::default_path(),
            ),
            finish_closes: Vec::new(),
            reports_panel: ui::agent_reports::Panel::default(),
            chronicle: chronicle::Chronicle::new(crate::claude::hook::data_dir()),
            overlays_changed: true,
            traffic: Default::default(),
            envoy_items: envoy_visuals::Items::new(now_ms()),
            state_changes: Default::default(),
            notifications: notifications::AppNotifications::load(),
            search: ui::search::SearchPalette::default(),
            quick_commands: quick_commands::AppQuickCommands::default(),
            linear: linear::AppLinear::start(&cc.egui_ctx),
            help_open: false,
            frame_stats: ui::frame_stats::FrameStats::default(),
            close: ui::close::CloseDialog::default(),
            worktrees: ui::worktrees::WorktreePanel::new(ctx),
            wrap_up: wrap_up::WrapUp::default(),
            automations: ui::automations::AutomationsPanel::default(),
            cleanup_in_farm: false,
            playbook_watch: playbook::PlaybookWatch::spawn(repaint_once(ctx)),
            spend: crate::spend::SpendWorker::spawn(repaint_once(ctx)),
            ledger: crate::ledger::ShelfWatch::spawn(
                crate::ledger::default_dir(),
                repaint_once(ctx),
            ),
            graveyard: crate::graveyard::watch::Watch::spawn(
                crate::graveyard::default_root(),
                Some(crate::claude::hook::data_dir()),
                repaint_once(ctx),
            ),
            chat,
            whip_now: whip_now::WhipNowState::default(),
            spawn: spawn::AppSpawn::start(ctx),
            dictation: dictation::AppDictation::new(ctx),
            talk,
            review: review::AppReview::start(ctx),
            review_open_requested: false,
            envoy_core: envoy::AppEnvoy::start(ctx),
            envoy_panel: ui::envoy::DraftsPanel::default(),
            needs: needs::AppNeeds::default(),
            ledger_panel: ui::ledger::LedgerModal::default(),
            graveyard_panel: ui::graveyard::GraveyardModal::new(
                crate::graveyard::default_root(),
                graveyard_acts,
            ),
            lorekeeper: lorekeeper::AppLorekeeper::new(&crate::claude::hook::data_dir()),
            status_summaries: crate::status_summary::Service::new(&crate::claude::hook::data_dir()),
            embalmer: crate::graveyard::embalm::Embalmer::new(&crate::claude::hook::data_dir()),
            inspector: inspector::AppInspector::new(&crate::claude::hook::data_dir()),
            health: health::AppHealth::start(ctx),
            updates: ui::update::UpdatePill::new(ctx),
        };
        if let Some(ledger) = crate::ledger::default_dir() {
            crate::lorekeeper::usage::spawn(
                crate::claude::hook::data_dir().join("lorekeeper"),
                ledger,
            );
        }
        app.talk_startup();
        app.restore_state(cc.storage);
        app
    }

    /// Takes the newest plan quotas, if the poller has fetched again.
    fn poll_quota(&mut self) {
        if let Some(quotas) = self.quota.latest() {
            let before = self.quota_alerts.clone();
            let notices = self.quota_alerts.observe(&quotas, now_ms());
            for notice in notices {
                self.raise(notice);
            }
            if self.quota_alerts != before
                && let Err(e) = self
                    .quota_alerts
                    .save(&crate::claude::hook::data_dir().join("quota-alerts.json"))
            {
                log::warn!("quota alerts: could not save receipts: {e}");
            }
            self.quotas = quotas;
        }
    }

    fn quota_chips(&self, ui: &mut egui::Ui, now_ms: i64) {
        if self.quotas.providers.is_empty() {
            return;
        }
        ui.separator();
        ui::quota::quota_chips(ui, &self.quotas, now_ms);
    }

    /// Takes the whip's newest status; true when the escalated set changed (nodes to redraw).
    fn poll_whip(&mut self) -> bool {
        let Some(mut status) = self.whip.latest() else {
            return false;
        };
        if !status.new_log.is_empty() {
            for message in status.new_log.iter().filter_map(crate::traffic::from_whip) {
                self.traffic.push(message);
            }
            let new = status.new_log.len();
            self.whip_log.extend(status.new_log.drain(..));
            log::debug!(
                "whip log: {new} new entries, {} in history",
                self.whip_log.entries().len()
            );
        }
        let changed = status.escalated != self.whip_status.escalated;
        self.whip_status = status;
        changed
    }

    /// Hands the whip the current data, with the terminals shown as NeedsInput.
    fn feed_whip(&self) {
        let (Some(data), Some(snapshot)) = (&self.data, &self.snapshot) else {
            return;
        };
        let needs_input = snapshot
            .nodes
            .iter()
            .filter(|n| n.state == NodeState::NeedsInput)
            .filter_map(|n| n.terminal_handle.clone())
            .collect();
        self.whip.send_input(WhipInput {
            data: data.clone(),
            needs_input,
            parked: self.parking.handles(),
            waiting_on_karl: snapshot.waiting_on_karl.clone(),
        });
    }

    /// The selected node and its info when it is a subagent in the latest Claude scan.
    fn selected_subagent(&self) -> Option<(&Node, &SubagentInfo)> {
        let id = self.selected.as_ref()?;
        let node = self.snapshot.as_ref()?.node(id)?;
        if node.kind != NodeKind::Subagent {
            return None;
        }
        let (session_id, agent_id) = id.subagent_parts()?;
        let info = self.claude_data.as_ref()?.subagent(session_id, agent_id)?;
        Some((node, info))
    }

    /// The session transcript of the selected subagent, or of the selected Claude or Codex agent.
    fn conversation_path(&self) -> Option<std::path::PathBuf> {
        if let Some((_, info)) = self.selected_subagent() {
            return Some(info.transcript_path.clone());
        }
        let handle = self.selected_node()?.terminal_handle.as_deref()?;
        self.claude_data
            .as_ref()?
            .conversation_path(handle)
            .map(std::path::Path::to_path_buf)
    }

    /// Points the worker at the selected conversation's transcript and applies what it read.
    fn sync_transcript(&mut self) {
        let path = self.conversation_path();
        if self.transcript.as_ref().map(|t| &t.path) != path.as_ref() {
            self.transcript = path.clone().map(ui::chat::TranscriptView::new);
            self.claude.watch_transcript(path);
        }
        for chunk in self.claude.history_chunks() {
            if let Some(view) = &mut self.transcript {
                view.apply(&chunk);
            }
        }
    }

    /// Points the poller's screen watch at the selected node's terminal, if it changed.
    fn sync_screen_watch(&mut self) {
        let handle = self
            .selected
            .as_ref()
            .and_then(|id| self.snapshot.as_ref()?.node(id))
            .and_then(ui::terminal::watch_handle)
            .map(str::to_owned);
        if handle != self.watched_screen {
            self.input.show_screen = false;
            self.input.show_scrollback = false;
            self.poller.send(PollerCommand::WatchScreen(handle.clone()));
            self.watched_screen = handle;
            self.screen = None;
        }
    }

    /// The selected node, if it is in the snapshot.
    fn selected_node(&self) -> Option<&Node> {
        self.snapshot.as_ref()?.node(self.selected.as_ref()?)
    }

    fn king_selected(&self) -> bool {
        self.selected.as_ref() == Some(&NodeId::king())
    }

    /// Whether the conversation column has something to show: the King's chat (also when
    /// nothing is selected, unless hidden), the selected agent's screen or transcript, or the
    /// multi-selection.
    fn has_conversation(&self) -> bool {
        self.shows_chat()
            || self.selected_node().is_some()
            || (self.snapshot.is_some() && self.clan.selection().len() > 1)
    }

    /// Whether the details column has something to show: one selected node (or the King).
    fn has_details(&self) -> bool {
        self.clan.selection().len() <= 1 && (self.king_selected() || self.selected_node().is_some())
    }

    pub(super) fn conversation_contents(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        if self.clan.selection().len() > 1 {
            self.selection_contents(ui);
        } else if self.shows_chat() {
            if let Some(id) = self.chat.ui(ui, self.snapshot.as_ref(), &self.traffic) {
                self.select_and_focus(id);
            }
        } else if let Some((node, info)) = self.selected_subagent() {
            let (node, info) = (node.clone(), info.clone());
            let snapshot = self.snapshot.as_ref();
            let is_node = |id: &NodeId| snapshot.is_some_and(|s| s.node(id).is_some());
            let clicked = ui::subagent::subagent_transcript(
                ui,
                &node,
                &info,
                self.transcript.as_mut(),
                &is_node,
            );
            if let Some(id) = clicked {
                self.select_and_focus(id);
            }
        } else {
            self.terminal_contents(ui, now_ms);
        }
    }

    /// The selected agent's screen and input box.
    fn terminal_contents(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let Some(node) = self
            .selected
            .as_ref()
            .and_then(|id| self.snapshot.as_ref()?.node(id))
        else {
            return;
        };
        let terminal = node
            .terminal_handle
            .as_deref()
            .and_then(|h| self.data.as_ref()?.terminals.iter().find(|t| t.handle == h));
        let review_rows = self.review_rows(now_ms);
        let prompt_transcript =
            terminal.and_then(|terminal| prompt_reference(self.claude_data.as_ref()?, terminal));
        let snapshot = self.snapshot.as_ref();
        let is_node = |id: &NodeId| snapshot.is_some_and(|s| s.node(id).is_some());
        let input = ui::terminal::PanelInput {
            review_rows: &review_rows,
            state: &mut self.input,
            terminal,
            sampled_prompt: node
                .terminal_handle
                .as_ref()
                .and_then(|h| self.data.as_ref()?.needs_input.get(h)?.as_ref()),
            sampled_pending: node
                .terminal_handle
                .as_ref()
                .and_then(|h| self.data.as_ref()?.pending_prompts.get(h)?.as_ref()),
            prompt_transcript: prompt_transcript.as_ref(),
            conversation: self.transcript.as_mut(),
            is_node: &is_node,
        };
        let response = ui::terminal::terminal_panel(ui, node, self.screen.as_ref(), input, now_ms);
        let id = node.id.clone();
        self.apply_terminal_response(id, response);
    }

    fn details_contents(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        if self
            .selected_node()
            .is_some_and(|node| node.kind == NodeKind::Envoy)
        {
            self.envoy_pane_button(ui);
        }
        if self.king_selected() {
            self.king_details(ui, now_ms);
            return;
        }
        if let Some((node, info)) = self.selected_subagent() {
            ui::subagent::subagent_details(ui, node, info, now_ms);
            return;
        }
        let Some(node) = self.selected_node() else {
            return;
        };
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.coordinator_gone(node))
        {
            ui::clan_view::coordinator_gone_note(ui);
        }
        let runs: Vec<_> = self
            .snapshot
            .as_ref()
            .into_iter()
            .flat_map(|s| &s.runs)
            .filter(|r| r.coordinator.as_ref() == Some(&node.id))
            .map(|r| r.id.clone())
            .collect();
        let usage = self.claude_data.as_ref().and_then(|c| c.node_usage(node));
        let card = self.snapshot.as_ref().and_then(|s| {
            node.worktree_path
                .as_ref()
                .and_then(|p| s.worktree_cards.get(p))
        });
        let earlier_attempts = self
            .snapshot
            .as_ref()
            .map(|s| s.earlier_attempts(node))
            .unwrap_or_default();
        let response = ui::terminal::details_panel(
            ui,
            node,
            card,
            self.screen.as_ref(),
            usage,
            now_ms,
            &earlier_attempts,
        );
        let id = node.id.clone();
        self.apply_terminal_response(id, response);
        for run in runs {
            self.gate_section(ui, Some(&run));
        }
    }

    /// Runs what the user did in the selected node's details or conversation.
    fn apply_terminal_response(
        &mut self,
        id: NodeId,
        response: ui::terminal::TerminalPanelResponse,
    ) {
        if let Some(action) = response.review {
            self.apply_review_action(action);
        }
        for request in &response.requests {
            self.attention_input(&request.action);
            if let (
                crate::actions::Action::Send { handle, .. }
                | crate::actions::Action::Shell { handle, .. }
                | crate::actions::Action::CheckedSend { handle, .. }
                | crate::actions::Action::CompleteTodo { handle, .. },
                ui::terminal::InputKind::Text | ui::terminal::InputKind::SuggestedCommand,
            ) = (&request.action, request.kind)
            {
                // Typing to a parked agent wakes it.
                self.wake_for_message(&id.0);
                self.traffic.push(crate::traffic::AgentMessage::new(
                    "user",
                    handle.clone(),
                    crate::traffic::MessageKind::Instruction,
                ));
            }
            let action = self.actions.submit(request.action.clone());
            self.input.submitted(action, request);
        }
        if response.close_session {
            self.request_close(vec![id.clone()]);
        }
        if response.whip {
            self.request_whip(vec![id]);
        }
        if response.close {
            self.selected = None;
            self.clan.set_selected(None);
        }
        if let Some(id) = response.select {
            self.select_and_focus(id);
        }
    }

    /// The King's details: a Reviews link, his header and clan summary, and broadcast.
    fn king_details(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        self.gate_section(ui, None);
        let count = self.review_rows(now_ms).len();
        if ui
            .link(format!("{count} PRs waiting · Open Reviews"))
            .clicked()
        {
            self.open_review_queue();
        }
        let playbook = self.playbook_status();
        let inputs = ui::king::KingInputs {
            snapshot: self.snapshot.as_ref(),
            whip: &self.whip_status,
            quotas: &self.quotas,
            now_ms,
            playbook: playbook.as_ref(),
        };
        let response =
            ui::king::king_details(ui, &mut self.king, inputs, || Box::new(OrcaClient::new()));
        if self.king.broadcast.take_sent() {
            self.farm.pulse(ui::farm::Pulse::Broadcast);
            for handle in self.king.broadcast.take_sent_targets() {
                self.remove_attention(&NodeId::terminal(&handle));
            }
        }
        if response.whip_stalled {
            self.request_whip_stalled(None);
        }
        if let Some(id) = response.select {
            self.select_and_focus(id);
        } else if response.close {
            self.selected = None;
            self.clan.set_selected(None);
        }
    }

    /// Selects the king, opening his chat and details, and pans to him at the current zoom.
    fn select_king(&mut self) {
        let id = NodeId::king();
        self.clan.set_selected(Some(&id));
        self.clan.center_on(&id);
        self.selected = Some(id);
    }

    /// Selects `id` in the app and clan, and pans to it at the current zoom unless filtered out.
    fn select_and_focus(&mut self, id: NodeId) {
        self.clan.set_selected(Some(&id));
        if self.clan.is_visible(&id) {
            self.clan.focus_nodes(std::slice::from_ref(&id));
        }
        self.selected = Some(id);
        self.request_hold_focus();
    }

    fn clear_filters(&mut self) {
        self.filter = ClanFilter::default();
        if let Some(snapshot) = &self.snapshot {
            self.clan.set_hidden(&self.filter.hidden(snapshot));
        }
    }

    /// Opens the command palette on its shortcut, draws it and applies the picked node or
    /// action.
    fn search_palette(&mut self, ctx: &egui::Context) {
        if self.close.is_open() {
            return;
        }
        if ui::search::take_open_shortcut(ctx) {
            self.search.open();
            self.load_quick_commands(ctx);
        }
        if self.search.is_open() {
            for command in ui::keys::take_search_history_commands(ctx, self.whip_window.bindings())
            {
                self.run_key_command(ctx, command);
            }
        }
        let cx = self.palette_context();
        let was_open = self.search.is_open();
        let outcome = self.search.show(
            ctx,
            self.snapshot.as_ref(),
            self.data.as_ref(),
            self.clan.hidden(),
            &cx,
            &self.linear.cache.issues,
        );
        if was_open && !self.search.is_open() {
            ui::keys::focus_hold(ctx);
        }
        match outcome {
            Some(ui::search::SearchOutcome::Select(id)) => self.select_and_focus(id),
            Some(ui::search::SearchOutcome::ClearFiltersAndSelect(id)) => {
                self.clear_filters();
                self.select_and_focus(id);
            }
            Some(ui::search::SearchOutcome::OpenLinear(key)) => self.open_linear(Some(key)),
            Some(ui::search::SearchOutcome::Run(action)) => self.run_palette_action(ctx, action),
            Some(ui::search::SearchOutcome::RunQuickCommand { id, worktree }) => {
                self.run_quick_command(ctx, id, worktree)
            }
            None => {}
        }
    }

    /// Runs this frame's keyboard commands (j/k navigation etc.) unless the palette is open.
    fn keyboard(&mut self, ctx: &egui::Context) {
        if self.search.is_open() || self.close.is_open() {
            return;
        }
        self.worktrees.handle_escape(ctx);
        if self.needs.panel.is_open()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.needs.panel.close();
        }
        for command in ui::keys::take_view_commands(ctx, self.whip_window.bindings()) {
            self.run_key_command(ctx, command);
        }
        if self.files.focused {
            self.files.keyboard(ctx);
        }
        self.focus_selected_input_shortcut(ctx);
        for command in ui::keys::take_commands_with_walk(
            ctx,
            self.whip_window.bindings(),
            self.farm.three_d.walk_input_active(ctx),
        ) {
            self.run_key_command(ctx, command);
        }
        let talk_hotkey = self.talk_hotkey_label();
        ui::keys::help_window(
            ctx,
            &mut self.help_open,
            self.whip_window.bindings(),
            &talk_hotkey,
        );
    }

    fn run_key_command(&mut self, ctx: &egui::Context, command: ui::keys::KeyCommand) {
        use ui::keys::KeyCommand;
        if self.switch_file_view(ctx, command) {
            return;
        }
        if command == KeyCommand::ToggleReviews {
            self.panes.toggle_reviews();
            return;
        }
        if command == KeyCommand::ToggleChat {
            self.toggle_chat();
            return;
        }
        if command == KeyCommand::OpenSettings {
            self.open_settings();
            return;
        }
        if command == KeyCommand::HistoryBack {
            self.history_step(ui::history::HistoryStep::Back);
            return;
        }
        if command == KeyCommand::HistoryForward {
            self.history_step(ui::history::HistoryStep::Forward);
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let hidden = self.clan.hidden();
        let current = self.selected.as_ref();
        let target = match command {
            KeyCommand::NextNode | KeyCommand::PrevNode => {
                let delta = if command == KeyCommand::NextNode {
                    1
                } else {
                    -1
                };
                ui::keys::step_node(&self.farm.dwarf_order(snapshot, &self.clan), current, delta)
            }
            KeyCommand::NextRun | KeyCommand::PrevRun => {
                let delta = if command == KeyCommand::NextRun {
                    1
                } else {
                    -1
                };
                ui::keys::step_run(&ui::keys::nav_groups(snapshot, hidden), current, delta)
            }
            KeyCommand::NextRepo | KeyCommand::PrevRepo => {
                let delta = if command == KeyCommand::NextRepo {
                    1
                } else {
                    -1
                };
                let groups = ui::keys::repo_nav(snapshot, hidden);
                if let Some((repo, id)) = ui::keys::step_repo(&groups, current, delta) {
                    self.clan.set_selected(Some(&id));
                    self.clan.focus_repo(&repo);
                    self.selected = Some(id);
                    self.request_hold_focus();
                }
                None
            }
            KeyCommand::OpenPanel => {
                if let Some(id) = current.cloned() {
                    self.select_and_focus(id);
                    return;
                }
                ui::keys::nav_order(snapshot, hidden).into_iter().next()
            }
            KeyCommand::FocusInput => {
                self.hold_focus_request = None;
                self.conversation_focus_requested = self.selected_input().is_some();
                if self.conversation_focus_requested {
                    self.bring_forward = Some(ui::dock::Pane::Conversation);
                }
                None
            }
            KeyCommand::Escape => {
                self.hold_focus_request = None;
                input_focus::escape(ctx, &mut self.help_open, &mut self.selected, &mut self.clan);
                None
            }
            KeyCommand::OpenInOrca => {
                if let Some(handle) = current
                    .and_then(|id| snapshot.node(id))
                    .and_then(ui::terminal::watch_handle)
                {
                    let request = ui::terminal::ActionRequest::open(handle);
                    let id = self.actions.submit(request.action.clone());
                    self.input.submitted(id, &request);
                }
                None
            }
            KeyCommand::Fit => {
                self.farm.fit_to_screen();
                None
            }
            KeyCommand::ToggleRestingArea => {
                self.farm.toggle_resting_area();
                None
            }
            KeyCommand::ToggleHelp => {
                self.help_open = !self.help_open;
                None
            }
            KeyCommand::ShowHold
            | KeyCommand::ShowFiles
            | KeyCommand::ToggleReviews
            | KeyCommand::ToggleChat
            | KeyCommand::OpenSettings
            | KeyCommand::HistoryBack
            | KeyCommand::HistoryForward => None,
            KeyCommand::CloseSession => {
                let ids = ui::selection::close_targets(current, &self.clan.selection());
                if !ids.is_empty() {
                    self.request_close(ids);
                }
                None
            }
            KeyCommand::QueueSlot(slot) => {
                match attention::queue_slot(
                    &mut self.attention,
                    current.and_then(|id| snapshot.node(id)),
                    slot,
                    now_ms(),
                ) {
                    attention::SlotOutcome::Jump(id) => Some(id),
                    attention::SlotOutcome::Changed => {
                        self.overlays_changed = true;
                        self.farm.set_attention(self.attention.ordered_entries());
                        None
                    }
                    attention::SlotOutcome::Unchanged => None,
                }
            }
            KeyCommand::Whip => {
                let ids = ui::selection::whip_targets(current, &self.clan.selection());
                if !ids.is_empty() {
                    self.request_whip(ids);
                }
                None
            }
        };
        if let Some(id) = target {
            self.select_and_focus(id);
            if matches!(
                command,
                KeyCommand::NextNode | KeyCommand::PrevNode | KeyCommand::QueueSlot(_)
            ) {
                self.bring_forward = Some(ui::dock::Pane::Conversation);
            }
        }
    }

    /// How fresh the clan data is; `None` before the first poll.
    fn freshness(&self, now_ms: i64) -> Option<crate::stale::Freshness> {
        let data = self.data.as_ref()?;
        Some(crate::stale::freshness(
            data.fresh_at_ms,
            data.failed_polls,
            now_ms,
            PollerConfig::default().terminals,
        ))
    }

    /// While Orca keeps failing: a banner with the error, how old the data is and "Retry now".
    fn stale_banner(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let Some(crate::stale::Freshness::Failing { age_ms, failures }) = self.freshness(now_ms)
        else {
            return;
        };
        let error = self
            .data
            .as_ref()
            .and_then(|d| d.errors.first().cloned())
            .unwrap_or_default();
        let all_errors = self
            .data
            .as_ref()
            .map(|d| d.errors.join("\n"))
            .unwrap_or_default();
        let shown = age_ms.map_or_else(
            || "no data yet".to_owned(),
            |ms| format!("showing data from {} ago", ui::clan_view::format_age(ms)),
        );
        let retry = egui::Panel::top("stale_banner")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let retry = ui.button("Retry now").clicked();
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("Orca isn't answering ({failures} failed polls): {shown}."),
                    );
                    ui.add(egui::Label::new(egui::RichText::new(error).weak()).truncate())
                        .on_hover_text(all_errors);
                    retry
                })
                .inner
            })
            .inner;
        if retry {
            self.poller.send(PollerCommand::RefreshNow);
        }
    }

    /// A bar offering to clear the filters while the selected node is filtered out.
    fn hidden_selection_notice(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if !self.clan.hidden().contains(&id) {
            return;
        }
        let clear = egui::Panel::top("hidden_selection")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "The selected node is hidden by filter.",
                    );
                    ui.button("Clear filters").clicked()
                })
                .inner
            })
            .inner;
        if clear {
            self.clear_filters();
            self.select_and_focus(id);
        }
    }

    /// The top bar: the app's controls, the King and Status report buttons and plan quotas
    /// above the conversation column, and the needs-you pill at the right end.
    fn top_bar(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let bar = ui.max_rect();
        let row = ui.spacing().interact_size.y;
        let gap = ui.spacing().item_spacing.x;
        let pill = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    bar.min,
                    egui::pos2(bar.right(), bar.top() + row),
                ))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| self.needs_pill(ui),
        );
        let end = pill.response.rect.left() - gap;
        let x = ui::columns::quick_actions_x(
            bar.left(),
            end,
            self.quick_actions_width,
            ui::dock::quick_actions_anchor(self.conversation_left, bar),
        );
        let left = egui::Rect::from_min_size(bar.min, egui::vec2(x - gap - bar.left(), row));
        let right =
            egui::Rect::from_min_max(egui::pos2(x, bar.top()), egui::pos2(end, bar.top() + row));
        // Wraps onto a second line rather than clipping on narrow windows.
        let wrapped = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(left).layout(wrapped),
            |ui| {
                self.top_bar_controls(ui, now_ms);
            },
        );
        // One row, never wrapped: its natural width places it next frame.
        let row_layout = egui::Layout::left_to_right(egui::Align::Center);
        let quick = ui.scope_builder(
            egui::UiBuilder::new().max_rect(right).layout(row_layout),
            |ui| {
                // A window too narrow for the row cuts it rather than covering the pill.
                let mut clip = ui.clip_rect();
                clip.max.x = clip.max.x.min(end);
                ui.set_clip_rect(clip);
                self.king_quick_actions(ui);
                self.quota_chips(ui, now_ms);
            },
        );
        self.quick_actions_width = quick.response.rect.width();
    }

    fn top_bar_controls(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        ui::widgets::app_title(ui);
        if ui
            .selectable_label(self.files.focused, "Files")
            .on_hover_text(format!(
                "{}: Files · {}: Hold",
                self.whip_window
                    .bindings()
                    .label(ui::keys::KeyCommand::ShowFiles),
                self.whip_window
                    .bindings()
                    .label(ui::keys::KeyCommand::ShowHold)
            ))
            .clicked()
        {
            let command = if self.files.focused {
                ui::keys::KeyCommand::ShowHold
            } else {
                ui::keys::KeyCommand::ShowFiles
            };
            self.switch_file_view(ui.ctx(), command);
        }
        ui.separator();
        let can_back = self.history.can_back(self.selected.as_ref());
        if let Some(step) = ui::history::history_buttons(
            ui,
            can_back,
            self.history.can_forward(),
            self.whip_window.bindings(),
        ) {
            self.history_step(step);
        }
        if ui.button("Fit").clicked() {
            self.farm.fit_to_screen();
        }
        ui.separator();
        if let Some(data) = &self.data {
            ui.weak(format!("{} terminals", data.terminals.len()));
            ui.separator();
            self.worktrees.top_bar(ui, &data.worktrees);
        }
        self.automations.top_bar(ui);
        if let Some(freshness) = self.freshness(now_ms)
            && let Some(label) = crate::stale::age_label(freshness)
        {
            ui.separator();
            let color = if freshness.is_failing() {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().warn_fg_color
            };
            ui.colored_label(color, label)
                .on_hover_text("Orca hasn't answered lately: the clan shown may be out of date");
        }
        if ui.button("Refresh").clicked() {
            self.poller.send(PollerCommand::RefreshNow);
        }
        if ui
            .button("Broadcast…")
            .on_hover_text("Select the King and open the broadcast to coordinators")
            .clicked()
        {
            self.select_king();
            self.king.open_broadcast = true;
        }
        self.whip_window.gear_button(ui);
        self.whip_window.button(ui);
        self.notifications_bell(ui);
        self.reports_panel
            .button(ui, self.attention.ordered_entries());
        self.review_badge(ui);
        if ui.button("Chronicle").clicked() {
            self.panes.open_chronicle();
        }
        self.health_badge(ui, now_ms);
        self.updates.show(ui);
        self.close.log_menu(ui, now_ms);
        if let Some(data) = &self.data
            && let Some(first) = data.errors.first()
        {
            ui.separator();
            let text = if data.errors.len() > 1 {
                format!("{first} (+{} more)", data.errors.len() - 1)
            } else {
                first.clone()
            };
            ui.add(
                egui::Label::new(egui::RichText::new(text).color(ui.visuals().error_fg_color))
                    .truncate(),
            )
            .on_hover_text(data.errors.join("\n"));
        }
    }
}

/// Selection history: back and forward over the nodes selected so far.
///
/// Every change of the selected node is recorded once per frame, whoever made it (a click,
/// the keyboard, the palette, a notification, the King's `focus_agent`, a spawned session
/// being selected), so back always returns to what was on screen before the jump.
impl StrongholdApp {
    /// Records the selected node if it changed since the last frame.
    fn record_selection(&mut self) {
        self.history.record(self.selected.as_ref());
    }

    /// Selects the previous or next node in the history and centers the clan on it.
    fn history_step(&mut self, step: ui::history::HistoryStep) {
        let target = match step {
            ui::history::HistoryStep::Back => self.history.back(self.selected.as_ref()),
            ui::history::HistoryStep::Forward => self.history.forward(),
        };
        let Some(id) = target else {
            return;
        };
        self.clan.set_selected(Some(&id));
        if self.clan.is_visible(&id) {
            self.clan.center_on(&id);
        }
        self.selected = Some(id);
        self.request_hold_focus();
    }
}

/// Multi-selection: several nodes selected in the clan (box or Shift/Cmd-click).
impl StrongholdApp {
    /// The "N selected" panel, in the conversation column while 2+ nodes are selected.
    fn selection_contents(&mut self, ui: &mut egui::Ui) {
        let selection = self.clan.selection();
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let nodes: Vec<&Node> = selection
            .iter()
            .filter_map(|id| snapshot.node(id))
            .collect();
        match ui::selection::selection_panel(ui, &nodes) {
            Some(ui::selection::SelectionAction::SelectOnly(id)) => {
                self.clan.set_selected(Some(&id));
                self.clan.center_on(&id);
                self.selected = Some(id);
            }
            Some(ui::selection::SelectionAction::Close) => {
                self.request_close(selection.into_iter().collect());
            }
            Some(ui::selection::SelectionAction::Whip) => {
                self.request_whip(selection.into_iter().collect());
            }
            Some(ui::selection::SelectionAction::Clear) => {
                self.clan.set_selected(None);
                self.selected = None;
            }
            None => {}
        }
    }
}

/// Closing (killing) sessions: requests from the terminal panel, the clan's context menu, `x`
/// and the sidebar's "Close shown…" open one confirmation dialog; confirmed steps run on the
/// action runner.
impl StrongholdApp {
    fn request_close(&mut self, ids: Vec<NodeId>) {
        self.close.request(ui::close::CloseRequest::Nodes(ids));
    }

    /// Collects cleanup results even when the panel is hidden, and draws its hammer.
    fn worktree_cleanup(&mut self, ctx: &egui::Context, now_ms: i64) {
        let worktrees = self.data.as_ref().map(|d| &d.worktrees[..]);
        if self.worktrees.tick(worktrees, now_ms) {
            self.poller.send(PollerCommand::RefreshNow);
        }
        let ready = self
            .snapshot
            .as_ref()
            .map(|s| {
                s.nodes
                    .iter()
                    .filter(|n| {
                        crate::wrap_up::ready_to_wrap(
                            n,
                            self.attention.ordered_entries(),
                            s,
                            self.worktrees.stale_plan(),
                            now_ms,
                        )
                    })
                    .map(|n| n.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.farm.set_ready_to_wrap(ready);
        self.worktrees
            .tick_auto(*self.whip_window.worktree_settings(), now_ms);
        if !std::mem::take(&mut self.cleanup_in_farm) {
            self.worktrees.hammer(ctx, self.whip_window.art());
        }
    }

    /// Draws the dialog and submits a confirmed plan's steps, in order.
    fn close_dialog(&mut self, ctx: &egui::Context) {
        let terminals = self.data.as_ref().map_or(&[][..], |d| &d.terminals[..]);
        let was_open = self.close.is_open();
        let confirmed = self.close.show(
            ctx,
            self.snapshot.as_ref(),
            terminals,
            self.clan.hidden(),
            self.worktrees.stale_plan(),
        );
        if was_open && !self.close.is_open() {
            ui::keys::focus_hold(ctx);
        }
        if let Some((plan, labels)) = confirmed {
            log::info!("closing sessions: {:?}", plan.steps);
            self.stop_envoy_if_closed(&plan);
            self.certify_closing(&plan);
            let ids: Vec<_> = plan
                .actions()
                .into_iter()
                .map(|action| self.actions.submit(action))
                .collect();
            self.close.started(plan, labels, &ids, now_ms());
        }
    }
}

/// Saving and restoring UI state between launches.
impl StrongholdApp {
    fn restore_state(&mut self, storage: Option<&dyn eframe::Storage>) {
        let Some(state) = storage.and_then(PersistedState::load) else {
            return;
        };
        if let Some(panes) = state.panes.as_deref().and_then(|saved| {
            ui::dock::PaneLayout::decode_with_windows(saved, state.pane_windows.clone())
        }) {
            self.panes = panes;
        }
        self.spawn.dialog.restore(state.spawn);
        self.panes.notifications = state.notifications_panel;
        self.gates.seen = state.seen_gates;
        self.chat_hidden = state.chat_hidden;
        self.input.summary_collapsed = state.summary_collapsed;
        self.filter = state.filter;
        self.farm.set_rooms(state.farm_rooms);
        self.farm.three_d.enabled = state.hold_3d;
        self.farm.three_d.camera = state.hold_3d_camera;
        self.farm.three_d.camera.sanitize();
        self.farm.three_d.walk = state.hold_3d_walk;
        self.farm.three_d.sanitize_walk();
        self.files.restore_recent(state.recent_files);
        self.search
            .set_recents(ui::commands::Recents::from_keys(&state.recent_actions));
    }

    fn persisted_state(&self) -> PersistedState {
        PersistedState {
            spawn: self.spawn.dialog.memory(),
            seen_gates: self.gates.seen.clone(),
            chat_hidden: self.chat_hidden,
            summary_collapsed: self.input.summary_collapsed,
            filter: self.filter.clone(),
            recent_actions: self.search.recents().keys(),
            recent_files: self.files.recent().to_vec(),
            panes: self.panes.encode(),
            pane_windows: self.panes.windows().to_vec(),
            notifications_panel: self.panes.notifications,
            farm_rooms: self.farm.rooms().clone(),
            hold_3d: self.farm.three_d.enabled,
            hold_3d_camera: self.farm.three_d.camera.clone(),
            hold_3d_walk: self.farm.three_d.walk.clone(),
            ..PersistedState::default()
        }
    }
}

impl eframe::App for StrongholdApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let state = self.persisted_state();
        state.save(storage);
    }

    fn auto_save_interval(&self) -> Duration {
        AUTOSAVE
    }

    fn on_exit(&mut self) {
        self.envoy_core.facts.kill_all();
        // A dwarf closed just before quitting still gets its certificate.
        if !self.embalmer.flush(std::time::Duration::from_millis(1500)) {
            log::warn!("graveyard: certificates may not all be written at quit");
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The saved palette, at startup and as soon as Settings changes it.
        ui::theme::set_direction(ctx, self.whip_window.interface_palette());
        if let Some(spend) = self.spend.latest() {
            self.farm.spend = spend;
        }
        self.spend
            .name_dwarves(self.snapshot.as_ref(), self.claude_data.as_ref());
        self.frame_stats.tick(ctx);
        self.updates.poll(ctx);
        self.poll_gates();
        if let Some(hotkey) = &mut self.hotkey {
            hotkey.poll(ctx);
        }
        let mut rebuild = self.envoy_session.poll();
        rebuild |= self.automations.tick(ctx, now_ms());
        if let Some(data) = self.poller.latest() {
            log::debug!(
                "snapshot: {} terminals, {} runs, {} workers, {} errors",
                data.terminals.len(),
                data.runs.len(),
                data.workers.len(),
                data.errors.len()
            );
            self.inspector.session.poll();
            self.inspector.session.reload();
            self.lorekeeper.session.poll();
            self.lorekeeper.session.reload();
            self.claude.watch_lorekeeper(
                self.lorekeeper
                    .session
                    .observed_handle(&data.terminals)
                    .zip(self.lorekeeper.session.saved.as_ref())
                    .map(|(handle, saved)| (handle.to_owned(), saved.mode)),
            );
            self.claude.send_terminals(data.terminals.clone());
            self.claude.watch_forwards(data.declared_coordinators());
            let mut data = data;
            // An in-flight poll can still contain a gate whose resolution just succeeded.
            for gates in data.gates.values_mut() {
                gates.retain(|g| !self.gates.resolved.contains(&g.id));
            }
            if let Some(claude) = &self.claude_data {
                data.forwards.clone_from(&claude.forwards);
                claude.apply_identities(&mut data.terminals);
            }
            if let Some(screen) = &self.screen
                && let Some(old) = &self.data
            {
                if let Some(verdict) = old.needs_input.get(&screen.handle) {
                    data.needs_input
                        .insert(screen.handle.clone(), verdict.clone());
                }
                if let Some(prompt) = old.pending_prompts.get(&screen.handle) {
                    data.pending_prompts
                        .insert(screen.handle.clone(), prompt.clone());
                }
                if let Some(composer) = old.composers.get(&screen.handle) {
                    data.composers.insert(screen.handle.clone(), *composer);
                }
            }
            self.envoy_session.reconcile(&data);
            self.lorekeeper.session.reconcile(&data);
            self.inspector.session.reconcile(&data);
            for message in self.traffic.inbox.update(&data.inbox, now_ms()) {
                self.traffic.push(message);
            }
            self.chronicle.observe(&data);
            self.data = Some(data);
            rebuild = true;
        }
        if let Some(claude) = self.claude.latest() {
            log::debug!(
                "claude: {} mapped terminals, {} sessions with subagents, {} subagents",
                claude.session_by_handle.len(),
                claude.subagents.values().filter(|a| !a.is_empty()).count(),
                claude.subagent_count()
            );
            if let Some(data) = &mut self.data {
                data.forwards.clone_from(&claude.forwards);
                claude.apply_identities(&mut data.terminals);
            }
            if let Some(data) = &self.data {
                self.poller
                    .send(crate::poller::PollerCommand::SessionIdentities(
                        data.terminals.clone(),
                    ));
            }
            let sources = self
                .data
                .as_ref()
                .into_iter()
                .flat_map(|data| data.terminals.iter())
                .filter_map(|t| {
                    let agent = t.effective_identity()?.clone();
                    Some((t.handle.clone(), (agent, prompt_reference(&claude, t)?)))
                })
                .collect();
            self.poller
                .send(crate::poller::PollerCommand::PromptSources(sources));
            self.claude_data = Some(claude);
            rebuild = true;
        }
        if let Some(update) = self.poller.latest_screen()
            && Some(&update.handle) == self.watched_screen.as_ref()
        {
            if self.input.observe_prompt(&update) {
                self.remove_attention(&NodeId::terminal(&update.handle));
            }
            // The selected terminal's screen is read every 500 ms, fresher than the poller's
            // background sampling, so its prompt verdict overrides the sampled one.
            if update.error.is_none()
                && let Some(data) = &mut self.data
            {
                let agent = data
                    .terminal(&update.handle)
                    .and_then(|t| t.effective_identity().cloned());
                let prompt = update.pending_prompt.as_deref().cloned();
                if data.pending_prompts.get(&update.handle) != Some(&prompt) {
                    data.pending_prompts
                        .insert(update.handle.clone(), prompt.clone());
                    rebuild = true;
                }
                let verdict = crate::detect::detect_prompt(&update.lines, agent.as_ref());
                if data.needs_input.get(&update.handle) != Some(&verdict) {
                    data.needs_input.insert(update.handle.clone(), verdict);
                    rebuild = true;
                }
                let composer = crate::detect::composer_state(&update.lines, agent.as_ref());
                if data.composers.get(&update.handle) != Some(&composer) {
                    data.composers.insert(update.handle.clone(), composer);
                    rebuild = true;
                }
            }
            self.screen = Some(update);
        }
        self.sync_envoy_core();
        match self
            .envoy_core
            .reconcile_attention(&mut self.attention, now_ms())
        {
            Ok(changed) => rebuild |= changed,
            Err(error) => log::warn!("Envoy attention items: {error}"),
        }
        match self.envoy_core.sweep_asks(
            &mut self.attention,
            self.whip_window.envoy().ask_idle_days,
            now_ms(),
        ) {
            Ok(Some(retired)) => {
                self.notifications.retire(&retired);
                rebuild = true;
            }
            Ok(None) => {}
            Err(error) => log::warn!("Envoy ask expiry: {error}"),
        }
        rebuild |= self.poll_whip();
        rebuild |= std::mem::take(&mut self.overlays_changed);
        self.poll_quota();
        self.poll_playbook();
        if rebuild && let Some(data) = &self.data {
            let now = now_ms();
            let mut snapshot = ClanSnapshot::build_with_stalled(
                data,
                self.claude_data.as_ref(),
                &self.whip_status.escalated,
                now,
            );
            snapshot.mark_envoy(self.envoy_session.handle(), self.envoy_status());
            let librarian = self.lorekeeper.session.observed_handle(&data.terminals);
            snapshot.mark_lorekeeper(librarian);
            snapshot.mark_inspector(self.inspector.session.observed_handle(&data.terminals));
            snapshot.inspector_target = self
                .snapshot
                .as_ref()
                .and_then(|s| s.inspector_target.clone());
            self.automations
                .snapshot
                .label_nodes(&mut snapshot, &data.terminals);
            snapshot.lorekeeper_activity = self
                .claude_data
                .as_ref()
                .and_then(|c| c.lorekeeper_activity.as_ref())
                .filter(|(handle, _)| Some(handle.as_str()) == librarian)
                .map(|(_, activity)| *activity);
            if let Err(error) =
                self.attention
                    .refresh_reports(data, &snapshot, self.claude_data.as_ref())
            {
                log::warn!("agent reports: {error}");
            }
            self.asks.prune(data, self.claude_data.as_ref());
            snapshot.mark_waiting(&self.asks.waiting(data, self.claude_data.as_ref()));
            self.finished.prune(now, crate::model::RELEASED_FADE_MS);
            snapshot.add_finished(self.finished.maintenance());
            snapshot.add_finished(self.finished.recent(now, crate::model::RELEASED_FADE_MS));
            snapshot.mark_parked(self.parking.entries());
            self.recovery.submit(&snapshot, data);
            for gone in self.parking.prune_gone(data) {
                log::info!(
                    "parked {} ({}) is gone: its terminal closed",
                    gone.label,
                    gone.handle
                );
            }
            snapshot.mark_parked(self.parking.entries());
            for gone in self.risen.prune_gone(data) {
                log::info!(
                    "risen {} ({}) is gone: its terminal closed",
                    gone.label,
                    gone.handle
                );
            }
            snapshot.mark_risen(self.risen.entries());
            self.attention.reconcile(Some(data), &snapshot);
            snapshot.apply_reports(self.attention.ordered_entries());
            if let Some(previous) = &self.snapshot {
                snapshot.waiting_on_karl = previous.waiting_on_karl.clone();
            }
            let waiting = crate::waiting::WaitingOnKarl::collect(
                data,
                &snapshot,
                &self.review.queue,
                self.attention.ordered_entries(),
                now,
            );
            snapshot.apply_waiting_on_karl(waiting);
            self.farm.set_attention(self.attention.ordered_entries());
            self.clan.set_hidden(&self.filter.hidden(&snapshot));
            self.clan.sync(&snapshot);
            if let Some(claude) = &self.claude_data {
                self.clan.set_usage(claude.node_usages(&snapshot.nodes));
                self.clan
                    .set_building(claude.building_nodes(&snapshot.nodes));
            }
            if let Some(id) = &self.selected
                && snapshot.node(id).is_none()
            {
                self.selected = None;
            }
            self.history.prune(|id| snapshot.node(id).is_some());
            self.recovery_panel.set_clan(&snapshot);
            self.snapshot = Some(snapshot);
            self.sidebar_cache.snapshot_changed();
            self.search.snapshot_changed();
            self.whip_log.snapshot_changed();
            self.feed_whip();
            self.notify_needs_input();
            self.notify_gates();
            self.spawn_select_pending();
        }
        self.refresh_needs(now_ms());
        self.poll_notifications(ctx);
        for message in self.claude.terminal_sends() {
            self.traffic.push(message);
        }
        let file_events = self.claude.file_events();
        let file_bindings = if file_events.is_empty() {
            Vec::new()
        } else {
            self.claude_data
                .as_ref()
                .map(crate::file_activity::bindings)
                .unwrap_or_default()
        };
        for event in file_events {
            if !file_bindings.contains(&event.binding) {
                continue;
            }
            if now_ms() - event.at_ms > 1500 {
                continue;
            }
            let Some(data) = &self.data else { continue };
            if !event.binding.current(&data.terminals) {
                continue;
            }
            let Some(snapshot) = &self.snapshot else {
                continue;
            };
            if let Some(crate::traffic::Endpoint::Node(id)) =
                crate::traffic::resolve(snapshot, &event.binding.actor)
            {
                log::debug!(target: "stronghold::activity", "delivered actor={} kind={:?}", id.0, event.kind);
                self.farm
                    .file_activity(id, event.kind, ctx.input(|i| i.time));
            }
        }
        self.poll_traffic(ctx);
        self.poll_state_pops(ctx);
        self.poll_chat();
        self.talk_logic(ctx);
        let envoy_before = self.envoy_status();
        self.poll_status_summaries(ctx);
        self.poll_graveyard(ctx);
        self.poll_control(ctx);
        self.recovery_panel.poll(ctx);
        while let Some(result) = self.recovery_panel.take_notice() {
            self.result_notice("Restart recovery", result);
        }
        self.poll_review(ctx);
        self.poll_envoy();
        self.linear.poll();
        self.poll_envoy_visuals(ctx);
        self.poll_lorekeeper(ctx);
        self.poll_inspector(ctx);
        self.poll_health();
        self.overlays_changed |= envoy_before != self.envoy_status();
        self.poll_whip_now();
        self.poll_spawn();
        self.poll_quick_commands();
        self.run_finish_closes();
        for result in self.actions.poll() {
            for command in result.action.prompt_refresh() {
                self.poller.send(command);
            }
            if matches!(result.action, crate::actions::Action::CompleteTodo { .. }) {
                self.reports_panel.error = result
                    .outcome
                    .as_ref()
                    .err()
                    .map(|e| format!("Could not complete todo: {e}"));
                self.overlays_changed = true;
            }
            if result.outcome.is_ok()
                && matches!(
                    result.action,
                    crate::actions::Action::CloseTerminal { .. }
                        | crate::actions::Action::WorkerStop { .. }
                )
            {
                self.remove_attention(&NodeId::terminal(result.action.handle()));
                self.overlays_changed = true;
            }
            self.wrap_up_result(&result);
            if result.outcome.is_ok()
                && matches!(
                    result.action,
                    crate::actions::Action::AcknowledgeReport { .. }
                )
            {
                self.overlays_changed = true;
            }
            self.orca_review_done(&result);
            self.control_action_done(&result);
            self.envoy_action_done(&result);
            if result.outcome.is_ok()
                && let crate::actions::Action::CheckedSend { handle, .. } = &result.action
            {
                self.remove_attention(&NodeId::terminal(handle));
            }
            if self.input.on_result(&result, now_ms()) {
                self.poller.send(PollerCommand::RefreshScreen);
            }
            if let (Err(error), crate::actions::Action::CloseTerminal { handle, tab }) =
                (&result.outcome, &result.action)
                && !error.starts_with(crate::actions::CLOSED_BUT_REPORTS_FAILED)
            {
                self.envoy_core.close_failed(handle);
                self.graveyard_close_failed(handle, *tab);
            }
            if self.close.on_result(&result, now_ms()) {
                self.poller.send(PollerCommand::RefreshNow);
            }
        }
        self.sync_screen_watch();
        self.sync_transcript();
        self.publish_control_status();
        ctx.request_repaint_after(TICK);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now_ms = now_ms();
        self.orca_link_dialog(ui.ctx());
        let modal_open = self.modal_open();
        if !modal_open && !self.files.focused && !self.panes.is_popped(ui::dock::Pane::Farm) {
            self.prepare_hold_focus(ui.ctx());
        }
        self.ledger_modal(ui.ctx(), now_ms);
        let plot = self.graveyard.poll().clone();
        self.graveyard_panel
            .set_recovery_busy(self.recovery_panel.is_raising());
        self.graveyard_panel.show_modal(ui.ctx(), &plot);
        self.recovery_panel
            .set_summon_busy(self.graveyard_panel.is_summoning());
        self.recovery_panel.show_modal(ui.ctx());
        if let Some(result) = self.graveyard_panel.take_summon_result() {
            self.graveyard_summon_result(result);
        }
        self.talk_ui(ui.ctx());
        self.dictation_frame(ui.ctx());
        self.sync_voice_target(ui.ctx());
        if !self.modal_open() {
            self.search_palette(ui.ctx());
            self.keyboard(ui.ctx());
        }
        let top_bar = egui::Panel::top("top_bar")
            .frame(
                egui::Frame::side_top_panel(ui.style())
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ui, |ui| self.top_bar(ui, now_ms));
        let toast_top = self
            .notification_permission_banner(ui)
            .unwrap_or(top_bar.response.rect.bottom());
        self.chronicle.tick(ui.ctx(), now_ms);
        let toast_top = self.away_card(ui).unwrap_or(toast_top);
        if let Some(location) =
            ui::file_viewer::take_request(ui.ctx()).or(self.files.requested.take())
        {
            self.files.open(ui.ctx(), location);
            self.reports_panel.close();
            self.ledger_panel.close_for_file(ui.ctx());
            self.files.focused = !self.panes.is_popped(ui::dock::Pane::Files);
            if !self.files.focused {
                self.panes.activate(ui::dock::Pane::Files);
            }
            self.farm.three_d.release_mouse();
        }
        if self.files.focused {
            egui::CentralPanel::default().show(ui, |ui| self.files.show(ui));
        } else {
            self.panes(ui, now_ms);
        }
        if std::mem::take(&mut self.files.pop_requested) {
            self.files.focused = false;
            self.panes.open_files();
            self.panes.pop_out(ui::dock::Pane::Files);
        }
        self.pane_windows(ui.ctx(), now_ms);
        if !self.files.focused && !self.panes.is_popped(ui::dock::Pane::Farm) {
            self.focus_hold(ui.ctx());
        }
        self.notification_toasts(ui.ctx(), toast_top);
        self.close_dialog(ui.ctx());
        self.worktree_cleanup(ui.ctx(), now_ms);
        self.wrap_up_ui(ui.ctx());
        let report_response = self.reports_panel.show(
            ui.ctx(),
            self.attention.ordered_entries(),
            self.attention.asks(),
            self.snapshot.as_ref().unwrap_or(&ClanSnapshot::default()),
            Some(crate::ui::agent_reports::EnvoyReview {
                panel: &mut self.envoy_panel,
                drafts: self.envoy_core.drafts(),
                inbox: self.envoy_core.inbox(),
                dry_run: self.envoy_core.settings().dry_run,
            }),
        );
        self.report_actions(ui.ctx(), report_response);
        self.needs_panel(ui.ctx());
        let terminals = self
            .data
            .as_ref()
            .map_or(&[][..], |d| d.terminals.as_slice());
        if let Some(handle) = self.automations.show(ui.ctx(), terminals) {
            self.select_and_focus(NodeId::terminal(&handle));
            self.actions
                .submit(crate::actions::Action::Switch { handle });
        }
        self.settings_window(ui.ctx(), now_ms);
        if self.whip_window.take_whip_stalled() {
            self.request_whip_stalled(None);
        }
        self.whip_now_dialogs(ui.ctx(), now_ms);
        self.spawn_dialog(ui.ctx());
        self.record_selection();
        self.sync_screen_watch();
        if !self.panes.is_popped(ui::dock::Pane::Farm) {
            self.farm.three_d.finish_frame(ui.ctx());
        }
    }
}

/// A repaint callback for background threads that draws one frame. `request_repaint` would
/// draw two (egui lets frame-delayed responses settle), doubling what each data arrival costs.
fn repaint_once(ctx: &egui::Context) -> Box<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Box::new(move || ctx.request_repaint_after(REPAINT_SOON))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn open_in_browser(url: &str) {
    if !crate::notify::agent::is_web_url(url) {
        log::warn!("browser: rejected a non-web link");
        return;
    }
    let url = url.to_owned();
    std::thread::spawn(move || {
        if let Err(error) = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .status()
        {
            log::warn!("browser: could not open link: {error}");
        }
    });
}
