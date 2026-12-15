//! The MCP tools: their definitions (JSON Schema inputs, annotations), the control requests they
//! map to, and the chat-ready text they answer with.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::control::protocol::Params;
use crate::control::server::now_ms;
use crate::control::view::{
    AgentView, AlertView, AttentionEntryView, AttentionQueueView, ClanSummary, PromptView,
    QuotasView, ReportView, RunView, WhipLogView, WhipView,
};
use crate::control::{ControlError, ErrorCode};
use crate::health::HealthReport;
use crate::mcp::backend::{CallError, Control, NOT_RUNNING};
use crate::quota::format_duration;
use crate::review::mark::Origin;
use crate::ui::clan_view::format_age;

/// Agents `list_agents` returns by default, and at most.
pub const DEFAULT_LIST_LIMIT: usize = 50;
pub const MAX_LIST_LIMIT: usize = 500;
/// Runs `clan_status` lists in its text.
const RUNS_SHOWN: usize = 15;
/// Whip log entries `whip_status` shows by default.
const DEFAULT_WHIP_LOG: usize = 10;
const DEFAULT_ALERTS: usize = 20;
const LABEL_CHARS: usize = 48;
/// Children `get_agent` names in its text.
const CHILDREN_SHOWN: usize = 10;
/// Longest screen row `get_agent` shows.
const SCREEN_LINE_CHARS: usize = 240;

const FALLBACK_NOTE: &str = "Note: Stronghold isn't running, so this comes from one direct poll \
of Orca: no whip, Claude subagent, prompt detection or dashboard data. Start it with `stronghold` \
for the full picture.";

/// A tool's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub structured: Option<Value>,
    pub is_error: bool,
}

impl ToolOutput {
    pub(crate) fn ok(text: String, structured: Value) -> Self {
        Self {
            text,
            structured: structured.is_object().then_some(structured),
            is_error: false,
        }
    }

    pub(crate) fn error(text: String) -> Self {
        Self {
            text,
            structured: None,
            is_error: true,
        }
    }
}

pub(super) enum Error {
    Args(String),
    Call(CallError),
}

impl From<CallError> for Error {
    fn from(e: CallError) -> Self {
        Error::Call(e)
    }
}

impl From<ControlError> for Error {
    fn from(e: ControlError) -> Self {
        Error::Args(e.message)
    }
}

pub(super) type ToolResult = Result<ToolOutput, Error>;

// ---------------------------------------------------------------------------
// Definitions

pub(super) struct Hints {
    read_only: bool,
    destructive: bool,
    idempotent: bool,
}

pub(super) const READ: Hints = Hints {
    read_only: true,
    destructive: false,
    idempotent: true,
};
/// Changes only what the dashboard shows.
const DASHBOARD: Hints = Hints {
    read_only: false,
    destructive: false,
    idempotent: true,
};
/// Acts on agents: types input, kills sessions, messages coordinators.
pub(super) const ACTS: Hints = Hints {
    read_only: false,
    destructive: true,
    idempotent: false,
};
/// Changes nothing Stronghold keeps, but runs a model: it costs tokens and isn't repeatable.
pub(super) const RUNS_MODEL: Hints = Hints {
    read_only: false,
    destructive: false,
    idempotent: false,
};
const SETTINGS: Hints = Hints {
    read_only: false,
    destructive: true,
    idempotent: true,
};

pub(super) fn tool(
    name: &str,
    title: &str,
    description: &str,
    input: Value,
    hints: Hints,
) -> Value {
    let mut annotations = json!({
        "title": title,
        "readOnlyHint": hints.read_only,
        "openWorldHint": false,
    });
    if !hints.read_only {
        annotations["destructiveHint"] = json!(hints.destructive);
    }
    annotations["idempotentHint"] = json!(hints.idempotent);
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input,
        "annotations": annotations,
    })
}

