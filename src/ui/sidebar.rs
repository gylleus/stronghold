//! Sidebar: runs and loose terminals grouped by repo, and clan filters.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Rect, Sense, Ui, collapsing_header::CollapsingState, vec2};

use crate::attention::needs::{NeedsItem, NeedsKind, NeedsSummary, NeedsTarget};
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState, RepoIndex, TaskCounts};
use crate::park::RESTING_AREA;
use crate::risen::RisenAgent;
use crate::ui::clan_view::{kind_label, state_label};
use crate::ui::{
    icons, kit,
    tokens::{self, Tone, space, ty},
};

pub use crate::model::{NO_REPO, node_repo, repo_of};

const ALL_STATES: [NodeState; 6] = [
    NodeState::Working,
    NodeState::NeedsInput,
    NodeState::Stalled,
    NodeState::Idle,
    NodeState::Done,
    NodeState::Failed,
];
const ALL_KINDS: [NodeKind; 8] = [
    NodeKind::Envoy,
    NodeKind::Lorekeeper,
    NodeKind::Inspector,
    NodeKind::Coordinator,
    NodeKind::Attendant,
    NodeKind::Worker,
    NodeKind::Terminal,
    NodeKind::Subagent,
];

/// Which nodes the farm shows. Empty sets mean "all".
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ClanFilter {
    pub repos: BTreeSet<String>,
    pub states: BTreeSet<NodeState>,
    pub kinds: BTreeSet<NodeKind>,
    /// Show live terminals outside any run.
    pub show_loose: bool,
    /// Show recently released (fading) workers.
    pub show_released: bool,
    /// Case-insensitive substring of a node's label, branch, run objective or repo.
    pub text: String,
}

impl Default for ClanFilter {
    fn default() -> Self {
        Self {
            repos: BTreeSet::new(),
            states: BTreeSet::new(),
            kinds: BTreeSet::new(),
            show_loose: true,
            show_released: true,
            text: String::new(),
        }
    }
}

impl ClanFilter {
    /// Whether `node` is shown. The king always is.
    pub fn matches(&self, node: &Node, snapshot: &ClanSnapshot) -> bool {
        if node.kind == NodeKind::King {
            return true;
        }
        if !self.show_loose && node.kind == NodeKind::Terminal {
            return false;
        }
        if !self.show_released && node.released_at_ms.is_some() {
            return false;
        }
        if !self.states.is_empty() && !self.states.contains(&node.state) {
            return false;
        }
        if !self.kinds.is_empty() && !self.kinds.contains(&node.kind) {
            return false;
        }
        if !self.repos.is_empty() && !self.repos.contains(&node_repo(node, snapshot)) {
            return false;
        }
        let needle = self.text.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        let objective = node
            .run_id
            .as_deref()
            .and_then(|r| snapshot.run(r))
            .and_then(|r| r.objective.as_deref());
        let repo = node_repo(node, snapshot);
        [
            Some(node.label.as_str()),
            node.branch.as_deref(),
            objective,
            Some(repo.as_str()).filter(|r| *r != NO_REPO),
        ]
        .into_iter()
        .flatten()
        .any(|s| s.to_lowercase().contains(&needle))
    }

    /// IDs of the snapshot's nodes this filter hides.
    pub fn hidden(&self, snapshot: &ClanSnapshot) -> BTreeSet<NodeId> {
        snapshot
            .nodes
            .iter()
            .filter(|n| !self.matches(n, snapshot))
            .map(|n| n.id.clone())
            .collect()
    }

    /// Whether this filter can hide anything.
    pub fn is_active(&self) -> bool {
        *self != Self::default()
    }
}

/// Like [`ClanSnapshot::node`], but also works on snapshots assembled by hand.
fn find_node<'a>(snapshot: &'a ClanSnapshot, id: &NodeId) -> Option<&'a Node> {
    snapshot
        .node(id)
        .or_else(|| snapshot.nodes.iter().find(|n| &n.id == id))
}

pub fn repo_counts(snapshot: &ClanSnapshot) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for node in snapshot.agent_nodes() {
        *counts.entry(node_repo(node, snapshot)).or_insert(0) += 1;
    }
    counts
}

