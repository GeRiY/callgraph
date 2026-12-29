//! A builder-closure-ök paramétere: a `when` / `where` / `whereHas` / `with([..])` closure-je és a lokális scope első
//! paramétere egy lekérdezés-építő. Nem típust kap, hanem késleltetett láncot (`App\Models\User::{}>when`), amelyet az
//! index old fel: ha a lánc vége nem bizonyítottan építő, nincs él. A `{}` szem „ugyanaz az építő”, a `{rel}` a
//! reláció modelljének építője.

use super::{helpers::Collector, state::State};
use crate::lang::php::analysis::type_tracker::TypeTracker;
use crate::lang::php::eloquent::{FETCHERS, TYPE_CHANGING, builder_link};
use crate::lang::php::printer::{lossy, strip_expr as strip};
use mago_span::HasSpan;
use mago_syntax::cst::*;

/// Ugyanazt az építőt kapó closure-ök: minden closure-argumentum.
const ALL_ARGUMENTS: &[&str] = &["when", "unless"];
/// Ugyanazt az építőt kapó closure-ök: csak az első argumentum (a `where('a', fn)` egy al-lekérdezés).
const FIRST_ARGUMENT: &[&str] = &[
    "tap",
    "where",
    "orwhere",
    "wherenot",
    "orwherenot",
    "wherenested",
];
/// `(reláció-név, closure)`: a closure a reláció modelljének építőjét kapja.
const RELATION_NAMED: &[&str] = &[
    "wherehas",
    "orwherehas",
    "wheredoesnthave",
    "orwheredoesnthave",
    "withwherehas",
    "with",
];
/// Az Eloquent / lekérdezés-építő `where…` / `orderBy…` kezdetű saját metódusai.
const VENDOR_PREFIXED: &[&str] = &[
    "orderby",
    "orderbydesc",
    "orderbyraw",
    "orwhere",
    "orwherebetween",
    "orwherecolumn",
    "orwheredoesnthave",
    "orwhereexists",
    "orwherehas",
    "orwherein",
    "orwherenot",
    "orwherenotin",
    "orwherenotnull",
    "orwherenull",
    "orwhereraw",
    "orwhererelation",
    "where",
    "whereall",
    "whereany",
    "wherebelongsto",
    "wherebetween",
    "wherebetweencolumns",
    "wherecolumn",
    "wheredate",
    "whereday",
    "wheredoesnthave",
    "whereexists",
    "wherefulltext",
    "wherehas",
    "wherehasmorph",
    "wherein",
    "whereintegerinraw",
    "wherejsoncontains",
    "wherekey",
    "wherekeynot",
    "wherelike",
    "wheremonth",
    "wheremorphedto",
    "wherenested",
    "wherenone",
    "wherenot",
    "wherenotbetween",
    "wherenotexists",
    "wherenotin",
    "wherenotnull",
    "wherenull",
    "whereraw",
    "whererelation",
    "wheretime",
    "whereyear",
];
/// `['reláció' => closure]` tömböt váró metódusok.
const RELATION_ARRAYS: &[&str] = &["with", "withcount", "load"];

fn is_eloquent_builder(class: &str) -> bool {
    matches!(
        class.trim_start_matches('\\'),
        "Illuminate\\Database\\Eloquent\\Builder"
            | "Illuminate\\Contracts\\Database\\Eloquent\\Builder"
    )
}

fn value<'a, 'b>(argument: &'a Argument<'b>) -> &'a Expression<'b> {
    match argument {
        Argument::Positional(x) => x.value,
        Argument::Named(x) => x.value,
    }
}

/// A lánc egy `{…}` szemmel; a változatlan építő jelölése nem ismétlődik.
fn extend(chain: &str, relation: &str) -> String {
    if relation.is_empty() && (chain.ends_with(">{}") || chain.ends_with("::{}")) {
        return chain.to_owned();
    }
    format!("{chain}>{{{relation}}}")
}

/// Egy literál reláció-név (`'posts'`, `'posts.comments'`, `'posts as recent'`) láncszemekként.
fn relation_chain_of(base: &str, e: &Expression<'_>) -> Option<String> {
    let Expression::Literal(Literal::String(literal)) = strip(e) else {
        return None;
    };
    let text = literal.value.map(lossy)?;
    let name = text.split([' ', ':']).next().unwrap_or_default();
    let mut chain = base.to_owned();
    for segment in name.split('.') {
        if segment.is_empty() || !segment.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        chain = extend(&chain, segment);
    }
    Some(chain)
}

impl Collector<'_, '_> {
    /// A változó natív `Builder` típusú, és a láncából a modell is tudható.
    pub(super) fn hinted_builder(&self, s: &State, e: &Expression<'_>) -> bool {
        let Expression::Variable(Variable::Direct(v)) = strip(e) else {
            return false;
        };
        s.return_vars.contains_key(&lossy(v.name))
            && self
                .set_receiver_type(s, e)
                .is_some_and(|ty| is_eloquent_builder(&ty))
    }

    /// `Builder`-hintelt, ismert modellű változón nem beépített nevű hívás (scope?): a lánc dönt, nem a hint.
    pub(super) fn hinted_builder_scope(&self, s: &State, e: &Expression<'_>, method: &str) -> bool {
        let lower = method.to_ascii_lowercase();
        // a `where…` / `orderBy…` előtag csak a vendor neveknél beépített: a `whereRole` lehet scope
        let prefixed = ["where", "orwhere", "orderby"]
            .iter()
            .any(|prefix| lower.starts_with(prefix));
        let builtin = if prefixed {
            VENDOR_PREFIXED.contains(&lower.as_str())
        } else {
            builder_link(&lower)
        };
        !builtin
            && !FETCHERS.contains(&lower.as_str())
            && !TYPE_CHANGING.contains(&lower.as_str())
            && self.hinted_builder(s, e)
    }

