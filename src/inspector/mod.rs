//! Stronghold-local Inspector corrections.

pub mod candidates;
pub mod coordinators;
pub mod corrections;
pub mod dossier;
pub mod mcp;
pub mod prs;
pub mod report;
pub mod session;
pub mod settings;

pub use corrections::{Action, Agent, Correction, Corrections, FixRequest, Mode};