pub fn state_counts(snapshot: &ClanSnapshot) -> BTreeMap<NodeState, usize> {
    let mut counts = BTreeMap::new();
    for node in snapshot.agent_nodes() {
        *counts.entry(node.state).or_insert(0) += 1;
    }
    counts
}

pub fn kind_counts(snapshot: &ClanSnapshot) -> BTreeMap<NodeKind, usize> {
    let mut counts = BTreeMap::new();
    for node in snapshot.agent_nodes() {
        *counts.entry(node.kind).or_insert(0) += 1;
    }
    counts
}

/// Toggles `key` in a set where empty means "all of `universe`"; a set that ends up holding
/// every member of `universe` collapses back to empty.
pub fn toggle_member<K: Ord + Clone>(set: &mut BTreeSet<K>, universe: &[K], key: &K) {
    if set.is_empty() {
        set.extend(universe.iter().filter(|k| *k != key).cloned());
    } else if !set.remove(key) {
        set.insert(key.clone());
    }
    if universe.iter().all(|k| set.contains(k)) {
        set.clear();
    }
}

/// Toggles a chip: selected chips narrow the set; none selected means "all".
pub fn toggle_chip<K: Ord>(set: &mut BTreeSet<K>, key: K) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

/// Whether `key` passes a set where empty means "all".
fn is_on<K: Ord>(set: &BTreeSet<K>, key: &K) -> bool {
    set.is_empty() || set.contains(key)
}

/// One row of the run list.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: String,
    pub objective: Option<String>,
    pub coordinator_state: Option<NodeState>,
    pub tasks: Option<TaskCounts>,
    pub workers: usize,
    /// Latest terminal output among the run's nodes.
    pub last_activity_ms: Option<i64>,
}

/// The snapshot's runs, most recently active first.
pub fn run_rows(snapshot: &ClanSnapshot) -> Vec<RunRow> {
    let mut rows: Vec<RunRow> = snapshot
        .runs
        .iter()
        .map(|run| {
            let nodes: Vec<&Node> = snapshot.nodes_in_run(&run.id).collect();
            RunRow {
                id: run.id.clone(),
                objective: run.objective.clone(),
                coordinator_state: run
                    .coordinator
                    .as_ref()
                    .and_then(|c| find_node(snapshot, c))
                    .map(|n| n.state),
                tasks: run.task_counts,
                workers: nodes.iter().filter(|n| n.kind == NodeKind::Worker).count(),
                last_activity_ms: nodes.iter().filter_map(|n| n.last_output_ms).max(),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.last_activity_ms
            .cmp(&a.last_activity_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

/// One repo of the sidebar: its runs and loose terminals.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoGroup {
    pub repo: String,
    /// The repo's runs, most recently active first.
    pub runs: Vec<RunRow>,
    /// Live terminals of the repo outside any run, by label.
    pub loose: Vec<LooseRow>,
    /// Nodes of the repo per state (runs and loose terminals, subagents included).
    pub states: BTreeMap<NodeState, usize>,
}

/// A loose terminal row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LooseRow {
    pub id: NodeId,
    pub label: String,
    pub state: NodeState,
    /// "Risen 13 Nov · was closed 2 Oct" when it was summoned back from the graveyard.
    pub risen: Option<String>,
}

/// Runs and loose terminals grouped by repo, repos by name with [`NO_REPO`] last.
pub fn repo_groups(snapshot: &ClanSnapshot) -> Vec<RepoGroup> {
    let index = RepoIndex::new(snapshot);
    let mut out: BTreeMap<(bool, String), RepoGroup> = BTreeMap::new();
    fn entry<'a>(
        out: &'a mut BTreeMap<(bool, String), RepoGroup>,
        repo: &str,
    ) -> &'a mut RepoGroup {
        out.entry((repo == NO_REPO, repo.to_string()))
            .or_insert_with(|| RepoGroup {
                repo: repo.to_string(),
                runs: Vec::new(),
                loose: Vec::new(),
                states: BTreeMap::new(),
            })
    }
    for row in run_rows(snapshot) {
        let repo = index.run(&row.id).unwrap_or(NO_REPO);
        entry(&mut out, repo).runs.push(row);
    }
    for node in snapshot.agent_nodes() {
        // Parked agents sleep in their own group, last, without state counts.
        if node.is_parked() {
            let group = out
                .entry((true, RESTING_AREA.to_string()))
                .or_insert_with(|| RepoGroup {
                    repo: RESTING_AREA.to_string(),
                    runs: Vec::new(),
                    loose: Vec::new(),
                    states: BTreeMap::new(),
                });
            group.loose.push(LooseRow {
                id: node.id.clone(),
                label: node.label.clone(),
                state: node.state,
                risen: snapshot.risen.get(&node.id).map(RisenAgent::caption),
            });
            continue;
        }
        let repo = index.node(&node.id).unwrap_or(NO_REPO);
        let group = entry(&mut out, repo);
        *group.states.entry(node.state).or_insert(0) += 1;
        if matches!(
            node.kind,
            NodeKind::Terminal | NodeKind::Lorekeeper | NodeKind::Inspector
        ) {
            group.loose.push(LooseRow {
                id: node.id.clone(),
                label: node.label.clone(),
                state: node.state,
                risen: snapshot.risen.get(&node.id).map(RisenAgent::caption),
            });
        }
    }
    let mut out: Vec<RepoGroup> = out.into_values().collect();
    for group in &mut out {
        group
            .loose
            .sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
    }
    out
}

/// "3 ready · 2 running · 14 done", listing only non-zero buckets.
pub fn task_summary(counts: &TaskCounts) -> String {
    let parts = [
        (counts.pending, "pending"),
        (counts.ready, "ready"),
        (counts.dispatched, "running"),
        (counts.blocked, "blocked"),
        (counts.failed, "failed"),
        (counts.completed, "done"),
        (counts.other, "other"),
    ];
    let text: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, label)| format!("{n} {label}"))
        .collect();
    if text.is_empty() {
        "no tasks".to_string()
    } else {
        text.join(" · ")
    }
}

