//! Projekt-szintű gráf-algoritmusok alapja: az előre-irányú hívásgráf (`graph`) és a belépési pontok (`entry`).
//! A hívásgráf lustán épül (`ProjectGraph::call_graph`), és a jelenlegi parancsok nem használják — a későbbi
//! fázisok (`trace --effects`, `trace --to`, PageRank, nem használt kód) épülnek rá.
#![allow(dead_code)] // amíg a fogyasztó fázisok (P1+) be nem kötik

mod entry;
mod graph;
#[cfg(test)]
mod tests;

#[allow(unused_imports)] // a fogyasztó fázisok (P1+) használják
pub(crate) use entry::{EntryKind, entry_kinds};
#[allow(unused_imports)]
pub(crate) use graph::{CallGraph, Certainty, Edge, Node, NodeId, NodeKind, category_name};
