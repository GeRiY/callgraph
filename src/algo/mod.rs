//! Projekt-szintű gráf-algoritmusok alapja: az előre-irányú hívásgráf (`graph`) és a belépési pontok (`entry`).
//! A hívásgráf lustán épül (`ProjectGraph::call_graph`); fogyasztói: `trace --effects` (`effects`), később
//! `trace --to`, PageRank, nem használt kód.
#![allow(dead_code)] // amíg a fogyasztó fázisok (P1+) be nem kötik

pub(crate) mod arch;
pub(crate) mod centrality;
pub(crate) mod cluster;
pub(crate) mod connect;
pub(crate) mod context;
pub(crate) mod dominators;
pub(crate) mod effects;
mod entry;
#[cfg(test)]
mod fixtures;
mod graph;
pub(crate) mod path;
pub(crate) mod project;
pub(crate) mod risks;
#[cfg(test)]
mod tests;
pub(crate) mod unused;

#[allow(unused_imports)] // a fogyasztó fázisok (P1+) használják
pub(crate) use entry::{EntryKind, entry_kinds};
#[allow(unused_imports)]
pub(crate) use graph::{
    CallGraph, Certainty, Edge, FLAG_ATTR_TEST, FLAG_SYNTHETIC, FLAG_TEST, Node, NodeId, NodeKind,
    category_name, is_config_read,
};