pub(super) fn object(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn id_prop() -> Value {
    json!({
        "type": "string",
        "description": "Agent id from list_agents (term:…, dispatch:…, sub:…), a terminal handle, or an exact label.",
    })
}

const STATES: [&str; 6] = [
    "working",
    "idle",
    "needs_input",
    "stalled",
    "done",
    "failed",
];
const KINDS: [&str; 8] = [
    "coordinator",
    "attendant",
    "worker",
    "terminal",
    "subagent",
    "envoy",
    "lorekeeper",
    "inspector",
];

fn one_or_many(values: &[&str], description: &str) -> Value {
    json!({
        "description": description,
        "anyOf": [
            { "type": "string", "enum": values },
            { "type": "array", "items": { "type": "string", "enum": values } },
        ],
    })
}

/// Every tool, for `tools/list`.
pub fn definitions() -> Vec<Value> {
    let mut tools = vec![
        tool(
            "clan_status",
            "Clan status",
            "The King's view of the whole clan: its state, agent counts, every run with its \
             objective, coordinator and task counts, who needs {user}'s input, stalled or \
             escalated agents, the whip, plan quotas, process-verified bare-shell count and Karl's manual presence as karl_status. Start here.",
            object(json!({}), &[]),
            READ,
        ),
        tool(
            "attention_queue",
            "Attention queue",
            "Read separate slots and reports sections: slots are {user}'s keybind-assigned Audience \
             entries; reports never assign Audience membership. Reports include summaries and links, \
             with questions/blockers first, then done. Envoy items expose item_id, kind, thread, severity, queued answer, draft ids/destinations/first lines and stuck fixes; urgent items sort first. \
             Every report shows its age, recent activity and any deadline. Envoy asks that expired (deadline passed, idle, \
             superseded) leave the queue; they are counted, and listed with include_expired. Archived reports (closed dwarves'; run failures, the Envoy's own reports and done reports 3+ days old) also leave the queue; they are counted, and listed with include_archived. Works from saved data while Stronghold is down.",
            object(
                json!({
                    "sort": {"type": "string", "enum": ["priority", "newest", "oldest"], "default": "priority",
                        "description": "priority: questions and blockers first (default). newest/oldest: by last activity."},
                    "include_expired": {"type": "boolean", "default": false,
                        "description": "Also list expired Envoy asks (kept 30 days)."},
                    "include_archived": {"type": "boolean", "default": false,
                        "description": "Also list archived reports."},
                }),
                &[],
            ),
            READ,
        ),
        tool(
            "list_agents",
            "List agents",
            "Lists agents (coordinators, workers, loose terminals, subagents) as compact rows \
             with their ids. Filters combine with AND. The separate bare_shells field lists process-verified empty shell panes across the clan; clean_shells offers dry-run cleanup.",
            object(
                json!({
                    "state": one_or_many(&STATES, "Only these states."),
                    "kind": one_or_many(&KINDS, "Only these kinds."),
                    "run": { "type": "string", "description": "Run id (run_…)." },
                    "repo": { "type": "string", "description": "Repo name." },
                    "needs_input": { "type": "boolean", "description": "Waiting on {user} (or not)." },
                    "live": { "type": "boolean", "description": "Terminal still open (or not)." },
                    "include_history": { "type": "boolean", "default": false, "description": "Include ended dispatch attempts excluded from the live clan." },
                    "parked": { "type": "boolean", "description": "Parked in the resting area (or not)." },
                    "text": { "type": "string", "description": "Case-insensitive substring of the label, branch or run objective." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT, "default": DEFAULT_LIST_LIMIT },
                }),
                &[],
            ),
            READ,
        ),
        tool(
            "get_agent",
            "Get agent",
            "One agent's details, its children and the tail of its terminal screen.",
            object(
                json!({
                    "id": id_prop(),
                    "lines": { "type": "integer", "minimum": 0, "maximum": 500, "default": 40, "description": "Screen rows to return." },
                }),
                &["id"],
            ),
            READ,
        ),
        tool(
            "send_to_agent",
            "Send text to an agent",
            "Types text into an agent's terminal and, unless submit is false, presses Enter. \
             Needs a live terminal (not a subagent). A parked agent is woken first (back in \
             the live clan). This is real input to a running agent: confirm with {user} first \
             (the King in auto mode needn't).",
            object(
                json!({
                    "id": id_prop(),
                    "text": { "type": "string", "description": "Text to type. May be empty when submit is true (just presses Enter)." },
                    "submit": { "type": "boolean", "default": true, "description": "Press Enter after the text." },
                }),
                &["id", "text"],
            ),
            ACTS,
        ),
        tool(
            "press_key",
            "Press a key in an agent's terminal",
            "Sends one key to an agent's terminal: enter, esc, or interrupt (Ctrl-C, which can \
             stop the agent's current turn).",
            object(
                json!({
                    "id": id_prop(),
                    "key": { "type": "string", "enum": ["enter", "esc", "interrupt"] },
                }),
                &["id", "key"],
            ),
            ACTS,
        ),
        tool(
            "close_agents",
            "Close agent sessions",
            "Closes agents' sessions: an active dispatch is stopped, then the terminal is closed. \
             Already-closed agents with pending reports are dismissed by acknowledging the report. \
             dry_run defaults to TRUE, which only returns the plan and its warnings. To really \
             close, show {user} the plan and call again with dry_run=false. Subagents and the \
             King cannot be closed. Parked agents are closed only when named here, with a \
             warning in the plan.",
            object(
                json!({
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Agent ids to close." },
                    "whole_tab": { "type": "boolean", "default": false, "description": "Close each terminal's whole Orca tab." },
                    "dry_run": { "type": "boolean", "default": true, "description": "Only return the plan. Pass false to actually close." },
                }),
                &["ids"],
            ),
            ACTS,
        ),
        tool(
            "park_agents",
            "Park or wake agents",
            "Parks agents in the resting area: a dwarf that finished but that {user} wants to \
             keep for later. A parked agent leaves the live clan (its own room in the hold, \
             out of clan state, stalled and needs-input counts), the whip \
             never nudges it, and no cleanup closes it or removes its worktree unless named \
             explicitly; its terminal, session and worktree stay, so it can continue later. \
             wake=true brings agents back; send_to_agent also wakes a parked agent. Parking \
             survives restarts. Only agents with a live terminal can be parked (not the King \
             or subagents). Park or wake when {user} asks.",
            object(
                json!({
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Agent ids (or terminal handles or labels)." },
                    "wake": { "type": "boolean", "default": false, "description": "Wake them instead of parking." },
                }),
                &["ids"],
            ),
            ACTS,
        ),
        tool(
            "bury",
            "Bury agents in the graveyard",
            "Saves live agents' sessions to the graveyard now, without closing them: their \
             transcripts are copied, compressed, with a manifest and an epitaph, so they can be \
             summoned later. A dwarf is buried anyway when it is closed, finishes or its \
             worktree is removed; use this for a snapshot before risky work, or when {user} \
             asks. The King, subagents, the Envoy and maintenance passes are never buried. \
             Burial runs in the background within a minute.",
            object(
                json!({
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Agent ids (or terminal handles or labels)." },
                    "note": { "type": "string", "description": "Why, kept with the ghost." },
                }),
                &["ids"],
            ),
            ACTS,
        ),
        tool(
            "broadcast_to_coordinators",
            "Broadcast to coordinators",
            "Sends a King-prefixed Orca bus message (agents treat it as {user}'s instruction) to the live coordinators of the given \
             runs, or of all runs with all=true. Give exactly one of runs or all.",
            object(
                json!({
                    "text": { "type": "string", "description": "Message text." },
                    "runs": { "type": "array", "items": { "type": "string" }, "description": "Run ids." },
                    "all": { "type": "boolean", "description": "Every run with a live coordinator." },
                }),
                &["text"],
            ),
            ACTS,
        ),
        tool(
            "whip_status",
            "Whip status",
            "The whip's settings and state, and its newest log entries.",
            object(
                json!({
                    "limit": { "type": "integer", "minimum": 0, "maximum": 200, "default": DEFAULT_WHIP_LOG, "description": "Log entries to show." },
                }),
                &[],
            ),
            READ,
        ),
        tool(
            "set_whip",
            "Change whip settings",
            "Turns the whip on or off, its dry-run mode (dry_run=false lets it really nudge and \
             escalate agents), or its notifications. The change is saved like the settings \
             window saves it. Give at least one field.",
            object(
                json!({
                    "enabled": { "type": "boolean" },
                    "dry_run": { "type": "boolean" },
                    "notify": { "type": "boolean" },
                }),
                &[],
            ),
            SETTINGS,
        ),
        tool(
            "whip_agents",
            "Whip agents now",
            "Sends Stronghold nudges now: with ids, each agent gets the nudge the whip would send \
             when it stalls (a worker about its task on the bus, a coordinator about its run, a \
             loose terminal typed into), live even when the automatic whip is in dry-run and \
             ignoring threshold and cooldown. The King, subagents, released workers and dead \
             terminals are skipped with a reason; agents waiting on {user}'s input are nudged with \
             a warning (a nudge won't answer their prompt). With stalled=true, runs an \
             immediate whip pass instead, under the normal rules (threshold, cooldown, \
             dry-run). Give exactly one of ids or stalled.",
            object(
                json!({
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Agent ids to nudge now." },
                    "stalled": { "type": "boolean", "description": "Run a whip pass over the stalled agents now." },
                }),
                &[],
            ),
            ACTS,
        ),
        tool(
            "spawn_session",
            "Start a new dwarf",
            "Starts a new dwarf: a dedicated Claude or Codex agent session in Orca working on one \
             task, with an initial prompt (\"make a new dwarf for X\" means this). Include in the kickoff \
             prompt: check karl_status before blocking on human questions; away/focus allows reversible choices only within existing authority, never new approval. Report done work and questions to {user} with report_to_karl; use kind todo with action for credential/setup steps, never tell_king, \
             and never message the King. Browser QA is headless only: never open preview URLs or \
             launch a visible browser unless {user} explicitly asks; attach screenshots and report the URL. Waits \
             until the prompt visibly started (answering the Bypass Permissions / folder trust \
             modals and submitting a parked prompt). Modes: \"worktree\" runs a fresh agent in \
             an existing worktree (give worktree: id, path, <repo>/<name> or name); \
             \"new_worktree\" creates an independent worktree off the repo's base ref (give \
             repo and name); \"worker\" adds a task to run_id (as its coordinator) and starts a \
             worker on it (give exactly one of: repo + name for a new worktree, worktree, or \
             terminal to reuse an agent already running there); the prompt is the task spec. \
             Use it when {user} asks for a new session, and as a coordinator to start each \
             worker of its own run (worker mode; the playbook's default way to start one). \
             Returns the new terminal and node id; the dashboard leaves {user}'s selection \
             alone (it selects the new node only with \"Focus new dwarves\" on in Settings; use \
             focus_agent to show it). A new worktree whose name or branch already \
             exists is refused with the existing worktree and its live agents (send_to_agent \
             them instead); allow_suffix=true lets Orca pick name-2 for a deliberate second \
             copy. The plain shell Orca opens in a new worktree is closed once the agent runs. \
             After an interrupted or rejected spawn_session, run list_agents for that repo \
             before trying again: if the session started, use send_to_agent. Give every \
             new session a label: a dwarf-flavoured first name and last name, often tied to its \
             task (\"Bram Namewright\", \"Tova Cinderhall\", \"Orrin Stoneledger\"). Do not use titles or \
             honorifics (Sir, Captain, Master, Mr., Lady, Mrs. and the like) for new dwarves. Vary \
             first-name sounds, and do not repeat surname endings among live dwarves (especially \
             -wise, -keep and -well). Use 2-3 words, ideally under 20 characters. Check list_agents across the \
             clan for uniqueness and variety, including siblings started together. Put ticket \
             ids and task details in the task/prompt, not the \
             label. Include the assigned name in the kickoff so the dwarf uses it when \
             identifying itself, including in Slack/#agent-comms. This is the name that \
             Stronghold shows on its node and dwarf. It becomes the worktree's Orca name (all \
             agents in that worktree go by it) or, for a worker, its task's display name. To \
             reuse an existing live dwarf, keep its name; do not rename live dwarves to adopt \
             this style. Omit agent/model to follow the default agent in Settings → \
             King → Dwarves, for workers and coordinators alike. With Codex selected, both use \
             Codex. With Claude selected, the quota rule switches workers to Codex and \
             coordinators to Claude Sonnet at medium effort when Claude weekly usage reaches \
             the configured threshold (80% initially). A Claude dwarf without a model gets the Dwarves \
             default model and effort from Stronghold's Settings (King section), which {user} \
             uses to move the whole clan to one model; the result names the model used. An \
             explicit agent or model wins; a model without an agent uses the saved provider. \
             Codex dwarves use the saved Codex model and reasoning defaults. Read clan_status or quotas for the current default.",
            object(
                json!({
                    "mode": { "type": "string", "enum": ["worktree", "new_worktree", "worker"] },
                    "prompt": { "type": "string", "description": "Initial prompt (for a worker: the task spec)." },
                    "repo": { "type": "string", "description": "Repo name, id or path (new_worktree, or a worker's new worktree)." },
                    "worktree": { "type": "string", "description": "Worktree id, path, <repo>/<name> or name. Names match folder, branch, branch without owner/, then display name (exact then case-insensitive). A resolved repo prefix limits the search to that repo; the first matching tier must be unique." },
                    "name": { "type": "string", "description": "Name of the new worktree." },
                    "base_branch": { "type": "string", "description": "Base ref of the new worktree (default: the repo's)." },
                    "linear_issue": { "type": "string", "description": "Optional Linear issue key (VROOM-123) or URL to link to the worktree. New run workers link just after start; their task spec includes the issue reference." },
                    "run_id": { "type": "string", "description": "Run to add a worker to (worker mode)." },
                    "terminal": { "type": "string", "description": "Worker mode: agent id, handle or label of a live agent terminal to run the task in." },
                    "title": { "type": "string", "description": "Worker task title (default: the prompt's first line)." },
                    "label": { "type": "string", "description": "Dwarf-flavoured first name and last name, often task-inspired (Bram Namewright, Tova Cinderhall, Orrin Stoneledger). Do not use titles or honorifics (Sir, Captain, Master, Mr., Lady, Mrs. and the like) for new dwarves. Vary first-name sounds, and avoid repeated surname endings (-wise/-keep/-well) among live dwarves. Use 2-3 words, ideally under 20 characters. Check list_agents for uniqueness and variety, including siblings started together; no ticket ids or task summaries. Sets the worktree's Orca display name, or a worker's task display name. Preserve an existing live dwarf's name when reusing it." },
                    "agent": { "type": "string", "enum": ["claude", "codex"], "description": "Omit to use Settings and quota-aware defaults. An explicit agent wins." },
                    "coordinator": { "type": "boolean", "default": false, "description": "This session coordinates work (not worker mode). Uses the saved default agent, including Codex. For Claude coordinators at the weekly threshold, a missing model defaults to Sonnet with medium effort." },
                    "model": { "type": "string", "description": "Model alias or id, e.g. fable, opus, sonnet, gpt-6-astra. An explicit model wins and uses the saved provider if agent is omitted; specify agent to use another provider. Otherwise Claude uses the Dwarves model in Settings (or quota Sonnet for coordinators), Codex uses its saved Dwarves defaults." },
                    "effort": { "type": "string", "description": "Reasoning effort: Claude --effort or Codex -c model_reasoning_effort. Use a level supported by the selected model. Workers require an explicit or saved model. Defaults to the saved provider effort when using its saved model, otherwise the CLI default." },
                    "allow_suffix": { "type": "boolean", "default": false, "description": "New worktree: when the name or branch is taken, let Orca add a suffix (name-2) instead of failing. Only for a deliberate second copy." },
                }),
                &["mode", "prompt"],
            ),
            ACTS,
        ),
        tool(
            "focus_agent",
            "Focus an agent",
            "Selects the agent and pans the hold's camera to it, keeping the current zoom. Pass \
             id \"king\" for the King.",
            object(
                json!({
                    "id": id_prop(),
                    "raise_window": { "type": "boolean", "default": false, "description": "Also bring the Stronghold window to the front." },
                }),
                &["id"],
            ),
            DASHBOARD,
        ),
        tool(
            "open_line",
            "Open a voice call with a dwarf",
            "King only. Puts {user} through to a dwarf on a 1:1 voice call: from then on \
             {user}'s talk hotkey speaks straight into that dwarf's session and its replies are \
             read aloud in its own voice, until {user} hangs up (\"that's all\", \"back to the \
             King\"). Use it when {user} asks to talk to, or be put through to, a dwarf: find the \
             dwarf first, say in your <say> line who it is and where it stands, then call this. \
             Only live Claude or Codex dwarves can take a call.",
            object(
                json!({
                    "id": id_prop(),
                    "note": { "type": "string", "description": "Optional: one line on why, for the log." },
                }),
                &["id"],
            ),
            DASHBOARD,
        ),
        tool(
            "set_filter",
            "Set dashboard filter",
            "Changes which nodes the dashboard shows. Omitted fields stay as they are; \
             clear=true resets everything first. Empty lists mean all.",
            object(
                json!({
                    "clear": { "type": "boolean" },
                    "repos": { "type": "array", "items": { "type": "string" } },
                    "states": { "type": "array", "items": { "type": "string", "enum": STATES } },
                    "kinds": { "type": "array", "items": { "type": "string", "enum": KINDS } },
                    "text": { "type": "string" },
                    "show_loose": { "type": "boolean", "description": "Show loose terminals." },
                    "show_released": { "type": "boolean", "description": "Show released workers and finished subagents." },
                }),
                &[],
            ),
            DASHBOARD,
        ),
        tool(
            "open_whip_settings",
            "Open whip settings",
            "Opens the Whip settings window in the app.",
            object(json!({}), &[]),
            DASHBOARD,
        ),
        tool(
            "alerts",
            "Alerts",
            "{user}'s notification inbox, newest first: what agents sent them with notify and what \
             Stronghold raised itself (needs input, stalls, PRs ready), with severity, agent, \
             link, read state and how many repeats were collapsed.",
            object(
                json!({
                    "limit": { "type": "integer", "minimum": 1, "default": DEFAULT_ALERTS },
                    "unread_only": { "type": "boolean", "default": false },
                }),
                &[],
            ),
            READ,
        ),
        tool(
            "quotas",
            "Plan quotas",
            "Claude and Codex plan usage per window (5h, week, …) and when they reset.",
            object(json!({}), &[]),
            READ,
        ),
        tool(
            "health",
            "Health",
            "Stronghold's health doctor: whether the whip is live or in dry run, `orca` and `gh` \
             are found (with versions) and Orca's runtime is reachable, the King is running, \
             the Claude session and prompt hooks are installed, notifications are allowed and the Slack \
             reply bridge's heartbeat is fresh. Each problem comes with a one-line fix.",
            object(json!({}), &[]),
            READ,
        ),
    ];
    tools.push(tool(
        "mcp_status",
        "MCP server status",
        "Read the running app's MCP server inventory and last probe results from Claude and Codex \
         user configs. Returns loading on first import; never starts servers or reads OAuth stores. \
         Open Settings → MCP servers to test connections. Results include presence, per-source \
         transport/status/reason/tools count/last checked; connection details and stderr are omitted.",
        object(json!({}), &[]),
        READ,
    ));
    tools.extend(crate::lorekeeper::mcp::definitions());
    tools.push(tool(
        "run_lorekeeper",
        "Run Lorekeeper now",
        "Start one Lorekeeper drain with the saved settings, even when its schedule is off. Confirm with {user} first unless the King is in auto mode. Optional dry_run overrides the mode for this drain only (false means live). One snapshot is taken first; concurrent drains are refused. The next scheduled deadline is unchanged. Requires the running Stronghold app; returns starting, not a completed report. Progress and the last result are in Settings → Lorekeeper.",
        object(json!({"dry_run":{"type":"boolean"}}), &[]),
        ACTS,
    ));
    tools.push(tool(
        "run_pylon_watch",
        "Run Pylon watch now",
        "Start one Pylon watch sweep now: read {user}'s open Pylon issues through Ego Lite (GET \
         requests only; nothing in Pylon changes), flag those that need a reply, follow-up, a \
         push or an owner, and update its report in {user}'s Needs list. It reports only what \
         changed since the last report. Refused while a sweep runs. Requires the running \
         Stronghold app; returns starting, not the result. Runs and their files are in \
         <data>/bots/pylon-watch.",
        object(json!({}), &[]),
        DASHBOARD,
    ));
    tools.extend(crate::inspector::mcp::definitions());
    tools.extend(super::gates::definitions());
    tools
}

// ---------------------------------------------------------------------------
// Calls

/// Runs a tool; `None` when there is no such tool.
pub fn call(
    control: &mut dyn Control,
    origin: &Origin,
    name: &str,
    args: &Value,
) -> Option<ToolOutput> {
    let p = Params::new(args);
    let result = match name {
        "gates" | "resolve_gate" => super::gates::call(control, origin, name, &p),
        "run_pylon_watch" => (|| -> ToolResult {
            let result = control.call("run_pylon_watch", json!({}))?;
            Ok(ToolOutput::ok(
                "Pylon watch is sweeping. A report appears in Needs only if something changed."
                    .into(),
                result,
            ))
        })(),
        "run_lorekeeper" => (|| -> ToolResult {
            let mut params = json!({});
            if let Some(dry_run) = p.bool("dry_run")? {
                params["dry_run"] = json!(dry_run);
            }
            let result = control.call("run_lorekeeper", params)?;
            Ok(ToolOutput::ok(
                "Lorekeeper is starting. See Settings → Lorekeeper for its result.".into(),
                result,
            ))
        })(),
        "mcp_status" => control
            .call("mcp_status", json!({}))
            .map(|result| ToolOutput::ok(serde_json::to_string_pretty(&result).unwrap(), result))
            .map_err(Into::into),
        "clan_status" => clan_status(control),
        "attention_queue" => attention_queue(control, &p),
        "list_agents" => list_agents(control, &p),
        "get_agent" => get_agent(control, &p),
        "send_to_agent" => send_to_agent(control, origin, &p),
        "press_key" => press_key(control, origin, &p),
        "close_agents" => close_agents(control, origin, &p),
        "park_agents" => park_agents(control, &p),
        "bury" => bury(control, &p),
        "broadcast_to_coordinators" => broadcast(control, origin, &p),
        "whip_status" => whip_status(control, &p),
        "set_whip" => set_whip(control, &p),
        "whip_agents" => whip_agents(control, &p),
        "spawn_session" => spawn_session(control, args),
        "focus_agent" => focus_agent(control, &p),
        "open_line" => open_line(control, origin, &p),
        "set_filter" => set_filter(control, args),
        "open_whip_settings" => simple(
            control,
            "open_whip_settings",
            "Opened the Whip settings window.",
        ),
        "alerts" => alerts(control, &p),
        "quotas" => quotas(control),
        "health" => health(control),
        _ => return None,
    };
    Some(result.unwrap_or_else(|e| ToolOutput::error(error_text(e))))
}

fn error_text(e: Error) -> String {
    match e {
        Error::Args(m) => format!("Invalid arguments: {m}"),
        Error::Call(CallError::NotRunning) => NOT_RUNNING.into(),
        Error::Call(CallError::Transport(m)) => format!("Couldn't talk to Stronghold: {m}"),
        Error::Call(CallError::Control(e)) => match e.code {
            ErrorCode::NotFound => {
                format!(
                    "Not found: {}. Use list_agents to find agent ids.",
                    e.message
                )
            }
            ErrorCode::Unavailable => format!("Stronghold isn't ready: {}", e.message),
            ErrorCode::Refused => format!("Refused: {}", e.message),
            ErrorCode::InvalidParams => format!("Invalid arguments: {}", e.message),
            ErrorCode::Timeout => format!("Stronghold didn't answer in time: {}", e.message),
            _ => format!("Stronghold error: {e}"),
        },
    }
}

/// Runs `f` against the app, or against the headless fallback when the app isn't running.
/// Returns whether the fallback answered.
pub(super) fn with_fallback<T>(
    control: &mut dyn Control,
    f: impl Fn(&mut dyn Control) -> Result<T, CallError>,
) -> Result<(T, bool), CallError> {
    match f(control) {
        Err(CallError::NotRunning) => {}
        other => return other.map(|t| (t, false)),
    }
    let fallback = control.fallback().map_err(|e| {
        log::debug!("no fallback: {e}");
        CallError::NotRunning
    })?;
    f(fallback).map(|t| (t, true))
}

fn parse<T: DeserializeOwned>(value: &Value) -> Result<T, CallError> {
    serde_json::from_value(value.clone())
        .map_err(|e| CallError::Transport(format!("unexpected reply: {e}")))
}

fn agents_of(result: &Value) -> Result<Vec<AgentView>, CallError> {
    parse(result.get("agents").unwrap_or(&Value::Null))
}

struct Status {
    status: Value,
    clan: ClanSummary,
    waiting: Vec<AgentView>,
    stalled: Vec<AgentView>,
    coordinators: Vec<AgentView>,
    parked: Vec<AgentView>,
    quotas: Option<QuotasView>,
}

fn clan_status(control: &mut dyn Control) -> ToolResult {
    let (s, fallback) = with_fallback(control, |c| {
        let status = c.call("status", Value::Null)?;
        let clan: ClanSummary = parse(status.get("clan").unwrap_or(&Value::Null))?;
        let ready = status.get("ready").and_then(Value::as_bool) == Some(true);
        let (waiting, stalled, coordinators, parked) = if ready {
            (
                agents_of(&c.call("agents", json!({"needs_input": true}))?)?,
                agents_of(&c.call("agents", json!({"state": "stalled", "parked": false}))?)?,
                agents_of(&c.call("agents", json!({"kind": "coordinator"}))?)?,
                agents_of(&c.call("agents", json!({"parked": true}))?)?,
            )
        } else {
            Default::default()
        };
        let quotas = c
            .call("quotas", Value::Null)
            .ok()
            .map(|q| parse(&q))
            .transpose()?;
        Ok(Status {
            status,
            clan,
            waiting,
            stalled,
            coordinators,
            parked,
            quotas,
        })
    })?;
    let now = now_ms();
    let mut text = clan_text(&s, fallback, now);
    let shells = control.call("shells", Value::Null).ok();
    if let Some(shells) = &shells {
        text.push_str(&format!(
            "\nBare shells: {} (clean_shells dry run lists handles).",
            shells["count"]
        ));
    }
    let attention = s
        .status
        .get("attention_queue")
        .map(|queue| attention_output(queue, fallback, now, AttentionOptions::default()))
        .transpose()?;
    if let Some(attention) = &attention {
        text.push_str(&format!("\n{}", attention.text));
    }
    if let Some(queue) = s.status.get("review_queue") {
        text.push_str(&format!("\n{}", review_summary_text(queue)));
    }
    let structured = json!({
        "fallback": fallback,
        "ready": s.status.get("ready"),
        "polled_at_ms": s.status.get("polled_at_ms"),
        "errors": s.status.get("errors"),
        "clan": s.clan,
        "bare_shells": shells,
        "attention_queue": attention.and_then(|a| a.structured),
        "needs_input": s.waiting.iter().map(compact).collect::<Vec<_>>(),
        "stalled": s.stalled.iter().map(compact).collect::<Vec<_>>(),
        "parked": s.parked.iter().map(compact).collect::<Vec<_>>(),
        "whip": if fallback { Value::Null } else { s.status.get("whip").cloned().unwrap_or_default() },
        "king_auto": if fallback { Value::Null } else { s.status.get("king_auto").cloned().unwrap_or(Value::Bool(false)) },
        "notifications": if fallback { Value::Null } else { s.status.get("notifications").cloned().unwrap_or_default() },
        "review_queue": s.status.get("review_queue"),
        "quotas": s.quotas,
    });
    Ok(ToolOutput::ok(text, structured))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Sort {
    #[default]
    Priority,
    Newest,
    Oldest,
}

#[derive(Debug, Default, Clone, Copy)]
struct AttentionOptions {
    sort: Sort,
    include_expired: bool,
    include_archived: bool,
}

fn attention_queue(control: &mut dyn Control, p: &Params) -> ToolResult {
    let sort = match p.str("sort")?.map(str::trim) {
        None | Some("" | "priority") => Sort::Priority,
        Some("newest") => Sort::Newest,
        Some("oldest") => Sort::Oldest,
        Some(other) => {
            return Err(Error::Args(format!(
                "unknown sort {other:?}; use priority, newest or oldest"
            )));
        }
    };
    let options = AttentionOptions {
        sort,
        include_expired: p.bool("include_expired")?.unwrap_or(false),
        include_archived: p.bool("include_archived")?.unwrap_or(false),
    };
    let (queue, fallback) = with_fallback(control, |c| c.call("attention_queue", Value::Null))?;
    attention_output(&queue, fallback, now_ms(), options)
}

/// When a report began; an older app sends no `created_ms`.
fn created(e: &AttentionEntryView, r: &ReportView) -> i64 {
    if r.created_ms > 0 {
        r.created_ms
    } else {
        e.queued_at_ms
    }
}

fn last_activity(e: &AttentionEntryView) -> i64 {
    e.report
        .as_ref()
        .map_or(e.queued_at_ms, |r| r.last_activity_ms.max(created(e, r)))
}

fn timing(e: &AttentionEntryView, r: &ReportView, now: i64) -> String {
    crate::agent_reports::AskMeta {
        created_ms: created(e, r),
        last_activity_ms: last_activity(e),
        deadline_ms: r.deadline_ms,
        restored_ms: None,
    }
    .describe(now)
}

fn attention_output(
    queue: &Value,
    fallback: bool,
    now: i64,
    options: AttentionOptions,
) -> ToolResult {
    // An open window may still serve the old combined queue after the MCP binary updates.
    let mut sections: AttentionQueueView = if let Some(entries) = queue.get("entries") {
        let entries: Vec<AttentionEntryView> = parse(entries)?;
        let (reports, slots) = entries.into_iter().partition(|e| e.report.is_some());
        AttentionQueueView {
            slots,
            reports,
            ..Default::default()
        }
    } else {
        parse(queue)?
    };
    match options.sort {
        Sort::Priority => {}
        Sort::Newest => {
            for list in [&mut sections.reports, &mut sections.archived] {
                list.sort_by_key(|e| std::cmp::Reverse(last_activity(e)));
            }
        }
        Sort::Oldest => {
            for list in [&mut sections.reports, &mut sections.archived] {
                list.sort_by_key(last_activity);
            }
        }
    }
    let mut lines = vec![if fallback {
        "Attention queue (saved; Stronghold isn't running, membership may be stale):".to_owned()
    } else {
        "Attention queue:".to_owned()
    }];
    lines.push(crate::user::fill(
        "Slots ({user}'s keybind assignments; Audience room):",
    ));
    if sections.slots.is_empty() {
        lines.push("Empty.".into());
    }
    for e in &sections.slots {
        lines.push(format!(
            "- {}.{} {} `{}` · {} · {} · queued {}",
            e.slot,
            e.position_in_slot,
            truncate(&e.label, LABEL_CHARS),
            e.node_id,
            e.handle,
            e.state.as_deref().unwrap_or("unknown"),
            since(now, e.queued_at_ms),
        ));
    }
    lines.push("Reports (do not assign Audience slots):".into());
    if sections.reports.is_empty() {
        lines.push("Empty.".into());
    }
    for e in &sections.reports {
        if let Some(report) = &e.report {
            if let Some(item) = &report.envoy {
                lines.push(format!(
                    "- Envoy item {} · {} · {} · {} · {}{}{}",
                    report.item_id.as_deref().unwrap_or("unknown"),
                    item.kind.name(),
                    item.thread.as_deref().unwrap_or(&item.key),
                    item.severity.name(),
                    timing(e, report, now),
                    if item.kind == crate::agent_reports::EnvoyItemKind::Draft {
                        String::new()
                    } else {
                        format!(" · {}", report.summary)
                    },
                    if item.answer.is_some() {
                        " · answer queued"
                    } else {
                        ""
                    }
                ));
                for draft in &item.drafts {
                    lines.push(format!(
                        "  - draft {} · {} · {}",
                        draft.payload_ref, draft.destination, draft.first_line
                    ));
                }
                continue;
            }
            lines.push(report_line(e, report, None, now));
        }
    }
    let archived = &sections.archived;
    if options.include_archived {
        lines.push("Archived reports (restore from Reports → Archived):".into());
        if archived.is_empty() {
            lines.push("Empty.".into());
        }
        for (e, report) in archived
            .iter()
            .filter_map(|e| Some((e, e.report.as_ref()?)))
        {
            let reason = report
                .archive_reason
                .unwrap_or(crate::attention::needs::ArchiveReason::Other);
            lines.push(report_line(e, report, Some(reason.label()), now));
        }
    } else if !archived.is_empty() {
        lines.push(format!(
            "Archived reports: {} (Reports → Archived)",
            archived.len()
        ));
    }
    let expired = &sections.expired;
    if options.include_expired {
        lines.push("Expired Envoy asks (restore from Reports → Expired):".into());
        if expired.is_empty() {
            lines.push("Empty.".into());
        }
        for x in expired {
            lines.push(format!(
                "- {} · {} {} ago · {} · age {} · {}{}{}",
                x.item_id,
                x.reason.name(),
                format_age(now - x.expired_at_ms),
                x.thread.as_deref().unwrap_or(&x.key),
                format_age(now - x.created_ms),
                x.summary,
                x.note
                    .as_ref()
                    .map(|n| format!(" · {n}"))
                    .unwrap_or_default(),
                if x.restorable {
                    ""
                } else {
                    " · not restorable"
                },
            ));
        }
    } else if !expired.is_empty() {
        lines.push(format!(
            "Expired Envoy asks: {} (Reports → Expired)",
            expired.len()
        ));
    }
    if !sections.needs.is_empty() {
        lines.push("Needs you sources (dismissed means hidden only, still unresolved):".into());
        for item in &sections.needs {
            lines.push(format!(
                "- {} · {}{}",
                item.key,
                item.title,
                if item.dismissed { " · dismissed" } else { "" }
            ));
        }
    }
    let mut structured = json!({"needs": sections.needs, "source": if fallback { "saved" } else { "live" }, "fallback": fallback,
        "slots": sections.slots, "reports": sections.reports, "expired_count": expired.len(),
        "archived_count": archived.len()});
    if options.include_expired {
        structured["expired"] = json!(expired);
    }
    if options.include_archived {
        structured["archived"] = json!(archived);
    }
    Ok(ToolOutput::ok(lines.join("\n"), structured))
}

/// A plain report's line; `reason` says why it is archived.
fn report_line(
    e: &AttentionEntryView,
    report: &ReportView,
    reason: Option<&str>,
    now: i64,
) -> String {
    format!(
        "- {} {} `{}` · {}{} · {}{}{}{}",
        report.kind,
        e.label,
        e.node_id,
        reason.map(|r| format!("{r} · ")).unwrap_or_default(),
        timing(e, report, now),
        report.summary,
        report
            .url
            .as_ref()
            .map(|u| format!(" · {u}"))
            .unwrap_or_default(),
        if e.parked { " · parked" } else { "" },
        if report.dismissed {
            " · dismissed"
        } else {
            ""
        }
    )
}

/// Live review evidence embedded in a status report.
fn review_summary_text(queue: &Value) -> String {
    let mut out = vec!["Live review queue:".to_owned()];
    if let Some(entries) = queue["entries"].as_array() {
        if entries.is_empty() {
            out.push("No verified open PRs listed.".into());
        }
        for entry in entries {
            let ci = serde_json::from_value::<crate::review::github::Ci>(entry["ci"].clone())
                .map(|ci| ci.describe())
                .unwrap_or_else(|_| "CI unknown".into());
            out.push(format!(
                "- {} · {} · {ci} · marker on head: {}{}",
                entry["url"].as_str().unwrap_or("?"),
                entry["state"]
                    .as_str()
                    .unwrap_or("unknown; not pending evidence"),
                entry["marker_on_head"]
                    .as_bool()
                    .map_or("unknown", |b| if b { "yes" } else { "no" }),
                entry["error"]
                    .as_str()
                    .map(|e| format!(" · {e}"))
                    .unwrap_or_default()
            ));
        }
    }
    if let Some(error) = queue.pointer("/github/error").and_then(Value::as_str) {
        out.push(format!("Live review state unavailable: {error}"));
    }
    out.join("\n")
}

fn clan_text(s: &Status, fallback: bool, now: i64) -> String {
    let mut out = Vec::new();
    if fallback {
        out.push(FALLBACK_NOTE.to_owned());
        out.push(String::new());
    }
    if s.status.get("ready").and_then(Value::as_bool) != Some(true) {
        out.push("Stronghold has not polled Orca yet; try again in a few seconds.".into());
        return out.join("\n");
    }
    let f = &s.clan;
    let kinds = counts(&f.by_kind, &KINDS);
    out.push(format!(
        "Clan: {} · {} agents, {} live ({kinds})",
        f.state.replace('_', " "),
        f.agents,
        f.live
    ));
    out.push(format!("States: {}", counts(&f.by_state, &STATES)));

    out.push(String::new());
    if s.waiting.is_empty() {
        out.push("Needs input: nobody".into());
    } else {
        out.push(format!("Needs input ({}):", s.waiting.len()));
        for a in &s.waiting {
            out.push(format!("- {}", waiting_line(a)));
        }
    }
    let escalated = strings(s.status.pointer("/whip/escalated"));
    if s.stalled.is_empty() && escalated.is_empty() {
        out.push("Stalled: none".into());
    } else {
        out.push(format!(
            "Stalled ({}):",
            s.stalled.len().max(escalated.len())
        ));
        for a in &s.stalled {
            out.push(format!(
                "- {} `{}` ({}{}), idle {}",
                truncate(&a.label, LABEL_CHARS),
                a.id,
                a.kind,
                a.run_id
                    .as_deref()
                    .map(|r| format!(", {r}"))
                    .unwrap_or_default(),
                a.last_output_ms.map_or("?".into(), |t| since(now, t)),
            ));
        }
        let listed: Vec<&str> = s
            .stalled
            .iter()
            .filter_map(|a| a.terminal_handle.as_deref())
            .collect();
        for handle in escalated.iter().filter(|h| !listed.contains(&h.as_str())) {
            out.push(format!("- escalated terminal {handle}"));
        }
    }

    if !s.parked.is_empty() {
        let names: Vec<String> = s
            .parked
            .iter()
            .map(|a| format!("{} `{}`", truncate(&a.label, LABEL_CHARS), a.id))
            .collect();
        out.push(format!(
            "Parked ({}, asleep, not counted above): {}",
            s.parked.len(),
            names.join(", ")
        ));
    }

    out.push(String::new());
    out.push(runs_text(&f.runs, &s.coordinators, now));

    out.push(String::new());
    if fallback {
        out.push("Whip: unknown (Stronghold isn't running)".into());
    } else if let Some(w) = s.status.get("whip") {
        out.push(whip_line(w, now));
    }
    if !fallback {
        let auto = s.status.get("king_auto").and_then(Value::as_bool) == Some(true);
        out.push(format!(
            "King auto mode: {} ({user} sets it in the chat header)",
            if auto {
                "on — the King's actions run without {user}'s confirmation"
            } else {
                "off — destructive actions ask {user}"
            },
            user = crate::user::name()
        ));
    }
    if !fallback && let Some(n) = s.status.get("notifications") {
        out.extend(notifications_text(n, now));
    }
    if let Some(q) = &s.quotas {
        out.push(format!("Quotas: {}", quota_line(q, now)));
        if let Some(guidance) = &q.spawn_guidance {
            out.push(guidance.clone());
        }
    }
    let errors = strings(s.status.get("errors"));
    if !errors.is_empty() {
        out.push(format!("Orca errors: {}", errors.join("; ")));
    }
    out.join("\n")
}

/// The user's unread notifications, newest first, from `status`'s `notifications`.
fn notifications_text(n: &Value, now: i64) -> Vec<String> {
    let unread = n["unread"].as_u64().unwrap_or(0);
    if unread == 0 {
        return vec!["Notifications: none unread".into()];
    }
    let latest: Vec<AlertView> = n
        .get("latest_unread")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let mut out = vec![format!(
        "Notifications: {unread} unread{} (alerts lists them):",
        if latest.len() < unread as usize {
            format!(", newest {}", latest.len())
        } else {
            String::new()
        }
    )];
    out.extend(latest.iter().map(|a| alert_line(a, now)));
    out
}

fn waiting_line(a: &AgentView) -> String {
    let prompt = a
        .needs_input
        .as_ref()
        .map_or(String::new(), |p| format!(" — {}", prompt_text(p)));
    let run = a
        .run_objective
        .as_deref()
        .or(a.run_id.as_deref())
        .map(|r| format!(", run \"{}\"", truncate(r, 40)))
        .unwrap_or_default();
    format!(
        "{} `{}` ({}{run}){prompt}",
        truncate(&a.label, LABEL_CHARS),
        a.id,
        a.kind
    )
}

fn runs_text(runs: &[RunView], coordinators: &[AgentView], now: i64) -> String {
    if runs.is_empty() {
        return "Runs: none".into();
    }
    let mut sorted: Vec<&RunView> = runs.iter().collect();
    sorted.sort_by_key(|r| {
        (
            !r.needs_input,
            !r.stalled,
            r.coordinator.is_none(),
            std::cmp::Reverse(r.last_activity_ms),
        )
    });
    let mut out = vec![
        format!("Runs ({}):", runs.len()),
        "| Run | Objective | Coordinator | Tasks | Workers | Active | Flags |".into(),
        "|---|---|---|---|---|---|---|---|".into(),
    ];
    for r in sorted.iter().take(RUNS_SHOWN) {
        let coordinator = match &r.coordinator {
            Some(id) => {
                let label = coordinators
                    .iter()
                    .find(|a| &a.id == id)
                    .map_or(id.as_str(), |a| a.label.as_str());
                format!(
                    "{} ({})",
                    truncate(label, 28),
                    r.coordinator_state.as_deref().unwrap_or("?")
                )
            }
            None if r.attendant.is_some() => "gone (only its attendant is live)".into(),
            None => "none".into(),
        };
        let tasks = r.tasks.map_or("?".into(), |t| {
            let mut parts = vec![format!("{}/{} done", t.completed, t.total)];
            for (n, name) in [
                (t.dispatched, "dispatched"),
                (t.ready, "ready"),
                (t.pending, "pending"),
                (t.blocked, "blocked"),
                (t.failed, "failed"),
            ] {
                if n > 0 {
                    parts.push(format!("{n} {name}"));
                }
            }
            parts.join(", ")
        });
        let workers = if r.workers == 0 {
            "0".into()
        } else {
            let active: Vec<String> = ["working", "needs_input", "stalled", "idle"]
                .iter()
                .filter_map(|s| {
                    r.by_state
                        .get(*s)
                        .map(|n| format!("{n} {}", s.replace('_', " ")))
                })
                .collect();
            if active.is_empty() {
                r.workers.to_string()
            } else {
                format!("{} ({})", r.workers, active.join(", "))
            }
        };
        let mut flags = Vec::new();
        if r.needs_input {
            flags.push("NEEDS INPUT");
        }
        if r.stalled {
            flags.push("STALLED");
        }
        out.push(format!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            r.id,
            cell(&truncate(r.objective.as_deref().unwrap_or("-"), 50)),
            cell(&coordinator),
            tasks,
            workers,
            r.last_activity_ms.map_or("-".into(), |t| since(now, t)),
            flags.join(", "),
        ));
    }
    if runs.len() > RUNS_SHOWN {
        out.push(format!(
            "…and {} older runs (see structuredContent.clan.runs)",
            runs.len() - RUNS_SHOWN
        ));
    }
    out.join("\n")
}

fn whip_line(w: &Value, now: i64) -> String {
    let on = |k: &str| w.get(k).and_then(Value::as_bool) == Some(true);
    let mut parts = vec![format!(
        "Whip: {}{}",
        if on("enabled") { "on" } else { "off" },
        if on("dry_run") { ", dry-run" } else { ", LIVE" }
    )];
    if let Some(n) = w.get("findings").and_then(Value::as_u64) {
        parts.push(format!("{n} stall findings"));
    }
    let escalated = strings(w.get("escalated"));
    parts.push(format!("{} escalated", escalated.len()));
    match w.get("last_tick_ms").and_then(Value::as_i64) {
        Some(t) => parts.push(format!("last tick {}", since(now, t))),
        None => parts.push("no tick yet".into()),
    }
    parts.join(" · ")
}

fn quota_line(q: &QuotasView, now: i64) -> String {
    if q.providers.is_empty() {
        return q.error.clone().unwrap_or_else(|| "none reported".into());
    }
    let mut line = q
        .providers
        .iter()
        .map(|p| {
            let windows: Vec<String> = p
                .windows
                .iter()
                .map(|w| {
                    let reset = w
                        .resets_at_ms
                        .map(|t| format!(" ({})", reset_text(t - now)))
                        .unwrap_or_default();
                    format!("{} {:.0}%{reset}", w.label, w.used_percent)
                })
                .collect();
            format!("{} {}", p.name, windows.join(", "))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    if let Some(error) = &q.error {
        line.push_str(&format!(" (last known; refresh failed: {error})"));
    }
    line
}

fn list_agents(control: &mut dyn Control, p: &Params) -> ToolResult {
    let limit = p
        .usize("limit")?
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let mut filters = Map::new();
    for key in ["state", "kind"] {
        if let Some(v) = p.strings(key)? {
            filters.insert(key.into(), json!(v));
        }
    }
    for key in ["run", "repo", "text"] {
        if let Some(v) = p.str(key)? {
            filters.insert(key.into(), json!(v));
        }
    }
    for key in ["needs_input", "live", "parked", "include_history"] {
        if let Some(v) = p.bool(key)? {
            filters.insert(key.into(), json!(v));
        }
    }
    let filters = Value::Object(filters);
    let (agents, fallback) =
        with_fallback(control, |c| agents_of(&c.call("agents", filters.clone())?))?;
    let now = now_ms();
    let shown = &agents[..agents.len().min(limit)];
    let mut out = Vec::new();
    if fallback {
        out.push(FALLBACK_NOTE.to_owned());
        out.push(String::new());
    }
    if agents.is_empty() {
        out.push("No agents match.".into());
    } else {
        out.push(format!(
            "{} agents{}:",
            agents.len(),
            if shown.len() < agents.len() {
                format!(" (showing {}; raise limit for more)", shown.len())
            } else {
                String::new()
            }
        ));
        out.push("| id | kind | state | label | run | idle | mission | status |".into());
        out.push("|---|---|---|---|---|---|---|---|".into());
        for a in shown {
            let mut state = a.state.clone();
            if !a.live && a.kind != "subagent" {
                state.push_str(" (closed)");
            }
            if a.parked {
                state.push_str(" (parked)");
            }
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} |",
                a.id,
                a.kind,
                state,
                cell(&truncate(&a.label, LABEL_CHARS)),
                a.run_id.as_deref().unwrap_or("-"),
                a.last_output_ms.map_or("-".into(), |t| since(now, t)),
                a.mission.as_ref().map_or("-".into(), |m| cell(&format!(
                    "{} ({})",
                    m.text,
                    m.stamp(now)
                ))),
                a.status_summary
                    .as_ref()
                    .map_or("-".into(), |s| cell(&format!(
                        "{} ({})",
                        s.text,
                        s.stamp(now)
                    ))),
            ));
        }
    }
    let shells = control.call("shells", Value::Null).ok();
    if let Some(shells) = &shells {
        out.push(format!(
            "Bare shells across the clan: {}. Use clean_shells for the dry run.",
            shells["count"]
        ));
    }
    let structured = json!({
        "fallback": fallback,
        "count": agents.len(),
        "bare_shells": shells,
        "shown": shown.len(),
        "agents": shown.iter().map(compact).collect::<Vec<_>>(),
    });
    Ok(ToolOutput::ok(out.join("\n"), structured))
}

