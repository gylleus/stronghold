//! Wrapper around the `orca` CLI: spawns `orca … --json` and parses the typed results.

pub mod accounts;
mod activity;
pub use activity::CodexActivity;
pub mod automations;
pub mod cards;
pub mod client;
pub mod commands;
pub mod gates;
pub mod processes;
pub mod quick_commands;
pub mod review;
pub mod spawn;
pub mod types;

pub use accounts::{AccountList, ProviderRateLimit, RateWindow};
pub use client::{ApiError, OrcaClient, OrcaError};
pub use types::*;
