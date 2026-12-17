//! One destination rule for dwarf names in attention surfaces.
use crate::{
    graveyard::watch::Plot,
    model::{ClanSnapshot, NodeId},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Destination {
    Live(NodeId),
    Grave(String),
    Missing,
}

pub fn destination(snapshot: Option<&ClanSnapshot>, plot: &Plot, target: &str) -> Destination {
    if target == "role:envoy" {
        if let Some(node) = snapshot
            .into_iter()
            .flat_map(|s| &s.nodes)
            .find(|n| n.live && n.kind == crate::model::NodeKind::Envoy)
        {
            return Destination::Live(node.id.clone());
        }
        return destination(snapshot, plot, "Envoy");
    }
    if let Some(node) = snapshot.into_iter().flat_map(|s| &s.nodes).find(|n| {
        n.live
            && (n.id.as_str() == target
                || n.terminal_handle.as_deref() == Some(target)
                || n.label == target)
    }) {
        return Destination::Live(node.id.clone());
    }
    plot.graves
        .iter()
        .filter(|g| {
            !g.entry.forgotten
                && (g.entry.node_id == target
                    || g.entry.node_id == format!("term:{target}")
                    || g.entry.label == target
                    || g.entry.name.as_deref() == Some(target))
        })
        .max_by_key(|g| g.entry.died_at_ms)
        .map_or(Destination::Missing, |g| {
            Destination::Grave(g.entry.ghost_id.clone())
        })
}

/// Where a Board card's owner leads: the live dwarf at its terminal, else the live dwarf with its
/// name (a raised or summoned dwarf has a new terminal), else its Graveyard entry.
pub fn owner_destination(
    snapshot: Option<&ClanSnapshot>,
    plot: &Plot,
    name: &str,
    terminal: Option<&str>,
) -> Destination {
    let by_terminal = terminal.map(|t| destination(snapshot, plot, t));
    if let Some(live @ Destination::Live(_)) = by_terminal {
        return live;
    }
    match (by_terminal, destination(snapshot, plot, name)) {
        (_, live @ Destination::Live(_)) => live,
        (Some(grave @ Destination::Grave(_)), _) => grave,
        (_, by_name) => by_name,
    }
}
