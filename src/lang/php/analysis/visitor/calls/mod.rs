//! Hívások gyűjtése és kategorizálása.

mod builders;
mod chain;
mod closures;
#[cfg(test)]
mod closures_tests;
mod docs;
#[cfg(test)]
mod docs_tests;
mod dynamic;
mod elements;
mod helpers;
mod loops;
#[cfg(test)]
mod loops_tests;
mod narrow;
#[cfg(test)]
mod narrow_tests;
mod state;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod typing_tests;
mod vars;
mod walker;

use super::FileVisitor;
use crate::{
    lang::php::{analysis::AnalysisContext, framework::FrameworkDetector, parser::ParsedFile},
    model::FileGraphBuilder,
};
use helpers::Collector;
use mago_syntax::walker as ast_walker;
use state::{State, categorize};
use std::path::Path;

pub(crate) use crate::lang::php::printer::{lossy, strip_expr as strip};

/// A `calls` mezőt tölti.
#[derive(Debug, Default, Clone, Copy)]
pub struct CallsVisitor;

impl FileVisitor for CallsVisitor {
    fn visit(&self, p: &ParsedFile<'_>, ctx: &mut AnalysisContext, b: &mut FileGraphBuilder) {
        let mut detector = FrameworkDetector::new();
        let dir = Path::new(&ctx.path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let collector = Collector { parsed: p };
        let (resolver, imports, fn_imports) = collector.source_resolver();
        let mut state = State {
            resolver,
            imports,
            fn_imports,
            framework: detector.detect(dir),
            pest: crate::locate::rank::is_test_path(&ctx.path),
            ..State::default()
        };
        ast_walker::walk_program(&collector, p.program, &mut state);
        let calls = std::mem::take(&mut state.calls);
        // a ciklus-tények: csak amelyikben van iterációnként futó hívás vagy reláció-elérés
        for fact in std::mem::take(&mut state.loops) {
            let used =
                !fact.lazy.is_empty() || calls.iter().any(|call| call.in_loop && fact.holds(call));
            if used {
                b.loop_fact(fact);
            }
        }
        for mut call in calls {
            categorize(&mut call, &state);
            b.call(call);
        }
        // a closure-csomópontok és a befoglalótól vezető hivatkozás-éleik (a kategória már kész)
        for (method, meta) in std::mem::take(&mut state.closure_nodes) {
            b.method(method);
            b.closure_meta(meta);
        }
        for edge in std::mem::take(&mut state.closure_edges) {
            b.call(edge);
        }
    }
}

/// A fájl tulajdonság-hozzáféréseinek (`$x->mezo`, `$x?->mezo`) fogadó-típusa a hívás-bejáró típuskövetéséből (típusos
/// paraméter, promotált konstruktor-paraméter, típusos / `@var` property, `new X`, `foreach` elem): a hozzáférés kezdő
/// offsete → a feloldott osztálynév. A `field` / `--uses` mező-szkennere kéri (`property_sites`); az indexbe nem kerül.
pub(crate) fn receiver_types(p: &ParsedFile<'_>) -> std::collections::HashMap<u32, String> {
    let collector = Collector { parsed: p };
    let (resolver, imports, fn_imports) = collector.source_resolver();
    let mut state = State {
        resolver,
        imports,
        fn_imports,
        // enélkül a `note_property_receiver` semmit sem gyűjt
        property_receivers: Some(Default::default()),
        ..State::default()
    };
    ast_walker::walk_program(&collector, p.program, &mut state);
    state.property_receivers.unwrap_or_default()
}

impl Collector<'_, '_> {
    /// A hozzáférés fogadójának típusa a gyűjtőbe (ha kérték, és a típus ismert).
    fn note_property_receiver(
        &self,
        s: &mut State,
        at: u32,
        object: &mago_syntax::cst::Expression<'_>,
    ) {
        if s.property_receivers.is_none() {
            return;
        }
        let ty = self.set_receiver_type(s, object).or_else(|| {
            // `(new X)->mezo`
            matches!(
                strip(object),
                mago_syntax::cst::Expression::Instantiation(_)
            )
            .then(|| self.typed_expr(s, object))
            .flatten()
        });
        if let (Some(ty), Some(found)) = (ty, s.property_receivers.as_mut()) {
            found.insert(at, ty);
        }
    }
}
