//! PHP-closure és nyíl-függvény csomópontok: minden `function () {}` / `fn () =>` saját `Method`-bejegyzést kap
//! (`{closure@<sor>}`), a hívásai a saját nevén állnak, a befoglaló hívótól egy `closure` hivatkozás-él vezet hozzá.

use super::helpers::Collector;
use super::state::State;
use crate::lang::php::printer::{lossy, strip_expr as strip};
use crate::model::{ClosureMeta, Method};
use mago_span::HasSpan;
use mago_syntax::cst::*;

/// A closure alakja (a node-típusoktól függetlenül).
pub(super) struct Shape<'p, 'a> {
    pub(super) arrow: bool,
    pub(super) is_static: bool,
    pub(super) params: &'p FunctionLikeParameterList<'a>,
    pub(super) ret: &'p Option<FunctionLikeReturnTypeHint<'a>>,
    pub(super) uses: Vec<String>,
}

/// A Pest-függvény szerepe: `test` / `it` = futtatható teszt, `describe` = tároló, a `before*` / `after*` = segéd.
fn pest_role(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "test" | "it" => Some("test"),
        "describe" => Some("container"),
        "beforeeach" | "aftereach" | "beforeall" | "afterall" => Some("helper"),
        _ => None,
    }
}

/// Az első argumentum szövege, ha rövid string-literál vagy `X::class` (a címkébe kerül).
fn literal_arg(text: &str) -> bool {
    text.len() <= 48
        && !text.contains('\n')
        && (text.starts_with(&['\u{27}', '\u{22}'][..]) || text.ends_with("::class"))
}

impl Collector<'_, '_> {
    /// A hívás closure-argumentumainak címkéje (`factory(AppointmentService::class)`, `test('cancellation')`): a
    /// closure kezdő offsete alapján a belépéskor kerül a csomópontra. Closure-argumentum nélkül nem csinál semmit.
    pub(super) fn note_closure_args(
        &self,
        s: &mut State,
        callee: &str,
        bare: bool,
        list: &ArgumentList<'_>,
    ) {
        let values: Vec<&Expression<'_>> = list
            .arguments
            .iter()
            .map(|a| match a {
                Argument::Positional(x) => x.value,
                Argument::Named(x) => x.value,
            })
            .collect();
        let starts: Vec<u32> = values
            .iter()
            .filter_map(|e| match strip(e) {
                Expression::Closure(c) => Some(c.span().start.offset),
                Expression::ArrowFunction(f) => Some(f.span().start.offset),
                _ => None,
            })
            .collect();
        if starts.is_empty() {
            return;
        }
        let first = values
            .first()
            .map(|e| self.parsed.text(e.span()))
            .filter(|text| literal_arg(text));
        let role = if bare && s.pest {
            pest_role(callee)
        } else {
            None
        };
        let label = match &first {
            Some(arg) => format!("{callee}({arg})"),
            None => callee.to_owned(),
        };
        for start in starts {
            s.closure_labels.insert(start, (label.clone(), role));
        }
    }

    /// Belépés egy closure-be: a csomópont (`Method` + többletadat) felvétele, a befoglalótól vezető él, és a hívó
    /// átvált a closure nevére (a törzs hívásai az övéi).
    pub(super) fn enter_closure_node(
        &self,
        s: &mut State,
        node: &impl HasSpan,
        shape: Shape<'_, '_>,
    ) {
        let start = node.span().start.offset;
        let (line, end_line) = self.parsed.lines_of(node);
        let enclosing = s.caller.clone().unwrap_or_else(|| "__top__".to_owned());
        let prefix = if enclosing == "__top__" {
            String::new()
        } else {
            format!("{enclosing}.")
        };
        let base = format!("{prefix}{{closure@{line}}}");
        let count = {
            let seen = s.closure_counts.entry(base.clone()).or_insert(0);
            *seen += 1;
            *seen
        };
        // azonos soron a másodiktól: `{closure@14:2}` (oszlop-sorrend = bejárási sorrend)
        let name = if count > 1 {
            format!("{prefix}{{closure@{line}:{count}}}")
        } else {
            base
        };
        let (label, role) = match s.closure_labels.remove(&start) {
            Some((label, role)) => (Some(label), role),
            None => (None, None),
        };
        let method = Method {
            container: s.container.clone(),
            name: name.clone(),
            line,
            end_line: Some(end_line),
            visibility: None,
            is_static: shape.is_static,
            is_abstract: false,
            kind: Some(
                if role == Some("test") {
                    "test"
                } else {
                    "closure"
                }
                .to_owned(),
            ),
            params: shape
                .params
                .parameters
                .iter()
                .map(|p| super::super::structure::param(self.parsed, p))
                .collect(),
            return_type: shape
                .ret
                .as_ref()
                .map(|r| super::super::structure::hint_text(self.parsed, &r.hint)),
            doc_types: None,
            doc: None,
            body: None,
        };
        // a hivatkozás-él: ott áll a befoglaló hívó, ahol a closure le van írva (nem hívás, `(ref)`)
        let namespace = s.resolver.namespace().unwrap_or("").to_owned();
        self.push(s, node, "closure", name.clone());
        if let Some(mut edge) = s.calls.pop() {
            edge.handler = Some(true);
            // ciklus-keret (`each`, `array_map`, sor-callback) törzse: a closure ciklus-csomópont, a hivatkozás-él is
            // ciklusban van (a `loop_guess` a ciklus-tényből jön); egyéb closure: nem ciklus
            let end = node.span().end.offset;
            edge.in_loop = s
                .loop_frames
                .iter()
                .any(|frame| start <= frame.body.0 && frame.body.1 <= end);
            edge.category = "internal_helper".into();
            edge.resolved = Some(crate::index::symbol_key(
                &namespace,
                s.container.as_deref(),
                &name,
            ));
            s.closure_edges.push(edge);
        }
        let meta = ClosureMeta {
            container: s.container.clone(),
            name: name.clone(),
            enclosing,
            column: self.parsed.column_of(start),
            arrow: shape.arrow,
            uses: shape.uses,
            label,
            role: role.map(str::to_owned),
        };
        s.closure_nodes.push((method, meta));
        let saved = s.caller.replace(name);
        s.closure_frames.push(saved);
    }

    /// Kilépés a closure-ből: a belépés előtti hívó visszajön.
    pub(super) fn leave_closure_node(&self, s: &mut State) {
        if let Some(saved) = s.closure_frames.pop() {
            s.caller = saved;
        }
    }

    /// A `use (...)` változói (`$a`, `&$b`).
    pub(super) fn closure_uses(c: &Closure<'_>) -> Vec<String> {
        c.use_clause
            .as_ref()
            .map(|u| {
                u.variables
                    .iter()
                    .map(|v| {
                        format!(
                            "{}{}",
                            if v.ampersand.is_some() { "&" } else { "" },
                            lossy(v.variable.name)
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}