/// The fields a chat needs from an agent.
fn compact(a: &AgentView) -> Value {
    json!({
        "id": a.id,
        "kind": a.kind,
        "label": a.label,
        "state": a.state,
        "live": a.live,
        "run_id": a.run_id,
        "repo": a.repo,
        "branch": a.branch,
        "agent": a.agent,
        "parent": a.parent,
        "idle_secs": a.last_output_ms.map(|t| ((now_ms() - t) / 1000).max(0)),
        "needs_input": a.needs_input,
        "stalled": a.stalled,
        "released": a.released,
        "parked": a.parked,
        "status_summary": a.status_summary,
        "mission": a.mission,
    })
}

fn get_agent(control: &mut dyn Control, p: &Params) -> ToolResult {
    let id = p.required_str("id")?;
    let mut params = json!({ "id": id });
    if let Some(lines) = p.usize("lines")? {
        params["lines"] = json!(lines);
    }
    let result = control.call("agent", params)?;
    let a: AgentView = parse(result.get("agent").unwrap_or(&Value::Null))?;
    let now = now_ms();
    let mut out = vec![format!(
        "{} — {}, {}{}",
        a.label,
        a.kind,
        a.state.replace('_', " "),
        if a.live {
            " (live)"
        } else {
            " (terminal closed)"
        }
    )];
    let mut facts = vec![format!("id `{}`", a.id)];
    if let Some(h) = &a.terminal_handle {
        facts.push(format!("terminal {h}"));
    }
    if let Some(r) = &a.run_id {
        match &a.run_objective {
            Some(o) => facts.push(format!("run {r} \"{}\"", truncate(o, 60))),
            None => facts.push(format!("run {r}")),
        }
    }
    if let Some(t) = &a.task_id {
        facts.push(format!("task {t}"));
    }
    facts.push(format!(
        "repo {}{}",
        a.repo,
        a.branch
            .as_deref()
            .map(|b| format!(" @ {b}"))
            .unwrap_or_default()
    ));
    if let Some(agent) = &a.agent {
        facts.push(agent.clone());
    }
    if let Some(t) = a.last_output_ms {
        facts.push(format!("last output {}", since(now, t)));
    }
    if let Some(t) = &a.tokens {
        facts.push(format!("{} tokens", human_count(t.total)));
    }
    out.push(facts.join(" · "));
    if let Some(prompt) = &a.pending_prompt {
        let question = prompt
            .question
            .clone()
            .unwrap_or_else(|| prompt.rows.join("\n"));
        out.push(format!("Pending prompt: {question}"));
        if let Some(subject) = &prompt.permission {
            out.push(subject.rows.join("\n"));
        }
        if let Some(plan) = &prompt.plan {
            out.push(plan.clone());
        } else if prompt.kind == crate::prompt::Kind::Plan {
            out.push(prompt.rows.join("\n"));
        }
        out.extend(
            prompt
                .options
                .iter()
                .map(|option| format!("{}. {}", option.id, option.label)),
        );
    } else if let Some(prompt) = &a.needs_input {
        out.push(format!("Needs input: {}", prompt_text(prompt)));
    }
    if a.stalled || a.escalated {
        out.push("Stalled (escalated by the whip)".into());
    }
    if a.parked {
        out.push(format!(
            "Parked in the resting area{} (the whip leaves it alone; sending it text wakes it)",
            a.parked_at_ms
                .map(|t| format!(" {}", since(now, t)))
                .unwrap_or_default()
        ));
    }
    if let Some(parent) = &a.parent {
        out.push(format!("Parent: {parent}"));
    }
    let children = strings(result.get("children"));
    if !children.is_empty() {
        let more = children.len().saturating_sub(CHILDREN_SHOWN);
        out.push(format!(
            "Children ({}): {}{}",
            children.len(),
            children[..children.len() - more].join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        ));
    }
    if let Some(mission) = &a.mission {
        out.push(format!(
            "Mission: {} ({})",
            mission.text,
            mission.stamp(now)
        ));
    }
    if let Some(summary) = &a.status_summary {
        out.push(format!("Status: {} ({})", summary.text, summary.stamp(now)));
    }
    match result.get("screen") {
        Some(Value::Object(screen)) => {
            if let Some(e) = screen.get("error").and_then(Value::as_str) {
                out.push(format!("Screen read failed: {e}"));
            } else {
                let lines = strings(screen.get("lines"));
                out.push(format!("Screen (last {} lines):", lines.len()));
                out.push("```".into());
                out.extend(lines.iter().map(|l| tidy_line(l)));
                out.push("```".into());
            }
        }
        _ => {
            if let Some(preview) = &a.preview {
                out.push(format!("Preview: {preview}"));
            }
        }
    }
    Ok(ToolOutput::ok(out.join("\n"), result))
}