/// What the user did in the sidebar this frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidebarResponse {
    /// A run was clicked: focus the farm on it.
    pub focus_run: Option<String>,
    /// A repo header was clicked: focus the farm on its region.
    pub focus_repo: Option<String>,
    /// A loose terminal was clicked: pan the farm onto it (it is also in `select`).
    pub focus_node: Option<NodeId>,
    /// A node to select (the clicked run's coordinator).
    pub select: Option<NodeId>,
    /// The filter changed this frame.
    pub filter_changed: bool,
    /// "Close shown…" was clicked: ask to close the nodes the filter shows.
    pub close_shown: bool,
    /// A repo header's "+" was clicked: open "New dwarf…" for that repo.
    pub new_session_repo: Option<String>,
    /// A "Needs you" row was clicked: open what it points to.
    pub needs: Option<NeedsTarget>,
    /// "All reports" was clicked: open the Reports window.
    pub open_reports: bool,
}

/// What the sidebar shows of one snapshot, derived once per snapshot rather than every frame.
#[derive(Debug, Default)]
pub struct SidebarCache {
    derived: Option<Derived>,
    /// Nodes a filter hides, for the filter it was counted for.
    hidden: Option<(ClanFilter, usize)>,
}

#[derive(Debug)]
struct Derived {
    groups: Vec<RepoView>,
    repos: BTreeMap<String, usize>,
    states: BTreeMap<NodeState, usize>,
    kinds: BTreeMap<NodeKind, usize>,
}

/// A repo group with its runs' display text.
#[derive(Debug)]
struct RepoView {
    repo: String,
    runs: Vec<RunView>,
    loose: Vec<LooseRow>,
    states: BTreeMap<NodeState, usize>,
}

impl RepoView {
    fn new(group: RepoGroup) -> Self {
        Self {
            repo: group.repo,
            runs: group.runs.into_iter().map(RunView::new).collect(),
            loose: group.loose,
            states: group.states,
        }
    }
}

/// A run row with its display text.
#[derive(Debug)]
struct RunView {
    row: RunRow,
    title: String,
    summary: String,
}

