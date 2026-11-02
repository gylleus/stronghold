//! Machine-wide, local-calendar-day usage. The worker owns all transcript and checkpoint IO.
//! See docs/daily-spend.md for identity, delta and backfill semantics.
pub mod pricing;
mod worker;
pub use worker::SpendWorker;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::claude::TokenCounts;
use crate::codex::RawTokenUsage;

const VERSION: u32 = 1;
const FILE_BUDGET: u64 = 4 * 1024 * 1024;
const PASS_BUDGET: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Day {
    pub tokens: TokenCounts,
    pub providers: BTreeMap<String, TokenCounts>,
    /// Provider/model, so identical model names from different providers remain distinct.
    pub models: BTreeMap<String, TokenCounts>,
    pub agents: BTreeMap<String, TokenCounts>,
    /// Subset of model cache writes with an explicitly reported Claude 1h TTL.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cache_write_1h: BTreeMap<String, u64>,
    /// New records only: old checkpoints cannot reconstruct session/model attribution.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agent_models: BTreeMap<String, BTreeMap<String, ModelUsage>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelUsage {
    pub tokens: TokenCounts,
    pub cache_write_1h: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub days: BTreeMap<String, Day>,
    pub names: BTreeMap<String, String>,
    pub scanning: bool,
    pub error: Option<String>,
    pub costs: BTreeMap<String, pricing::Costs>,
    pub all_time_cost: pricing::Costs,
}

impl Snapshot {
    /// Run on the spend worker before publishing, or when building synthetic fixtures.
    pub fn with_estimates(mut self) -> Self {
        self.costs = self
            .days
            .iter()
            .map(|(date, day)| (date.clone(), pricing::Costs::for_day(day)))
            .collect();
        self.all_time_cost = pricing::Costs::default();
        for costs in self.costs.values() {
            self.all_time_cost.add(costs);
        }
        self
    }
}

pub fn today() -> String {
    Timestamp::now()
        .to_zoned(TimeZone::system())
        .date()
        .to_string()
}

fn day_at(timestamp: &str, zone: &TimeZone) -> Option<String> {
    Some(
        timestamp
            .parse::<Timestamp>()
            .ok()?
            .to_zoned(zone.clone())
            .date()
            .to_string(),
    )
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Cursor {
    offset: u64,
    modified_ns: u128,
    session: String,
    model: String,
    started: Option<String>,
    last: RawTokenUsage,
}

#[derive(Serialize, Deserialize)]
struct Ledger {
    version: u32,
    days: BTreeMap<String, Day>,
    names: BTreeMap<String, String>,
    seen: BTreeSet<String>,
    files: BTreeMap<PathBuf, Cursor>,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            version: VERSION,
            days: BTreeMap::new(),
            names: BTreeMap::new(),
            seen: BTreeSet::new(),
            files: BTreeMap::new(),
        }
    }
}