/// Sends as `origin`, so Stronghold draws the message from the caller.
fn send_to_agent(control: &mut dyn Control, origin: &Origin, p: &Params) -> ToolResult {
    let id = p.required_str("id")?;
    let text = p
        .str("text")?
        .ok_or_else(|| Error::Args("missing \"text\"".into()))?;
    let submit = p.bool("submit")?.unwrap_or(true);
    if text.is_empty() && !submit {
        return Err(Error::Args(
            "text is empty and submit is false: nothing to send".into(),
        ));
    }
    let params = json!({"id": id, "text": text, "enter": submit, "origin": origin});
    let result = control.call("send", params)?;
    let agent = result.get("agent").and_then(Value::as_str).unwrap_or(id);
    let mut text = if submit {
        format!("Sent to {agent} and pressed Enter.")
    } else {
        format!("Typed into {agent} (not submitted).")
    };
    if result.get("woke").and_then(Value::as_bool) == Some(true) {
        text.push_str(" It was parked; it is awake now.");
    }
    Ok(ToolOutput::ok(text, result))
}

fn press_key(control: &mut dyn Control, origin: &Origin, p: &Params) -> ToolResult {
    let id = p.required_str("id")?;
    let key = p.required_str("key")?;
    let method = match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => "enter",
        "esc" | "escape" => "esc",
        "interrupt" | "ctrl-c" | "ctrl+c" => "interrupt",
        other => {
            return Err(Error::Args(format!(
                "unknown key {other:?}: use enter, esc or interrupt"
            )));
        }
    };
    let result = control.call(method, json!({ "id": id, "origin": origin }))?;
    let agent = result.get("agent").and_then(Value::as_str).unwrap_or(id);
    Ok(ToolOutput::ok(
        format!("Pressed {method} in {agent}."),
        result,
    ))
}

