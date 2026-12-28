//! Projekt-szintű fordított hívó-index és típus-hierarchia (a tárolásuk: `crate::graph::ProjectGraph`).

mod anchor;
mod forms;
mod hierarchy;
mod probable;
mod query;
mod returns;
#[cfg(test)]
mod tests_depth;
#[cfg(test)]
mod tests_forms;
mod uncertain;
mod wiring;

pub(crate) use hierarchy::{TypeHierarchy, ViaMatcher};
// a projekt-profil (`crate::profile`) a típusnevek és hívás-célok összevetéséhez
pub(crate) use anchor::{DefinitionCallers, plain_name};
pub(crate) use forms::DefShapes;
pub(crate) use hierarchy::normalize as normalize_type;
pub(crate) use hierarchy::{same_type, split_target};
pub(crate) use probable::is_common;
pub(crate) use query::CallerIndex;
pub use query::CallerRow;
pub(crate) use query::Uncertain;
pub(crate) use query::symbol_key;
pub(crate) use returns::ReturnTable;
pub(crate) use uncertain::{UNKNOWN_RECEIVER, pattern_name, target_matches, uncertain_match};
pub(crate) use wiring::{Link, LinkKind, Listener, PhpWiring, provider_label};