impl RunView {
    fn new(row: RunRow) -> Self {
        let tasks = row
            .tasks
            .as_ref()
            .map_or_else(|| "tasks unknown".to_string(), task_summary);
        let workers = match row.workers {
            1 => "1 worker".to_string(),
            n => format!("{n} workers"),
        };
        Self {
            title: row.objective.clone().unwrap_or_else(|| row.id.clone()),
            summary: format!("{tasks} · {workers}"),
            row,
        }
    }
}

impl SidebarCache {
    /// Call when the snapshot changes.
    pub fn snapshot_changed(&mut self) {
        *self = Self::default();
    }

    fn derived(&mut self, snapshot: &ClanSnapshot) -> &Derived {
        self.derived.get_or_insert_with(|| Derived {
            groups: repo_groups(snapshot)
                .into_iter()
                .map(RepoView::new)
                .collect(),
            repos: repo_counts(snapshot),
            states: state_counts(snapshot),
            kinds: kind_counts(snapshot),
        })
    }

    fn hidden_count(&mut self, snapshot: &ClanSnapshot, filter: &ClanFilter) -> usize {
        match &self.hidden {
            Some((cached, count)) if cached == filter => *count,
            _ => {
                let count = filter.hidden(snapshot).len();
                self.hidden = Some((filter.clone(), count));
                count
            }
        }
    }
}

/// Draws the repo tree and filter controls; edits `filter` in place.
pub fn sidebar(ui: &mut Ui, snapshot: &ClanSnapshot, filter: &mut ClanFilter) -> SidebarResponse {
    sidebar_with(ui, snapshot, filter, |_| {})
}

/// Like [`sidebar`], with `extra` sections (e.g. the whip log) drawn after the repos, inside
/// the sidebar's scroll area.
pub fn sidebar_with(
    ui: &mut Ui,
    snapshot: &ClanSnapshot,
    filter: &mut ClanFilter,
    extra: impl FnOnce(&mut Ui),
) -> SidebarResponse {
    sidebar_cached(ui, snapshot, &mut SidebarCache::default(), filter, extra)
}

/// Like [`sidebar_with`], reusing what `cache` derived from `snapshot` in earlier frames; call
/// [`SidebarCache::snapshot_changed`] when the snapshot changes.
pub fn sidebar_cached(
    ui: &mut Ui,
    snapshot: &ClanSnapshot,
    cache: &mut SidebarCache,
    filter: &mut ClanFilter,
    extra: impl FnOnce(&mut Ui),
) -> SidebarResponse {
    sidebar_selected(ui, snapshot, cache, filter, None, None, extra)
}

/// Like [`sidebar_cached`], with "Needs you" on top when `needs` is given, and the row of the
/// `selected` node tinted.
pub fn sidebar_selected(
    ui: &mut Ui,
    snapshot: &ClanSnapshot,
    cache: &mut SidebarCache,
    filter: &mut ClanFilter,
    selected: Option<&NodeId>,
    needs: Option<&NeedsSummary>,
    extra: impl FnOnce(&mut Ui),
) -> SidebarResponse {
    let before = filter.clone();
    let mut response = SidebarResponse::default();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if let Some(needs) = needs {
                needs_section(ui, needs, crate::control::server::now_ms(), &mut response);
                ui.add_space(space::XL);
            }
            let filters_id = ui.make_persistent_id("sidebar_filters");
            let mut filters_open = ui
                .ctx()
                .data_mut(|d| *d.get_persisted_mut_or(filters_id, false));
            let runs = snapshot.runs.len();
            let count = format!(
                "{} · {runs} run{}",
                cache.derived(snapshot).groups.len(),
                if runs == 1 { "" } else { "s" }
            );
            kit::section_header(ui, "Repos", Some(&count), |ui| {
                let button = kit::icon_button(icons::FUNNEL)
                    .small()
                    .show(ui)
                    .on_hover_text(if filters_open {
                        "Hide filters"
                    } else {
                        "Filters"
                    });
                if filter.is_active() {
                    kit::badge_on(ui, button.rect, Tone::Accent, None);
                }
                if button.clicked() {
                    filters_open = !filters_open;
                    ui.ctx()
                        .data_mut(|d| d.insert_persisted(filters_id, filters_open));
                }
            });
            if filters_open {
                response.close_shown = filters_section(ui, snapshot, cache, filter);
                ui.add_space(space::LG);
            }
            let groups = &cache.derived(snapshot).groups;
            repos_section(ui, snapshot, groups, selected, &mut response);
            ui.add_space(space::XL);
            extra(ui);
        });
    response.filter_changed = *filter != before;
    response
}