impl Ledger {
    fn load(path: &Path) -> anyhow::Result<Self> {
        match File::open(path) {
            Ok(f) => {
                let ledger: Self = serde_json::from_reader(BufReader::new(f))?;
                anyhow::ensure!(
                    ledger.version == VERSION,
                    "unsupported spend ledger version"
                );
                Ok(ledger)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut writer = BufWriter::new(File::create(&tmp)?);
        serde_json::to_writer(&mut writer, self)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    fn snapshot(&self, scanning: bool, error: Option<String>) -> Snapshot {
        Snapshot {
            days: self.days.clone(),
            names: self.names.clone(),
            scanning,
            error,
            ..Default::default()
        }
        .with_estimates()
    }

    fn record(
        &mut self,
        id: String,
        day: String,
        provider: &str,
        model: &str,
        agent: String,
        usage: ModelUsage,
    ) {
        let tokens = usage.tokens;
        if tokens == TokenCounts::default() || !self.seen.insert(id) {
            return;
        }
        let day = self.days.entry(day).or_default();
        day.tokens.add(&tokens);
        day.providers
            .entry(provider.into())
            .or_default()
            .add(&tokens);
        let model = format!("{provider} / {model}");
        day.models.entry(model.clone()).or_default().add(&tokens);
        *day.cache_write_1h.entry(model.clone()).or_default() += usage.cache_write_1h;
        let attributed = day
            .agent_models
            .entry(agent.clone())
            .or_default()
            .entry(model)
            .or_default();
        attributed.tokens.add(&tokens);
        attributed.cache_write_1h += usage.cache_write_1h;
        day.agents.entry(agent).or_default().add(&tokens);
    }

    fn line(
        &mut self,
        cursor: &mut Cursor,
        path: &Path,
        provider: &str,
        line: &str,
        zone: &TimeZone,
    ) {
        if provider == "Claude" {
            let Some((id, model, tokens)) = crate::claude::usage::parse_usage(line) else {
                return;
            };
            #[derive(Deserialize)]
            struct Stamp {
                timestamp: String,
                #[serde(rename = "sessionId")]
                session: Option<String>,
                message: CacheMessage,
            }
            #[derive(Deserialize)]
            struct CacheMessage {
                usage: CacheUsage,
            }
            #[derive(Deserialize)]
            struct CacheUsage {
                #[serde(default)]
                cache_creation: Option<CacheCreation>,
            }
            #[derive(Default, Deserialize)]
            struct CacheCreation {
                #[serde(default)]
                ephemeral_1h_input_tokens: u64,
            }
            let Ok(v) = serde_json::from_str::<Stamp>(line) else {
                return;
            };
            let Some(day) = day_at(&v.timestamp, zone) else {
                return;
            };
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown");
            // Copies retain sessionId; subagents retain a separate identity within the session.
            let session = v.session.as_deref().unwrap_or(stem);
            let agent = if stem.starts_with("agent-") {
                format!("Claude:{session}/{stem}")
            } else {
                format!("Claude:{session}")
            };
            let usage = ModelUsage {
                tokens,
                cache_write_1h: v
                    .message
                    .usage
                    .cache_creation
                    .unwrap_or_default()
                    .ephemeral_1h_input_tokens
                    .min(tokens.cache_creation),
            };
            self.record(format!("claude:{id}"), day, provider, &model, agent, usage);
            return;
        }
        if !line.contains("\"token_count\"")
            && !line.contains("\"turn_context\"")
            && !line.contains("\"session_meta\"")
        {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let p = &v["payload"];
        match v["type"].as_str() {
            Some("session_meta") if cursor.session.is_empty() => {
                cursor.session = p["id"]
                    .as_str()
                    .or_else(|| p["session_id"].as_str())
                    .unwrap_or("unknown")
                    .into();
                cursor.started = p["timestamp"]
                    .as_str()
                    .or_else(|| v["timestamp"].as_str())
                    .map(str::to_owned);
            }
            Some("turn_context") => {
                if let Some(model) = p["model"].as_str() {
                    cursor.model = model.into();
                }
            }
            Some("event_msg") if p["type"] == "token_count" => {
                let Ok(raw) =
                    serde_json::from_value::<RawTokenUsage>(p["info"]["total_token_usage"].clone())
                else {
                    return;
                };
                let Some(timestamp) = v["timestamp"].as_str() else {
                    return;
                };
                let Some(day) = day_at(timestamp, zone) else {
                    return;
                };
                let tokens = delta(raw, cursor.last);
                cursor.last = raw;
                // Forks copy their parent's prefix. It establishes the baseline but is
                // credited by the original file, even if the fork is scanned first.
                if cursor
                    .started
                    .as_deref()
                    .and_then(|s| s.parse::<Timestamp>().ok())
                    .zip(timestamp.parse::<Timestamp>().ok())
                    .is_some_and(|(start, at)| at < start)
                {
                    return;
                }
                // Copied events preserve timestamp + cumulative counters. A content hash
                // deliberately excludes the new rollout/session id of a fork.
                let key = format!("{timestamp}:{}", serde_json::to_string(&raw).unwrap());
                let id = format!("codex:{:x}", Sha256::digest(key.as_bytes()));
                let model = if cursor.model.is_empty() {
                    "unknown"
                } else {
                    &cursor.model
                };
                let session = if cursor.session.is_empty() {
                    path.to_str().unwrap_or("unknown")
                } else {
                    &cursor.session
                };
                self.record(
                    id,
                    day,
                    provider,
                    model,
                    format!("Codex:{session}"),
                    ModelUsage {
                        tokens,
                        ..Default::default()
                    },
                );
            }
            _ => {}
        }
    }

    /// One bounded chunk, with offsets only advanced past complete lines. Rewrites
    /// replay from zero; global record identities preserve already credited history.
    fn read(
        &mut self,
        path: &Path,
        provider: &str,
        zone: &TimeZone,
    ) -> std::io::Result<(u64, bool)> {
        // Most transcripts are finished. Poll their metadata without opening them.
        let meta = fs::metadata(path)?;
        let modified_ns = meta
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut cursor = self.files.get(path).cloned().unwrap_or_default();
        if meta.len() < cursor.offset
            || (meta.len() == cursor.offset && modified_ns != cursor.modified_ns)
        {
            cursor = Cursor::default();
        }
        if cursor.offset == meta.len() {
            return Ok((0, false));
        }
        let start = cursor.offset;
        let mut reader = BufReader::new(File::open(path)?);
        reader.seek(SeekFrom::Start(start))?;
        let mut line = Vec::new();
        let mut partial = false;
        while cursor.offset - start < FILE_BUDGET {
            line.clear();
            let n = reader.read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            if line.last() != Some(&b'\n') {
                partial = true;
                break;
            }
            if let Ok(line) = std::str::from_utf8(&line) {
                self.line(&mut cursor, path, provider, line, zone);
            }
            cursor.offset += n as u64;
        }
        cursor.modified_ns = modified_ns;
        let more = cursor.offset < meta.len() && !partial;
        let read = cursor.offset - start;
        self.files.insert(path.into(), cursor);
        Ok((read, more))
    }
}

/// Difference raw inclusive counters *before* splitting cached input. Reasoning is
/// already included in output. A decrease starts a fresh counter epoch.
fn delta(now: RawTokenUsage, previous: RawTokenUsage) -> TokenCounts {
    let previous =
        if now.input_tokens < previous.input_tokens || now.output_tokens < previous.output_tokens {
            RawTokenUsage::default()
        } else {
            previous
        };
    RawTokenUsage {
        input_tokens: now.input_tokens.saturating_sub(previous.input_tokens),
        cached_input_tokens: now
            .cached_input_tokens
            .saturating_sub(previous.cached_input_tokens),
        cache_write_input_tokens: now
            .cache_write_input_tokens
            .saturating_sub(previous.cache_write_input_tokens),
        output_tokens: now.output_tokens.saturating_sub(previous.output_tokens),
        ..Default::default()
    }
    .counts()
}

fn discover(root: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            discover(&entry.path(), out)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|s| s == "jsonl") {
            out.push(entry.path());
        }
    }
    Ok(())
}
