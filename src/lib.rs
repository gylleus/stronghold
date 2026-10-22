//! Stronghold: the Orca agent clan as dwarves in a live hold.

// Stub modules are filled in by later milestones.
#![allow(dead_code)]

pub mod actions;
pub mod agent_reports;
pub mod app;
pub mod ask;
pub mod attention;
pub mod broadcast;
pub mod chat;
pub mod clan;
pub mod claude;
pub mod close;
pub mod codex;
pub mod control;
pub mod detect;
pub mod envoy;
pub mod finish;
pub mod health;
pub mod hotkey;
pub mod king_inbox;
pub mod ledger;
pub mod legacy;
pub mod linear;
pub mod logfile;
pub mod mcp;
pub mod model;
pub mod notify;
pub mod orca;
pub mod park;
pub mod paths;
pub mod persist;
pub mod playbook;
pub mod poller;
pub mod quota;
pub mod review;
pub mod spawn;
pub mod stale;
pub mod traffic;
pub mod ui;
pub mod user;
pub mod voice;
pub mod whip;
pub mod worktrees;

pub use app::StrongholdApp;

/// Window and application title.
pub const APP_NAME: &str = "Stronghold";

pub mod lorekeeper;
pub mod schedule;

// Inline until the correction core supplies inspector/mod.rs.
pub mod inspector {
    pub mod candidates;
    pub mod dossier;
    pub mod mcp;
    pub mod report;
    pub mod session;
    pub mod settings;
}