/// "Needs you" rows before "N more".
const NEEDS_ROWS: usize = 5;

/// What waits on the user, in the needs rule's order (Envoy first).
fn needs_section(ui: &mut Ui, needs: &NeedsSummary, now: i64, response: &mut SidebarResponse) {
    let t = tokens::of(ui);
    let items = &needs.items;
    kit::section_header(ui, "Needs you", Some(&items.len().to_string()), |ui| {
        if kit::button(kit::Kind::Ghost, "All reports")
            .small()
            .show(ui)
            .on_hover_text("Open the Reports window")
            .clicked()
        {
            response.open_reports = true;
        }
    });
    if items.is_empty() {
        kit::text_line(ui, "Nothing needs you", ty::SMALL, t.p.text_tertiary);
        return;
    }
    let id = ui.make_persistent_id("needs_expanded");
    let expanded = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let shown = if expanded {
        items.len()
    } else {
        items.len().min(NEEDS_ROWS)
    };
    for item in &items[..shown] {
        needs_row(ui, item, now, response);
    }
    if items.len() > NEEDS_ROWS {
        let label = if expanded {
            "Show fewer".to_owned()
        } else {
            format!("{} more", items.len() - NEEDS_ROWS)
        };
        if kit::button(kit::Kind::Ghost, &label)
            .small()
            .show(ui)
            .clicked()
        {
            ui.ctx().data_mut(|d| d.insert_temp(id, !expanded));
        }
    }
}

fn needs_row(ui: &mut Ui, item: &NeedsItem, now: i64, response: &mut SidebarResponse) {
    let (glyph, tone) = needs_look(item);
    let subtitle = match item.age(now) {
        Some(age) => format!("{} · {age}", item.subtitle),
        None => item.subtitle.clone(),
    };
    let clicked = ui
        .push_id(&item.key, |ui| {
            plain_labels(ui);
            kit::row(
                ui,
                kit::Row {
                    title: &item.title,
                    subtitle: Some(&subtitle),
                    selected: false,
                    hovered: false,
                    height: 42.0,
                },
                |ui| {
                    kit::avatar(ui, kit::Face::Icon(glyph), tone, 24.0);
                },
                |_| {},
            )
        })
        .inner
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked();
    if clicked {
        response.needs = Some(item.target.clone());
    }
}

/// A needs item's avatar: its kind's glyph, Danger when urgent.
fn needs_look(item: &NeedsItem) -> (char, Tone) {
    let (glyph, tone) = match item.kind {
        NeedsKind::Todo => (icons::KEY, Tone::Accent),
        NeedsKind::Question | NeedsKind::Ask => (icons::QUESTION, Tone::Warning),
        NeedsKind::Blocked | NeedsKind::Stuck | NeedsKind::FailedSend => {
            (icons::WARNING_CIRCLE, Tone::Danger)
        }
        NeedsKind::Draft => (icons::ENVELOPE_SIMPLE, Tone::Warning),
        NeedsKind::Request => (icons::CHAT, Tone::Info),
        NeedsKind::Gate => (icons::SHIELD, Tone::Warning),
    };
    (glyph, if item.urgent { Tone::Danger } else { tone })
}

fn repos_section(
    ui: &mut Ui,
    snapshot: &ClanSnapshot,
    groups: &[RepoView],
    selected: Option<&NodeId>,
    response: &mut SidebarResponse,
) {
    if groups.is_empty() {
        crate::ui::art::empty_state(
            ui,
            crate::ui::art::Portrait::Sleeping,
            140.0,
            "No dwarves",
            "The hold is quiet. New dwarves show up here.",
        );
        return;
    }
    for group in groups {
        let id = ui.make_persistent_id(("repo_group", &group.repo));
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, true);
        if repo_row(ui, group, state.is_open(), response) {
            state.toggle(ui);
        }
        state.store(ui.ctx());
        if state.is_open() {
            ui.horizontal_top(|ui| {
                ui.add_space(22.0 - ui.spacing().item_spacing.x);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    runs_section(ui, snapshot, &group.runs, selected, response);
                    loose_section(ui, &group.loose, selected, response);
                });
            });
        }
    }
}