fn close_agents(control: &mut dyn Control, origin: &Origin, p: &Params) -> ToolResult {
    let ids = p
        .strings("ids")?
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| Error::Args("missing \"ids\"".into()))?;
    let whole_tab = p.bool("whole_tab")?.unwrap_or(false);
    let dry_run = p.bool("dry_run")?.unwrap_or(true);
    let mut params = json!({ "whole_tab": whole_tab, "dry_run": dry_run, "origin": origin });
    match ids.as_slice() {
        [one] => params["id"] = json!(one),
        _ => params["ids"] = json!(ids),
    }
    let result = control.call("close", params)?;
    Ok(ToolOutput::ok(close_text(&result, dry_run), result))
}

fn close_text(result: &Value, dry_run: bool) -> String {
    let plan = result.get("plan").cloned().unwrap_or_default();
    let mut out = vec![if dry_run {
        "DRY RUN: nothing was closed. This is the plan:".to_owned()
    } else if result.get("ok").and_then(Value::as_bool) == Some(true) {
        "Closed. Steps run:".to_owned()
    } else {
        "Close finished with failures:".to_owned()
    }];
    let targets = plan
        .get("targets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    out.push(format!("Targets ({}):", targets.len()));
    for t in &targets {
        out.push(format!(
            "- {} `{}` ({})",
            t.get("label").and_then(Value::as_str).unwrap_or("?"),
            t.get("id").and_then(Value::as_str).unwrap_or("?"),
            t.get("kind").and_then(Value::as_str).unwrap_or("?"),
        ));
    }
    let outcomes = result.get("steps").and_then(Value::as_array);
    if let Some(steps) = plan.get("steps").and_then(Value::as_array) {
        out.push("Steps:".into());
        for (i, step) in steps.iter().enumerate() {
            let command = step.get("command").and_then(Value::as_str).unwrap_or("?");
            let outcome = outcomes.and_then(|o| o.get(i)).map_or(String::new(), |o| {
                let ok = o.get("ok").and_then(Value::as_bool) == Some(true);
                let note = o
                    .get("note")
                    .and_then(Value::as_str)
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default();
                format!(" -> {}{note}", if ok { "ok" } else { "FAILED" })
            });
            out.push(format!("- `{command}`{outcome}"));
        }
    }
    let warnings = strings(plan.get("warnings"));
    if !warnings.is_empty() {
        out.push("Warnings:".into());
        out.extend(warnings.iter().map(|w| format!("- {w}")));
    }
    if let Some(refused) = plan.get("refused").and_then(Value::as_str) {
        out.push(format!("Refused: {refused}"));
    }
    if dry_run {
        if plan.get("can_run").and_then(Value::as_bool) == Some(false) {
            out.push("This plan cannot run.".into());
        } else {
            out.push(
                "To really close, confirm with {user} (the King in auto mode needn't), then call \
                 close_agents again with dry_run=false."
                    .into(),
            );
        }
    }
    out.join("\n")
}

fn park_agents(control: &mut dyn Control, p: &Params) -> ToolResult {
    let ids = p
        .strings("ids")?
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| Error::Args("missing \"ids\"".into()))?;
    let wake = p.bool("wake")?.unwrap_or(false);
    let result = control.call("park", json!({ "ids": ids, "park": !wake }))?;
    let mut out = Vec::new();
    for r in result["results"].as_array().into_iter().flatten() {
        let who = r["label"]
            .as_str()
            .or(r["agent"].as_str())
            .unwrap_or("?")
            .to_owned();
        let id = r["id"]
            .as_str()
            .map(|i| format!(" `{i}`"))
            .unwrap_or_default();
        out.push(match (r["ok"].as_bool(), r["changed"].as_bool()) {
            (Some(true), Some(true)) if wake => {
                format!("- {who}{id}: woke, back in the live clan")
            }
            (Some(true), Some(true)) => format!("- {who}{id}: parked in the resting area"),
            (Some(true), _) if wake => format!("- {who}{id}: wasn't parked"),
            (Some(true), _) => format!("- {who}{id}: already parked"),
            _ => format!(
                "- {who}{id}: not {}: {}",
                if wake { "woken" } else { "parked" },
                r["error"].as_str().unwrap_or("?")
            ),
        });
    }
    out.push(format!(
        "{} parked in all.",
        result["parked_now"].as_u64().unwrap_or(0)
    ));
    Ok(ToolOutput::ok(out.join("\n"), result))
}

