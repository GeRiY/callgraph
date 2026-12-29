//! A JSON-séma serde-structokként, a `golden/ref.jsonl` `graph` objektumával 1:1.

mod attribute;
mod builder;
mod call;
mod closure;
mod comment;
mod constant;
mod container;
mod control_flow;
mod facts;
mod facts;
mod file_graph;
mod flow;
mod flow;
mod generics;
mod loops;
mod method;
mod parse_error;
mod property;
mod string_lit;
mod write;

pub use attribute::{
    AttrArg, AttrSite, Attribute, ParamAttrs, compact as compact_attributes, is_test_attribute,
};
pub use builder::FileGraphBuilder;
pub use call::{
    AUTH_USER_ROOT, Call, CallForm, DYNAMIC_CALL, DYNAMIC_KIND, KNOWN_CATEGORIES,
    category_language, category_rank,
};
pub use closure::{CLOSURE_MARK, ClosureMeta, is_closure_name, short_closure_name, within_caller};
pub use comment::Comment;
pub use constant::Constant;
pub use container::Container;
pub use control_flow::{Branch, ControlFlow};
pub use facts::{FrameworkFacts, RenderFact, SharedFact};
pub use file_graph::{FileGraph, Imports};
pub use flow::{FlowFact, FlowSource};
pub use flow::{FlowFact, FlowSource};
pub use generics::{GenericMeta, TemplateReturn};
pub use loops::{LazyRead, LoopFact, loop_guess};
pub use method::Method;
pub use parse_error::{MAX_PARSE_ERRORS, ParseError};
pub use property::Property;
pub use string_lit::StringLit;
pub use write::Write;