/// A repo's row: caret, folder, name and how many dwarves it holds; a "+" on hover. Returns
/// whether the caret was clicked.
fn repo_row(ui: &mut Ui, group: &RepoView, open: bool, response: &mut SidebarResponse) -> bool {
    let t = tokens::of(ui);
    let h = 30.0;
    let ahead = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h));
    let hovered = ui.rect_contains_pointer(ahead);
    let can_add = group.repo != NO_REPO && group.repo != RESTING_AREA;
    let count = group.states.values().sum::<usize>().max(group.loose.len());
    let mut toggle = false;
    let mut add = false;
    let row = ui
        .scope(|ui| {
            plain_labels(ui);
            kit::row(
                ui,
                kit::Row {
                    title: &group.repo,
                    subtitle: None,
                    selected: false,
                    hovered: false,
                    height: h,
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = space::SM;
                    let caret = kit::icon_text(
                        ui,
                        if open {
                            icons::CARET_DOWN
                        } else {
                            icons::CARET_RIGHT
                        },
                        12.0,
                        t.p.text_tertiary,
                    );
                    // Registered over the row, so it takes the click.
                    toggle = ui
                        .interact(
                            caret.rect.expand(4.0),
                            egui::Id::new(("repo_caret", &group.repo)),
                            Sense::click(),
                        )
                        .on_hover_text(if open { "Collapse" } else { "Expand" })
                        .clicked();
                    kit::icon_text(ui, icons::FOLDER, 16.0, t.p.text_secondary);
                },
                |ui| {
                    kit::text_line(ui, &count.to_string(), ty::SMALL, t.p.text_tertiary);
                    if hovered && can_add {
                        add = kit::icon_button(icons::PLUS)
                            .small()
                            .show(ui)
                            .on_hover_text(format!("New dwarf in {}…", group.repo))
                            .clicked();
                    }
                },
            )
        })
        .inner;
    if row
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(repo_hover(group))
        .clicked()
    {
        response.focus_repo = Some(group.repo.clone());
    }
    if add {
        response.new_session_repo = Some(group.repo.clone());
    }
    toggle
}

fn repo_hover(group: &RepoView) -> String {
    let runs = group.runs.len();
    let states: Vec<String> = ALL_STATES
        .iter()
        .filter_map(|s| {
            group
                .states
                .get(s)
                .map(|n| format!("{n} {}", state_label(*s)))
        })
        .collect();
    format!(
        "{}: {runs} run{} · {} loose terminal{}{}\n\nClick to focus its region",
        group.repo,
        if runs == 1 { "" } else { "s" },
        group.loose.len(),
        if group.loose.len() == 1 { "" } else { "s" },
        if states.is_empty() {
            String::new()
        } else {
            format!("\n{}", states.join(" · "))
        },
    )
}

/// Labels inside a clickable row must not take its clicks for text selection.
fn plain_labels(ui: &mut Ui) {
    ui.style_mut().interaction.selectable_labels = false;
}

/// How a node state reads in the sidebar's dots.
fn state_tone(state: NodeState) -> Tone {
    match state {
        NodeState::Working => Tone::Info,
        NodeState::NeedsInput => Tone::Warning,
        NodeState::Stalled | NodeState::Failed => Tone::Danger,
        NodeState::Done => Tone::Success,
        NodeState::Idle => Tone::Neutral,
    }
}