fn bury(control: &mut dyn Control, p: &Params) -> ToolResult {
    let ids = p
        .strings("ids")?
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| Error::Args("missing \"ids\"".into()))?;
    let mut params = json!({ "ids": ids });
    if let Some(note) = p.str("note")? {
        params["note"] = json!(note);
    }
    let result = control.call("graveyard_bury", params)?;
    let mut out = Vec::new();
    for r in result["results"].as_array().into_iter().flatten() {
        let who = r["label"].as_str().or(r["agent"].as_str()).unwrap_or("?");
        out.push(match r["ok"].as_bool() {
            Some(true) => format!("- {who}: queued for burial"),
            _ => format!(
                "- {who}: not buried: {}",
                r["error"].as_str().unwrap_or("?")
            ),
        });
    }
    out.push(format!(
        "{} queued; the embalmer buries them within a minute.",
        result["queued"].as_u64().unwrap_or(0)
    ));
    Ok(ToolOutput::ok(out.join("\n"), result))
}

fn broadcast(control: &mut dyn Control, origin: &Origin, p: &Params) -> ToolResult {
    let text = p.required_str("text")?;
    let runs = p.strings("runs")?.filter(|r| !r.is_empty());
    let all = p.bool("all")?.unwrap_or(false);
    let params = match (runs, all) {
        (Some(_), true) => return Err(Error::Args("give either runs or all, not both".into())),
        (None, false) => return Err(Error::Args("give runs (run ids) or all=true".into())),
        (Some(runs), false) => json!({ "text": text, "runs": runs, "origin": origin }),
        (None, true) => json!({ "text": text, "all": true, "origin": origin }),
    };
    let result = control.call("broadcast", params)?;
    let n = |k: &str| result.get(k).and_then(Value::as_u64).unwrap_or(0);
    let mut out = vec![format!(
        "Broadcast sent to {} coordinators ({} failed).",
        n("sent"),
        n("failed")
    )];
    for d in result
        .get("deliveries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let ok = d.get("ok").and_then(Value::as_bool) == Some(true);
        out.push(format!(
            "- {} for {}: {}",
            d.get("coordinator").and_then(Value::as_str).unwrap_or("?"),
            strings(d.get("runs")).join(", "),
            if ok {
                "delivered".to_owned()
            } else {
                d.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("failed")
                    .to_owned()
            }
        ));
    }
    let skipped = result.get("skipped").and_then(Value::as_array);
    if let Some(skipped) = skipped.filter(|s| !s.is_empty()) {
        out.push("Skipped:".into());
        for s in skipped {
            out.push(format!(
                "- {}: {}",
                s.get("run_id").and_then(Value::as_str).unwrap_or("?"),
                s.get("reason").and_then(Value::as_str).unwrap_or("?"),
            ));
        }
    }
    Ok(ToolOutput::ok(out.join("\n"), result))
}

