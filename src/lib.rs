//! Stronghold: the Orca agent clan as dwarves in a live hold.

// Stub modules are filled in by later milestones.
#![allow(dead_code)]

pub mod actions;
pub mod agent_input;
pub mod agent_reports;
pub mod app;
pub mod ask;
pub mod attention;
pub mod board;
pub mod broadcast;
pub mod chat;
pub mod clan;
pub mod claude;
pub mod close;
pub mod codex;
pub mod control;
pub mod detect;
pub mod envoy;
pub mod file_activity;
pub mod finish;
pub mod graveyard;
pub mod health;
pub mod history;
pub mod hotkey;
pub mod inspector;
pub mod king_inbox;
pub mod ledger;
pub mod legacy;
pub mod linear;
pub mod links;
pub mod logfile;
pub mod login_path;
pub mod mail;
pub mod mcp;
pub mod mcp_auth;
pub mod mcp_servers;
pub mod messages;
pub mod model;
pub mod notify;
pub mod orca;
pub mod park;
pub mod paths;
pub mod persist;
pub mod plain_words;
pub mod playbook;
pub mod poller;
pub mod presence;
pub mod prompt;
pub mod pylon;
pub mod quota;
pub mod review;
pub mod risen;
pub mod spawn;
pub mod stale;
pub mod status_summary;
mod subprocess;
pub mod suggest;
pub mod traffic;
pub mod ui;
pub mod update;
pub mod user;
pub mod voice;
pub mod waiting;
pub mod whip;
pub mod worktrees;

pub use app::StrongholdApp;

/// Window and application title.
pub const APP_NAME: &str = "Stronghold";

pub mod lorekeeper;
pub mod schedule;

pub mod plain_terminal;
pub mod wrap_up;

pub mod spend;

pub mod shells;

pub mod recovery;

pub mod file_paths;

pub mod tool_usage;