    /// Annak a láncnak a kezdete, amelyből az `object` építője származik.
    fn builder_base(&self, s: &State, object: &Expression<'_>) -> Option<String> {
        match strip(object) {
            Expression::Variable(Variable::Direct(v)) if v.name == b"$this" => {
                s.container.as_ref()?;
                Some(format!("{}::{{}}", s.resolver.resolve_class("self")))
            }
            Expression::Variable(Variable::Direct(v)) => s
                .return_vars
                .get(&lossy(v.name))
                .cloned()
                .or_else(|| self.typed_base(s, object)),
            Expression::Call(_) => self.chain_ref(s, object),
            _ => self.typed_base(s, object),
        }
    }

    fn typed_base(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        let ty = self.set_receiver_type(s, e)?;
        (!is_eloquent_builder(&ty)).then(|| format!("{}::{{}}", ty.trim_start_matches('\\')))
    }

    /// `$x->when(.., fn ($q) => ..)`: a closure-argumentumok építő-láncának feljegyzése a belépésig; `object` a
    /// metódushívás fogadója, statikus hívásnál `class` a feloldott osztály.
    pub(super) fn note_builder_closures(
        &self,
        s: &mut State,
        object: Option<&Expression<'_>>,
        class: Option<&str>,
        method: &str,
        list: &ArgumentList<'_>,
    ) {
        let lower = method.to_ascii_lowercase();
        let name = lower.as_str();
        let all = ALL_ARGUMENTS.contains(&name);
        let first = FIRST_ARGUMENT.contains(&name);
        let named = RELATION_NAMED.contains(&name);
        let arrays = RELATION_ARRAYS.contains(&name);
        if !(all || first || named || arrays) {
            return;
        }
        // closure nélküli hívásnál nem építünk láncot
        if !list.arguments.iter().any(|a| {
            matches!(
                strip(value(a)),
                Expression::Closure(_)
                    | Expression::ArrowFunction(_)
                    | Expression::Array(_)
                    | Expression::LegacyArray(_)
            )
        }) {
            return;
        }
        let base = match (object, class) {
            (Some(object), _) => self.builder_base(s, object),
            (None, Some(class)) => Some(format!("{}::{{}}", class.trim_start_matches('\\'))),
            _ => None,
        };
        let Some(base) = base else {
            return;
        };
        let arguments: Vec<&Expression<'_>> = list.arguments.iter().map(value).collect();
        if all || first {
            let same = extend(&base, "");
            let taken = if all { arguments.len() } else { 1 };
            for argument in arguments.iter().take(taken) {
                self.note_param(s, argument, &same);
            }
        }
        if named
            && let Some(relation) = arguments.first()
            && let Some(chain) = relation_chain_of(&base, relation)
        {
            for argument in arguments.iter().skip(1) {
                self.note_param(s, argument, &chain);
            }
        }
        if arrays {
            for argument in &arguments {
                let elements: Vec<&ArrayElement<'_>> = match strip(argument) {
                    Expression::Array(a) => a.elements.iter().collect(),
                    Expression::LegacyArray(a) => a.elements.iter().collect(),
                    _ => continue,
                };
                for element in elements {
                    if let ArrayElement::KeyValue(pair) = element
                        && let Some(chain) = relation_chain_of(&base, pair.key)
                    {
                        self.note_param(s, pair.value, &chain);
                    }
                }
            }
        }
    }

    fn note_param(&self, s: &mut State, e: &Expression<'_>, chain: &str) {
        if matches!(
            strip(e),
            Expression::Closure(_) | Expression::ArrowFunction(_)
        ) {
            s.builder_params
                .insert(strip(e).span().start.offset, chain.to_owned());
        }
    }

    /// Az első paraméter (hint nélküli, vagy `Builder`) a láncot kapja.
    fn set_builder_param(
        &self,
        s: &mut State,
        params: &FunctionLikeParameterList<'_>,
        chain: String,
    ) {
        let Some(first) = params.parameters.iter().next() else {
            return;
        };
        let name = lossy(first.variable.name);
        let fits = first.hint.is_none()
            || s.tracker
                .type_of(&name)
                .is_some_and(|ty| is_eloquent_builder(&ty));
        if fits {
            s.return_vars.insert(name, chain);
        }
    }

    /// A closure belépése (a paraméterek elfedése után).
    pub(super) fn enter_builder_param(
        &self,
        s: &mut State,
        start: u32,
        params: &FunctionLikeParameterList<'_>,
    ) {
        if let Some(chain) = s.builder_params.remove(&start) {
            self.set_builder_param(s, params, chain);
        }
    }

    /// `scopeX(Builder $query)` / `#[Scope]`: az első paraméter a saját modell építője.
    pub(super) fn scope_param(&self, s: &mut State, n: &Method<'_>) {
        let name = lossy(n.name.value);
        let prefixed = name
            .strip_prefix("scope")
            .is_some_and(|rest| rest.starts_with(char::is_uppercase));
        let attributed = n.attribute_lists.iter().any(|list| {
            list.attributes.iter().any(|a| {
                self.parsed
                    .text(a.name.span())
                    .rsplit('\\')
                    .next()
                    .is_some_and(|last| last == "Scope")
            })
        });
        if (prefixed || attributed) && s.container.is_some() {
            let chain = format!("{}::{{}}", s.resolver.resolve_class("self"));
            self.set_builder_param(s, &n.parameter_list, chain);
        }
    }
}