fn whip_status(control: &mut dyn Control, p: &Params) -> ToolResult {
    let limit = p.usize("limit")?.unwrap_or(DEFAULT_WHIP_LOG);
    let result = control.call("whip", json!({ "limit": limit }))?;
    let w: WhipView = parse(&result)?;
    let now = now_ms();
    let mut out = vec![whip_line(&result, now)];
    out.push(format!(
        "Settings: notify {} · stall threshold {} · cooldown {} · max {} nudges · tick {} · \
         abandon after {}",
        if w.notify { "on" } else { "off" },
        format_duration(w.threshold_ms),
        format_duration(w.cooldown_ms),
        w.max_nudges,
        format_duration(w.tick_ms),
        format_duration(w.abandon_after_ms),
    ));
    if !w.escalated.is_empty() {
        out.push(format!("Escalated: {}", w.escalated.join(", ")));
    }
    if w.log.is_empty() {
        out.push("Log: empty".into());
    } else {
        out.push(format!(
            "Log (newest last, {} actions since start):",
            w.actions_logged
        ));
        out.extend(w.log.iter().map(|e| format!("- {}", whip_entry(e, now))));
    }
    Ok(ToolOutput::ok(out.join("\n"), result))
}

fn whip_entry(e: &WhipLogView, now: i64) -> String {
    format!(
        "{}{}{}: {} → {} ({}) = {}",
        since(now, e.at_ms),
        if e.manual { " [manual]" } else { "" },
        if e.dry_run { " [dry-run]" } else { "" },
        e.action,
        e.target,
        e.reason,
        e.outcome
    )
}

fn set_whip(control: &mut dyn Control, p: &Params) -> ToolResult {
    let mut params = Map::new();
    for key in ["enabled", "dry_run", "notify"] {
        if let Some(v) = p.bool(key)? {
            params.insert(key.into(), json!(v));
        }
    }
    if params.is_empty() {
        return Err(Error::Args(
            "give at least one of enabled, dry_run, notify".into(),
        ));
    }
    let result = control.call("whip_settings", Value::Object(params))?;
    let changed = result.get("changed").and_then(Value::as_bool) == Some(true);
    let on = |k: &str| {
        result
            .pointer(&format!("/settings/{k}"))
            .and_then(Value::as_bool)
    };
    let flag = |k: &str| match on(k) {
        Some(true) => "on",
        Some(false) => "off",
        None => "?",
    };
    let text = format!(
        "{} Whip: enabled {}, dry-run {}, notify {}.",
        if changed { "Saved." } else { "No change." },
        flag("enabled"),
        flag("dry_run"),
        flag("notify"),
    );
    Ok(ToolOutput::ok(text, result))
}

fn whip_agents(control: &mut dyn Control, p: &Params) -> ToolResult {
    let ids = p.strings("ids")?.filter(|ids| !ids.is_empty());
    let stalled = p.bool("stalled")?.unwrap_or(false);
    let params = match (ids, stalled) {
        (Some(_), true) => return Err(Error::Args("give either ids or stalled, not both".into())),
        (None, false) => return Err(Error::Args("give ids (agent ids) or stalled=true".into())),
        (Some(ids), false) => json!({ "ids": ids }),
        (None, true) => json!({ "stalled": true }),
    };
    let result = control.call("whip", params)?;
    let text = if stalled {
        whip_pass_text(&result)
    } else {
        manual_whip_text(&result)
    };
    Ok(ToolOutput::ok(text, result))
}

fn spawn_session(control: &mut dyn Control, args: &Value) -> ToolResult {
    let parsed = crate::spawn::SpawnArgs::parse(args)?;
    let result = control.call("spawn", parsed.to_params())?;
    Ok(ToolOutput::ok(spawn_text(&parsed, &result), result))
}

pub(super) fn spawn_text(args: &crate::spawn::SpawnArgs, result: &Value) -> String {
    let s = |k: &str| result.get(k).and_then(Value::as_str);
    let chosen = s("agent")
        .and_then(crate::spawn::Agent::parse)
        .or(args.agent)
        .unwrap_or_default();
    let agent = chosen.label();
    let place = s("worktree_path").or(s("worktree_id")).unwrap_or("?");
    let mut out = vec![match s("handle") {
        Some(handle) => format!("Started {agent} in {handle} ({place})."),
        None => format!("Started {agent} ({place})."),
    }];
    if let Some(node) = s("node") {
        out.push(format!("Node: {node}"));
    }
    if let (Some(task), Some(dispatch)) = (s("task_id"), s("dispatch_id")) {
        out.push(format!("Task {task}, dispatch {dispatch}."));
    }
    out.push(match (s("model"), s("effort")) {
        (Some(model), Some(effort)) => format!("Model: {model}, effort {effort}."),
        (Some(model), None) => format!("Model: {model}."),
        (None, _) => format!("Model: the {agent} CLI default."),
    });
    if let Some(note) = s("quota_rule") {
        out.push(note.to_owned());
    }
    let verified = result.get("verified").and_then(Value::as_bool) == Some(true);
    out.push(if verified {
        "The prompt shows as started.".into()
    } else {
        "Could not confirm the prompt started: check the terminal (get_agent).".into()
    });
    for note in strings(result.get("notes")) {
        out.push(format!("- {note}"));
    }
    out.join("\n")
}

fn manual_whip_text(result: &Value) -> String {
    let n = |k: &str| result.get(k).and_then(Value::as_u64).unwrap_or(0);
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("?").to_owned();
    let mut out = vec![format!(
        "Sent {} Stronghold nudge{} ({} failed).",
        n("sent"),
        if n("sent") == 1 { "" } else { "s" },
        n("failed")
    )];
    for nudge in result
        .get("nudges")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let via = nudge.get("via").cloned().unwrap_or_default();
        let via = match (via.get("bus"), via.get("terminal")) {
            (Some(to), _) => format!("bus to {}", to.as_str().unwrap_or("?")),
            (None, Some(_)) => "typed into its terminal".into(),
            _ => "?".into(),
        };
        out.push(format!(
            "- {} `{}` via {via}: {}",
            s(nudge, "label"),
            s(nudge, "id"),
            s(nudge, "outcome")
        ));
        if let Some(warning) = nudge.get("warning").and_then(Value::as_str) {
            out.push(format!("  Warning: {warning}"));
        }
    }
    let skipped = result.get("skipped").and_then(Value::as_array);
    if let Some(skipped) = skipped.filter(|s| !s.is_empty()) {
        out.push("Skipped:".into());
        for skip in skipped {
            out.push(format!(
                "- {} `{}`: {}",
                s(skip, "label"),
                s(skip, "id"),
                s(skip, "reason")
            ));
        }
    }
    if result.get("automatic_dry_run").and_then(Value::as_bool) == Some(true) && n("sent") > 0 {
        out.push("Manual nudges are live even though the automatic whip is in dry-run.".into());
    }
    out.join("\n")
}

fn whip_pass_text(result: &Value) -> String {
    if result.get("ran").and_then(Value::as_bool) == Some(false) {
        return "The whip pass did not run: Stronghold has no clan data yet.".into();
    }
    let dry_run = result.get("dry_run").and_then(Value::as_bool) == Some(true);
    let actions = result
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mode = if dry_run {
        " (dry-run: nothing sent)"
    } else {
        ""
    };
    let mut out = vec![if actions.is_empty() {
        format!(
            "Whip pass ran{mode}: nothing to do (no stall due, or all in cooldown or escalated)."
        )
    } else {
        format!("Whip pass ran{mode}: {} action(s):", actions.len())
    }];
    for a in &actions {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("?");
        out.push(format!(
            "- {} → {} = {}",
            s("action"),
            s("target"),
            s("outcome")
        ));
    }
    out.join("\n")
}