/// A state dot in a fixed 10 pt slot; working dots get the soft halo.
fn state_dot(ui: &mut Ui, state: Option<NodeState>) {
    let t = tokens::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    let color = t.tone(state.map_or(Tone::Neutral, state_tone));
    if state == Some(NodeState::Working) {
        ui.painter()
            .circle_filled(rect.center(), 5.0, color.gamma_multiply(0.22));
    }
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

/// A repo's loose terminals; clicking one selects it and pans onto it.
fn loose_section(
    ui: &mut Ui,
    loose: &[LooseRow],
    selected: Option<&NodeId>,
    response: &mut SidebarResponse,
) {
    let t = tokens::of(ui);
    for row in loose {
        let clicked = ui
            .scope(|ui| {
                plain_labels(ui);
                kit::row(
                    ui,
                    kit::Row {
                        title: &row.label,
                        subtitle: row.risen.as_deref(),
                        selected: selected == Some(&row.id),
                        hovered: false,
                        height: if row.risen.is_some() { 42.0 } else { 30.0 },
                    },
                    |ui| {
                        state_dot(ui, Some(row.state));
                        if row.risen.is_some() {
                            crate::ui::icons::headstone(ui);
                        }
                    },
                    |ui| {
                        kit::text_line(ui, state_label(row.state), ty::SMALL, t.p.text_tertiary);
                    },
                )
            })
            .inner
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Select this terminal")
            .clicked();
        if clicked {
            response.select = Some(row.id.clone());
            response.focus_node = Some(row.id.clone());
        }
    }
}

fn runs_section(
    ui: &mut Ui,
    snapshot: &ClanSnapshot,
    runs: &[RunView],
    selected: Option<&NodeId>,
    response: &mut SidebarResponse,
) {
    let t = tokens::of(ui);
    for RunView {
        row,
        title,
        summary,
    } in runs
    {
        let lead = snapshot
            .run(&row.id)
            .and_then(|r| r.coordinator.clone())
            .or_else(|| snapshot.attendant(&row.id).cloned());
        let state = row.coordinator_state.map_or("not live", state_label);
        let clicked = ui
            .scope(|ui| {
                plain_labels(ui);
                kit::row(
                    ui,
                    kit::Row {
                        title,
                        subtitle: Some(summary),
                        selected: selected.is_some() && selected == lead.as_ref(),
                        hovered: false,
                        height: 42.0,
                    },
                    |ui| state_dot(ui, row.coordinator_state),
                    |ui| {
                        kit::text_line(ui, state, ty::SMALL, t.p.text_tertiary);
                    },
                )
            })
            .inner
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{title}\n\nrun {} · coordinator {state}\nClick to focus this run",
                row.id
            ))
            .clicked();
        if let Some(failures) = snapshot.run_failures.get(&row.id).filter(|f| !f.is_empty()) {
            failures_line(ui, &row.id, failures);
        }
        if clicked {
            response.focus_run = Some(row.id.clone());
            response.select = lead;
        }
    }
}

/// Run-level failure details, kept separate from worker attempt history.
fn failures_line(ui: &mut Ui, run: &str, failures: &[crate::whip::rules::failures::Failure]) {
    let t = tokens::of(ui);
    let id = egui::Id::new(("run-failures", run));
    let mut open = ui
        .ctx()
        .data_mut(|d| d.get_temp::<bool>(id).unwrap_or(false));
    ui.horizontal_wrapped(|ui| {
        ui.add_space(space::MD);
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::pill(
            ui,
            Tone::Danger,
            true,
            &format!("{} unresolved failures", failures.len()),
        );
        if kit::button(
            kit::Kind::Ghost,
            if open {
                "Hide failures"
            } else {
                "Show failures"
            },
        )
        .small()
        .show(ui)
        .clicked()
        {
            open = !open;
            ui.ctx().data_mut(|d| d.insert_temp(id, open));
        }
    });
    if open {
        egui::ScrollArea::vertical()
            .id_salt(id)
            .max_height(280.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = space::XS;
                for failure in failures {
                    kit::hairline(ui);
                    kit::text_line(
                        ui,
                        &failure.label,
                        ty::LABEL.weight(tokens::Weight::Semibold),
                        t.p.text,
                    )
                    .on_hover_text(&failure.task_id);
                    kit::text(ui, &failure.reason, ty::UI, t.p.text_secondary);
                    kit::caption(ui, "Last output");
                    kit::text(
                        ui,
                        failure
                            .last_output
                            .as_deref()
                            .unwrap_or("No output available for this attempt"),
                        ty::MONO_SMALL,
                        t.p.text_secondary,
                    );
                }
            });
    }
}

