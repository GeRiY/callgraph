//! callgraph: forráskód-elemző, ami fájlonként egy JSON-gráfot (JSONL sort) állít elő.
//! Az architektúra: `ARCHITECTURE.md`.

pub mod algo;
pub mod analysis;
pub mod cli;
pub mod cochange;
pub mod core;
pub mod error;
pub mod field;
pub mod generate;
pub mod graph;
pub mod hook;
pub mod i18n;
pub mod impact;
pub mod index;
pub mod io;
pub mod lang;
pub mod locate;
pub mod mcp;
pub mod model;
pub mod modify;
pub mod next;
pub mod notes;
pub mod packages;
pub mod profile;
pub mod project;
pub mod query;
pub mod rename;
pub mod setup;
pub mod skill;
pub mod stats;
pub(crate) mod telemetry;
pub mod timing;
pub mod update;
pub mod uses;
