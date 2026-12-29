//! Generics-lite a bejárásban: melyik kifejezés kollekció ismert elemmel, és ez hogyan jut el a `foreach`
//! változójához, a callback első paraméteréhez és az elemet adó hívásokhoz (`first()`). A fájlon belül ismert
//! elem-osztály (docblock) a típuskövetőbe kerül; a másik fájlban deklarált elem késleltetett lánc (`…>[]`), amelyet
//! az index old fel.

use super::{helpers::Collector, state::State};
use crate::lang::php::analysis::docblock::{doc_comment_before, iterable_element, var_tags};
use crate::lang::php::analysis::type_tracker::TypeTracker;
use crate::lang::php::eloquent::{ELEMENT_LINK, MANY_MARK, element_returning, keeps_elements};
use crate::lang::php::printer::{lossy, strip_expr as strip};
use mago_span::HasSpan;
use mago_syntax::cst::*;

/// Egy kollekció eleme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Elem {
    /// Docblockból ismert osztály.
    Class(String),
    /// Az elem késleltetett lánc-típusa (`App\Repo::getMany>[]`).
    Chain(String),
}

/// A closure-argumentum első paraméterét elemenként kapó kollekció-metódusok (kisbetűvel). A `tap` nem ilyen: az a
/// kollekciót kapja.
const ELEMENT_CALLBACKS: &[&str] = &[
    "each",
    "map",
    "filter",
    "reject",
    "first",
    "contains",
    "some",
    "every",
    "sortby",
    "sortbydesc",
    "groupby",
    "keyby",
    "sum",
    "flatmap",
    "partition",
    "unique",
];

impl Collector<'_, '_> {
    /// A docblockból ismert elem-osztály: `@var`-ral típusos változó / `$this` property, és az azt megtartó láncok.
    fn class_element(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        match strip(e) {
            Expression::Variable(Variable::Direct(v)) => match s.elem_vars.get(&lossy(v.name)) {
                Some(Elem::Class(class)) => Some(class.clone()),
                _ => None,
            },
            Expression::Access(Access::Property(p)) => {
                let Expression::Variable(Variable::Direct(v)) = strip(p.object) else {
                    return None;
                };
                let ClassLikeMemberSelector::Identifier(i) = &p.property else {
                    return None;
                };
                if v.name != b"$this" {
                    return None;
                }
                s.tracker.type_of(&format!("this->{}[]", lossy(i.value)))
            }
            Expression::Call(Call::Method(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                keeps_elements(&lossy(m.value).to_ascii_lowercase())
                    .then(|| self.class_element(s, c.object))
                    .flatten()
            }
            _ => None,
        }
    }

    /// A kifejezés mint kollekció eleme; `None`, ha nem kollekció, vagy nem tudni.
    pub(super) fn element_of(&self, s: &State, e: &Expression<'_>) -> Option<Elem> {
        if let Some(class) = self.class_element(s, e) {
            return Some(Elem::Class(class));
        }
        match strip(e) {
            Expression::Variable(Variable::Direct(v)) => s.elem_vars.get(&lossy(v.name)).cloned(),
            // `$playlist->songs`: a többes reláció eleme
            Expression::Access(Access::Property(_)) => {
                self.relation_chain(s, e, '*').map(Elem::Chain)
            }
            // `collect($songs)` ugyanazt az elemet adja
            Expression::Call(Call::Function(f))
                if matches!(strip(f.function), Expression::Identifier(i)
                    if lossy(i.value()).trim_start_matches('\\').eq_ignore_ascii_case("collect")) =>
            {
                let first = f.argument_list.arguments.iter().next()?;
                let value = match first {
                    Argument::Positional(x) => x.value,
                    Argument::Named(x) => x.value,
                };
                self.element_of(s, value)
            }
            Expression::Call(_) => self
                .chain_ref(s, e)
                .map(|chain| Elem::Chain(format!("{chain}>{ELEMENT_LINK}"))),
            _ => None,
        }
    }

    /// `$songs->first()`: docblockból ismert elemű kollekció egy eleme.
    pub(super) fn element_call_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        let Expression::Call(Call::Method(c)) = strip(e) else {
            return None;
        };
        let ClassLikeMemberSelector::Identifier(m) = &c.method else {
            return None;
        };
        let name = lossy(m.value);
        let lower = name.to_ascii_lowercase();
        // a lista-alak (`random(3)`, `find($ids)`) kollekciót ad
        if !element_returning(&lower)
            || self
                .chain_link(s, name, &c.argument_list)
                .contains(MANY_MARK)
        {
            return None;
        }
        self.class_element(s, c.object)
    }

    /// `$x = …`: az értékadás célpontjának elem-típusa (az inline `@var Collection<int, X>` erősebb).
    pub(super) fn assigned_element(
        &self,
        s: &State,
        n: &Assignment<'_>,
        name: &str,
    ) -> Option<Elem> {
        doc_comment_before(self.parsed, n.span().start.offset)
            .and_then(|raw| {
                var_tags(&raw)
                    .into_iter()
                    .filter(|(_, var)| var.as_deref().is_none_or(|var| var == name))
                    .find_map(|(ty, _)| iterable_element(&ty))
            })
            .map(|class| Elem::Class(s.resolver.resolve_class(&class)))
            .or_else(|| self.element_of(s, n.rhs))
    }

    /// A változó elem-osztályának felvétele a típuskövetőbe / a késleltetett láncok közé.
    fn set_element(&self, s: &mut State, name: String, element: Elem) {
        if s.tracker.type_of(&name).is_some() || s.relation_vars.contains_key(&name) {
            return;
        }
        match element {
            Elem::Class(class) => s.tracker.set(name, class),
            Elem::Chain(chain) => {
                s.return_vars.insert(name, chain);
            }
        }
    }

    /// `foreach ($songs as $song)`: a ciklusváltozó a forrás eleme.
    pub(super) fn foreach_element(&self, s: &mut State, n: &Foreach<'_>, value: &str) {
        if let Some(element) = self.element_of(s, n.expression) {
            self.set_element(s, value.to_owned(), element);
        }
    }

    /// `$songs->each(fn ($song) => …)`: a típus nélküli első paraméter az elemet kapja a closure belépésekor.
    pub(super) fn note_callback_element(&self, s: &mut State, n: &MethodCall<'_>, lower: &str) {
        if !ELEMENT_CALLBACKS.contains(&lower) {
            return;
        }
        let Some(element) = self.element_of(s, n.object) else {
            return;
        };
        for arg in n.argument_list.arguments.iter() {
            let value = match arg {
                Argument::Positional(x) => x.value,
                Argument::Named(x) => x.value,
            };
            let params = match strip(value) {
                Expression::Closure(c) => &c.parameter_list,
                Expression::ArrowFunction(a) => &a.parameter_list,
                _ => continue,
            };
            if params
                .parameters
                .iter()
                .next()
                .is_some_and(|p| p.hint.is_none())
            {
                s.callback_elements
                    .insert(strip(value).span().start.offset, element.clone());
            }
        }
    }

    /// A closure belépése (a paraméterek elfedése után): az első paraméter a feljegyzett elemet kapja.
    pub(super) fn enter_callback_element(
        &self,
        s: &mut State,
        start: u32,
        params: &FunctionLikeParameterList<'_>,
    ) {
        let Some(element) = s.callback_elements.remove(&start) else {
            return;
        };
        if let Some(first) = params.parameters.iter().next() {
            self.set_element(s, lossy(first.variable.name), element);
        }
    }
}