fn focus_agent(control: &mut dyn Control, p: &Params) -> ToolResult {
    let id = p.required_str("id")?;
    let raise = p.bool("raise_window")?.unwrap_or(false);
    let result = control.call("focus", json!({ "id": id, "raise": raise }))?;
    let selected = result.get("selected").and_then(Value::as_str).unwrap_or(id);
    let mut text = format!("Focused {selected} in the hold.");
    if result.get("hidden_by_filter").and_then(Value::as_bool) == Some(true) {
        text.push_str(
            " It is selected but hidden by the current filter (set_filter clear=true shows it).",
        );
    }
    Ok(ToolOutput::ok(text, result))
}

fn open_line(control: &mut dyn Control, origin: &Origin, p: &Params) -> ToolResult {
    if std::env::var_os(crate::chat::config::KING_ENV).is_none() {
        return Err(Error::Args(
            "open_line is only for the King's chat; ask Karl to open a call from Stronghold".into(),
        ));
    }
    let id = p.required_str("id")?;
    let note = p.str("note")?;
    let result = control.call(
        "open_line",
        json!({ "id": id, "note": note, "origin": origin, "king": true }),
    )?;
    let name = result
        .get("connected")
        .and_then(Value::as_str)
        .unwrap_or(id);
    Ok(ToolOutput::ok(
        crate::user::fill(&format!(
            "{{user}} is on the line with {name}. Their next words go to {name}, not you, until they hang up."
        )),
        result,
    ))
}

fn set_filter(control: &mut dyn Control, args: &Value) -> ToolResult {
    let mut params = Map::new();
    if let Some(obj) = args.as_object() {
        for key in [
            "clear",
            "repos",
            "states",
            "kinds",
            "text",
            "show_loose",
            "show_released",
        ] {
            if let Some(v) = obj.get(key).filter(|v| !v.is_null()) {
                params.insert(key.into(), v.clone());
            }
        }
    }
    let result = control.call("filter", Value::Object(params))?;
    let f = result.get("filter").cloned().unwrap_or_default();
    let list = |k: &str| {
        let v = strings(f.get(k));
        if v.is_empty() {
            "all".into()
        } else {
            v.join(", ")
        }
    };
    let text = format!(
        "Filter: repos {}, states {}, kinds {}, text {:?}, loose terminals {}, released {}. {} nodes hidden.",
        list("repos"),
        list("states"),
        list("kinds"),
        f.get("text").and_then(Value::as_str).unwrap_or(""),
        if f.get("show_loose").and_then(Value::as_bool) == Some(false) {
            "hidden"
        } else {
            "shown"
        },
        if f.get("show_released").and_then(Value::as_bool) == Some(false) {
            "hidden"
        } else {
            "shown"
        },
        f.get("hidden").and_then(Value::as_u64).unwrap_or(0),
    );
    Ok(ToolOutput::ok(text, result))
}

fn simple(control: &mut dyn Control, method: &str, text: &str) -> ToolResult {
    let result = control.call(method, Value::Null)?;
    Ok(ToolOutput::ok(text.into(), result))
}

fn alerts(control: &mut dyn Control, p: &Params) -> ToolResult {
    let limit = p.usize("limit")?.unwrap_or(DEFAULT_ALERTS).max(1);
    let unread_only = p.bool("unread_only")?.unwrap_or(false);
    let result = control.call("alerts", Value::Null)?;
    let all: Vec<AlertView> = parse(result.get("alerts").unwrap_or(&Value::Null))?;
    let unread = all.iter().filter(|a| !a.read).count();
    let listed: Vec<&AlertView> = all.iter().filter(|a| !unread_only || !a.read).collect();
    let shown = &listed[..listed.len().min(limit)];
    let now = now_ms();
    let mut out = vec![if listed.is_empty() {
        if unread_only {
            "No unread alerts."
        } else {
            "No alerts."
        }
        .to_owned()
    } else {
        format!(
            "{} alerts, {unread} unread (newest first, showing {}):",
            all.len(),
            shown.len()
        )
    }];
    out.extend(shown.iter().map(|a| alert_line(a, now)));
    let structured = json!({ "count": all.len(), "unread": unread, "alerts": shown });
    Ok(ToolOutput::ok(out.join("\n"), structured))
}

/// `- [unread] warn · 3m ago: fix-login: Blocked on schema ×2 `term:…` — message <url>`
fn alert_line(a: &AlertView, now: i64) -> String {
    let mut line = format!(
        "- {}{}{}: ",
        if a.read { "" } else { "[unread] " },
        if a.severity.is_empty() {
            String::new()
        } else {
            format!("{} · ", a.severity)
        },
        since(now, a.at_ms),
    );
    if let Some(agent) = &a.agent
        && a.source == "agent"
    {
        line.push_str(&format!("{agent}: "));
    }
    if a.source == "review" {
        let state =
            a.pr.as_ref()
                .and_then(|pr| pr["state"].as_str())
                .unwrap_or("unknown; not pending evidence");
        line.push_str(&format!("[PR {state}] "));
    }
    line.push_str(&a.title);
    if a.count > 1 {
        line.push_str(&format!(" ×{}", a.count));
    }
    if let Some(node) = &a.node {
        line.push_str(&format!(" `{node}`"));
    }
    if !a.message.is_empty() {
        line.push_str(&format!(" — {}", truncate(&a.message, 200)));
    }
    if let Some(url) = &a.url {
        line.push_str(&format!(" <{url}>"));
    }
    line
}

fn quotas(control: &mut dyn Control) -> ToolResult {
    let result = control.call("quotas", Value::Null)?;
    let q: QuotasView = parse(&result)?;
    let now = now_ms();
    let mut out = Vec::new();
    if q.providers.is_empty() {
        out.push(format!(
            "No quotas reported{}.",
            q.error
                .as_deref()
                .map(|e| format!(": {e}"))
                .unwrap_or_default()
        ));
    }
    if let Some(guidance) = &q.spawn_guidance {
        out.push(guidance.clone());
    }
    for p in &q.providers {
        out.push(format!(
            "{}{}:",
            p.name,
            p.error
                .as_deref()
                .map(|e| format!(" (error: {e})"))
                .unwrap_or_default()
        ));
        for w in &p.windows {
            let reset = w
                .resets_at_ms
                .map(|t| format!(", {}", reset_text(t - now)))
                .or_else(|| w.reset_description.as_deref().map(|d| format!(", {d}")))
                .unwrap_or_default();
            let severity = if w.severity == "normal" {
                String::new()
            } else {
                format!(" [{}]", w.severity.to_uppercase())
            };
            out.push(format!(
                "- {} {:.0}% used{reset}{severity}",
                w.label, w.used_percent
            ));
        }
    }
    Ok(ToolOutput::ok(out.join("\n"), result))
}

fn health(control: &mut dyn Control) -> ToolResult {
    let result = control.call("health", Value::Null)?;
    let report: HealthReport = parse(&result)?;
    let problems = report.problems().count();
    let checked = report.checked_at_ms.map_or_else(
        || "checks still running".to_owned(),
        |at| format!("checked {}", since(now_ms(), at)),
    );
    let mut out = vec![format!(
        "Health: {} — {} ({checked}).",
        report.level.name().to_uppercase(),
        match problems {
            0 => "all checks pass".to_owned(),
            1 => "1 problem".to_owned(),
            n => format!("{n} problems"),
        }
    )];
    out.push(format!("Window build: {}", report.window_commit));
    for check in &report.checks {
        let mut line = format!(
            "- [{}] {}: {}",
            check.level.name(),
            check.name,
            check.detail
        );
        if let Some(fix) = &check.fix {
            line.push_str(&format!(" — fix: {fix}"));
        }
        out.push(line);
    }
    Ok(ToolOutput::ok(out.join("\n"), result))
}

// ---------------------------------------------------------------------------
// Formatting

/// "3m ago", or "just now".
fn since(now: i64, at_ms: i64) -> String {
    let ms = now - at_ms;
    if ms < 1_000 {
        "just now".into()
    } else {
        format!("{} ago", format_duration(ms))
    }
}

/// "resets in 2h 10m", or "reset passed" when the reset time is not in the future.
fn reset_text(in_ms: i64) -> String {
    if in_ms <= 0 {
        "reset passed".into()
    } else {
        format!("resets in {}", format_duration(in_ms))
    }
}

/// What a waiting agent's prompt is, e.g. "choice: 1. Yes | 2. No".
fn prompt_text(p: &PromptView) -> String {
    let kind = match p.kind.as_str() {
        "unknown" => "an answer (screen prompt not parsed)".to_owned(),
        other => other.replace('_', " "),
    };
    let question = if p.question.is_empty() {
        kind
    } else {
        format!(
            "{kind}: {}",
            truncate(&crate::prompt::prose(&p.question), 120)
        )
    };
    if p.options.is_empty() {
        question
    } else {
        format!("{question}: {}", p.options.join(" | "))
    }
}

/// `"working 3, idle 2"` in `order`, then any other keys.
fn counts(map: &std::collections::BTreeMap<String, usize>, order: &[&str]) -> String {
    let mut parts: Vec<String> = order
        .iter()
        .filter_map(|k| map.get(*k).map(|n| format!("{} {n}", k.replace('_', " "))))
        .collect();
    parts.extend(
        map.iter()
            .filter(|(k, _)| !order.contains(&k.as_str()))
            .map(|(k, n)| format!("{k} {n}")),
    );
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(", ")
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// A screen row without the terminal's padding: runs of 8+ spaces become 4, runs of 40+ of any
/// other character (box-drawing rules) become 40, and the row is cut at [`SCREEN_LINE_CHARS`].
pub(crate) fn tidy_line(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.trim_end().chars().peekable();
    while let Some(c) = chars.next() {
        let mut run = 1;
        while chars.peek() == Some(&c) {
            chars.next();
            run += 1;
        }
        let keep = match c {
            ' ' if run >= 8 => 4,
            _ => run.min(40),
        };
        out.extend(std::iter::repeat_n(c, keep));
    }
    truncate(&out, SCREEN_LINE_CHARS)
}

/// Safe inside a Markdown table cell.
fn cell(s: &str) -> String {
    s.replace('|', "/").replace('\n', " ")
}

fn human_count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}
