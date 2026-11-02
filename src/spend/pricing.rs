//! Offline API-equivalent estimates, computed before snapshots reach the UI.
use std::collections::{BTreeMap, BTreeSet};

use super::Day;
use crate::claude::TokenCounts;

pub const PRICE_DATE: &str = "2026-11-02";
pub const EXPLANATION: &str = "Estimate at API list prices (USD), not an invoice or subscription charge. Standard short-context rates; excludes tools, discounts and service-tier surcharges. Older Claude cache writes use 5m rates; Codex writes use 30m rates. Session usage without model attribution remains unpriced.";

struct Price {
    model: &'static str,
    // USD per million tokens: input, output, cache read, short write, long write.
    rates: [f64; 5],
}

// Checked 2026-11-02: standard API list prices, short context, no batch/fast discounts.
// https://platform.claude.com/docs/en/about-claude/pricing (writes: 5m / 1h)
// https://developers.openai.com/api/docs/pricing (writes: 30m / 12h)
// Exact model IDs only (plus dated snapshots); never guess rates from a family prefix.
// Haiku 5.5 uses its <=100K prompt tier; historical aggregates cannot recover tiers.
const PRICES: &[Price] = &[
    Price {
        model: "Claude / claude-fable-5",
        rates: [10.0, 50.0, 1.0, 12.5, 20.0],
    },
    Price {
        model: "Claude / claude-fable-5-1",
        rates: [10.0, 50.0, 0.25, 12.5, 20.0],
    },
    Price {
        model: "Claude / claude-haiku-4-5",
        rates: [1.0, 5.0, 0.1, 1.25, 2.0],
    },
    Price {
        model: "Claude / claude-haiku-5-5",
        rates: [0.1, 0.5, 0.01, 0.125, 0.2],
    },
    Price {
        model: "Claude / claude-opus-4-6",
        rates: [5.0, 25.0, 0.5, 6.25, 10.0],
    },
    Price {
        model: "Claude / claude-opus-4-8",
        rates: [5.0, 25.0, 0.5, 6.25, 10.0],
    },
    Price {
        model: "Claude / claude-opus-5",
        rates: [5.0, 25.0, 0.5, 6.25, 10.0],
    },
    Price {
        model: "Claude / claude-opus-5-5",
        rates: [4.0, 20.0, 0.2, 5.0, 8.0],
    },
    Price {
        model: "Claude / claude-sonnet-5",
        rates: [2.0, 10.0, 0.2, 2.5, 4.0],
    },
    Price {
        model: "Claude / claude-sonnet-5-5",
        rates: [2.0, 10.0, 0.1, 2.5, 4.0],
    },
    Price {
        model: "Codex / gpt-5.6-sol",
        rates: [4.0, 20.0, 0.4, 5.0, 10.0],
    },
    Price {
        model: "Codex / gpt-6-astra",
        rates: [10.0, 50.0, 1.0, 12.5, 25.0],
    },
    Price {
        model: "Codex / gpt-6.1-sol",
        rates: [2.0, 10.0, 0.1, 2.5, 5.0],
    },
    Price {
        model: "Codex / gpt-6.1-terra",
        rates: [1.0, 5.0, 0.05, 1.25, 2.5],
    },
];

fn price(model: &str) -> Option<&'static Price> {
    PRICES.iter().find(|p| {
        model == p.model
            || model.strip_prefix(p.model).is_some_and(|suffix| {
                let date = suffix.strip_prefix('-').unwrap_or("");
                (date.len() == 8 && date.bytes().all(|c| c.is_ascii_digit()))
                    || (date.len() == 10
                        && date.bytes().enumerate().all(|(i, c)| {
                            if i == 4 || i == 7 {
                                c == b'-'
                            } else {
                                c.is_ascii_digit()
                            }
                        }))
            })
    })
}

#[derive(Debug, Clone, Default)]
pub struct Estimate {
    pub usd: f64,
    pub unpriced_models: BTreeSet<String>,
    /// Legacy session tokens have no model attribution, distinct from an unknown model.
    pub unattributed_tokens: u64,
}

impl Estimate {
    pub fn model(model: &str, tokens: &TokenCounts, write_1h: u64) -> Self {
        if tokens.total() == 0 {
            return Self::default();
        }
        let Some(price) = price(model) else {
            return Self {
                unpriced_models: [model.into()].into(),
                ..Self::default()
            };
        };
        let long = write_1h.min(tokens.cache_creation);
        let counts = [
            tokens.input,
            tokens.output,
            tokens.cache_read,
            tokens.cache_creation - long,
            long,
        ];
        Self {
            usd: counts
                .into_iter()
                .zip(price.rates)
                .map(|(n, rate)| n as f64 * rate / 1_000_000.0)
                .sum(),
            ..Self::default()
        }
    }

    fn add(&mut self, other: &Self) {
        self.usd += other.usd;
        self.unpriced_models
            .extend(other.unpriced_models.iter().cloned());
        self.unattributed_tokens += other.unattributed_tokens;
    }

    pub fn label(&self) -> String {
        let mut label = if self.usd > 0.0 && self.usd < 0.005 {
            "≈ < $0.01".into()
        } else {
            format!("≈ ${:.2}", self.usd)
        };
        let n = self.unpriced_models.len();
        if n > 0 {
            label.push_str(&format!(
                " + {n} unpriced model{}",
                if n == 1 { "" } else { "s" }
            ));
        }
        if self.unattributed_tokens > 0 {
            label.push_str(" + unpriced history");
        }
        label
    }

    pub fn detail(&self) -> String {
        let mut text = format!("{EXPLANATION}\nPrices checked {PRICE_DATE}.");
        if !self.unpriced_models.is_empty() {
            text.push_str(&format!(
                "\nUnpriced: {}",
                self.unpriced_models
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if self.unattributed_tokens > 0 {
            text.push_str(&format!(
                "\n{} tokens without model attribution.",
                self.unattributed_tokens
            ));
        }
        text
    }
}

#[derive(Debug, Clone, Default)]
pub struct Costs {
    pub total: Estimate,
    pub models: BTreeMap<String, Estimate>,
    pub agents: BTreeMap<String, Estimate>,
}

impl Costs {
    pub(super) fn for_day(day: &Day) -> Self {
        let mut costs = Self::default();
        let mut attributed = 0;
        for (model, tokens) in &day.models {
            let estimate = Estimate::model(
                model,
                tokens,
                day.cache_write_1h.get(model).copied().unwrap_or(0),
            );
            costs.total.add(&estimate);
            costs.models.insert(model.clone(), estimate);
            attributed += tokens.total();
        }
        costs.total.unattributed_tokens = day.tokens.total().saturating_sub(attributed);
        for (agent, tokens) in &day.agents {
            let mut estimate = Estimate::default();
            let mut attributed = 0;
            if let Some(models) = day.agent_models.get(agent) {
                for (model, usage) in models {
                    estimate.add(&Estimate::model(model, &usage.tokens, usage.cache_write_1h));
                    attributed += usage.tokens.total();
                }
            }
            estimate.unattributed_tokens = tokens.total().saturating_sub(attributed);
            costs.agents.insert(agent.clone(), estimate);
        }
        costs
    }

    pub(super) fn add(&mut self, other: &Self) {
        self.total.add(&other.total);
        for (target, source) in [
            (&mut self.models, &other.models),
            (&mut self.agents, &other.agents),
        ] {
            for (id, estimate) in source {
                target.entry(id.clone()).or_default().add(estimate);
            }
        }
    }
}