/// A checkbox whose label also toggles it. Returns whether it was clicked.
fn check(ui: &mut Ui, on: bool, label: &str) -> bool {
    let drawn = ui.scope(|ui| kit::checkbox(ui, on, label)).response;
    // Registered over the box and label, so it takes the click.
    ui.interact(drawn.rect, drawn.id.with("check"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// A filter chip: bordered when picked.
fn chip(ui: &mut Ui, picked: bool, glyph: char, label: &str) -> bool {
    let kind = if picked {
        kit::Kind::Secondary
    } else {
        kit::Kind::Ghost
    };
    kit::button(kind, label)
        .icon(glyph)
        .small()
        .show(ui)
        .clicked()
}

/// The filter block; returns whether "Close shown…" was clicked.
fn filters_section(
    ui: &mut Ui,
    snapshot: &ClanSnapshot,
    cache: &mut SidebarCache,
    filter: &mut ClanFilter,
) -> bool {
    let t = tokens::of(ui);
    ui.spacing_mut().item_spacing.y = space::SM;
    // Right-to-left so the text box gets exactly the width the button leaves: a guessed width
    // that overflows makes the resizable panel grow a little every frame.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui
            .add_enabled(!filter.text.is_empty(), kit::icon_button(icons::X).small())
            .on_hover_text("Clear search")
            .clicked()
        {
            filter.text.clear();
        }
        ui.add(
            egui::TextEdit::singleline(&mut filter.text)
                .hint_text("Search label, branch, objective, repo")
                .desired_width(ui.available_width()),
        );
    });
    if check(ui, filter.show_loose, "Loose terminals") {
        filter.show_loose = !filter.show_loose;
    }
    if check(ui, filter.show_released, "Recently released") {
        filter.show_released = !filter.show_released;
    }

    ui.add_space(space::XS);
    kit::caption(ui, "Repo");
    let derived = cache.derived(snapshot);
    let repos = &derived.repos;
    let mut universe: Vec<String> = repos.keys().cloned().collect();
    universe.extend(
        filter
            .repos
            .iter()
            .filter(|r| !repos.contains_key(*r))
            .cloned(),
    );
    universe.sort();
    for repo in &universe {
        let count = repos.get(repo).copied().unwrap_or(0);
        if check(ui, is_on(&filter.repos, repo), &format!("{repo} ({count})")) {
            toggle_member(&mut filter.repos, &universe, repo);
        }
    }

    ui.add_space(space::XS);
    kit::caption(ui, "State")
        .on_hover_text("Pick states to show only those; none picked shows all");
    let states = &derived.states;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
        for state in ALL_STATES {
            let count = states.get(&state).copied().unwrap_or(0);
            let label = format!("{} {count}", state_label(state));
            if chip(
                ui,
                filter.states.contains(&state),
                crate::ui::icons::state_icon(state),
                &label,
            ) {
                toggle_chip(&mut filter.states, state);
            }
        }
    });

    ui.add_space(space::XS);
    kit::caption(ui, "Kind").on_hover_text("Pick kinds to show only those; none picked shows all");
    let kinds = &derived.kinds;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
        for kind in ALL_KINDS {
            let count = kinds.get(&kind).copied().unwrap_or(0);
            if count == 0 && !filter.kinds.contains(&kind) {
                continue;
            }
            let label = format!("{} {count}", kind_label(kind));
            if chip(
                ui,
                filter.kinds.contains(&kind),
                crate::ui::icons::kind_icon(kind),
                &label,
            ) {
                toggle_chip(&mut filter.kinds, kind);
            }
        }
    });

    ui.add_space(space::XS);
    let hidden = cache.hidden_count(snapshot, filter);
    let total = snapshot.agent_nodes().count();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::text_line(
            ui,
            &format!("{} of {total} shown", total.saturating_sub(hidden)),
            ty::SMALL,
            t.p.text_tertiary,
        );
        if ui
            .add_enabled(
                filter.is_active(),
                kit::button(kit::Kind::Ghost, "Reset").small(),
            )
            .clicked()
        {
            *filter = ClanFilter::default();
        }
        kit::button(kit::Kind::Ghost, "Close shown…")
            .small()
            .show(ui)
            .on_hover_text("Kill the loose terminals and workers the filter shows (asks first)")
            .clicked()
    })
    .inner
}

#[cfg(test)]
mod tests;
