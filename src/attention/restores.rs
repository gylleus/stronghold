//! Restore overrides by report id; archiving itself is derived, never stored.

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};

use super::needs::{ArchiveReason, Reporter, archive_reason};
use crate::agent_reports::Report;

/// Not in `agent-reports.json`: older `stronghold mcp` processes rewrite it and drop unknown
/// fields.
pub const FILE: &str = "report-restores.json";

/// Report id → when the user restored it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restores(BTreeMap<String, i64>);

impl Restores {
    /// [`archive_reason`], unless the user restored this report.
    pub fn archive_reason(
        &self,
        report: &Report,
        reporter: Reporter,
        now: i64,
    ) -> Option<ArchiveReason> {
        if self.is_restored(&report.id) {
            None
        } else {
            archive_reason(report, reporter, now)
        }
    }

    pub fn is_restored(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    /// Restores `id` and saves to `path`, dropping ids no `pending` report has.
    pub(super) fn restore(
        &mut self,
        path: &Path,
        id: &str,
        now: i64,
        pending: impl Fn(&str) -> bool,
    ) -> io::Result<()> {
        let mut next = self.clone();
        next.0.retain(|id, _| pending(id));
        next.0.insert(id.to_owned(), now);
        crate::envoy::inbox::save(path, &next)?;
        *self = next;
        Ok(())
    }
}
