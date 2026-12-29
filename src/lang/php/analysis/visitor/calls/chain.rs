//! A `new` / statikus / `$this->m()` / konténer gyökerű láncok típusa. A gyökér osztálya csak addig öröklődik, amíg a
//! láncszemek bizonyítottan ugyanazt a modellt vagy annak építőjét adják; kollekciót / skalárt adó vagy ismeretlen
//! láncszem után nincs típus (a téves biztos él rosszabb, mint a `?`).

use super::{helpers::Collector, state::State};
use crate::lang::php::eloquent::{
    FETCHERS, FactoryLink, OWN_MARK, SELF_ON_MODEL, TYPE_CHANGING, builder_link, factory_link,
};
use crate::lang::php::printer::{lossy, strip_expr as strip};
use mago_syntax::cst::Call as AstCall;
use mago_syntax::cst::*;

/// Amit a lánc az adott pontig bizonyítottan ad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Laravel-homlokzat: nem projekt-osztály, a típusa (a kategorizáláshoz) a lánc végéig marad.
    Facade,
    /// A gyökér osztály példánya.
    Model,
    /// A gyökér modell lekérdezés-építője (a mai ábrázolás: a modell osztálya).
    Builder,
    /// Építőn ismeretlen metódus (scope?) áll mögötte: típus csak akkor lesz, ha egy további építő- vagy
    /// modell-adó láncszem igazolja.
    MaybeBuilder,
    /// Factory egy példányra.
    Factory,
    /// Factory több példányra (`factory(3)`, `->count(3)`): a `create` kollekciót ad.
    Factories,
}

/// A Laravel globális homlokzat-aliasai (import nélkül: `DB::table(..)`, `\Cache::get(..)`).
const FACADES: &[&str] = &[
    "App",
    "Artisan",
    "Auth",
    "Blade",
    "Broadcast",
    "Bus",
    "Cache",
    "Config",
    "Cookie",
    "Crypt",
    "DB",
    "Event",
    "File",
    "Gate",
    "Hash",
    "Http",
    "Lang",
    "Log",
    "Mail",
    "Notification",
    "Password",
    "Queue",
    "RateLimiter",
    "Redirect",
    "Redis",
    "Request",
    "Response",
    "Route",
    "Schema",
    "Session",
    "Storage",
    "URL",
    "Validator",
    "View",
];

fn is_model(class: &str) -> bool {
    class.split('\\').any(|segment| segment == "Models")
}

/// Ismert keretrendszer-osztály (nem a projekté, így a metódusát sem deklarálhatja): marad tábla-típusú.
fn is_framework(class: &str) -> bool {
    ["Illuminate\\", "Laravel\\", "Carbon\\", "Symfony\\"]
        .iter()
        .any(|root| class.trim_start_matches('\\').starts_with(root))
}

/// `find([1, 2])`, `find($ids)`: tömbbel kollekciót ad. A változó akkor gyanús tömbnek, ha a neve többes (`$ids`) és
/// nem `int` / `string` típusú, vagy szétterítés (`find(...$x)`).
fn finds_many(s: &State, name: &str, args: &ArgumentList<'_>) -> bool {
    if !name.starts_with("find") {
        return false;
    }
    args.arguments.iter().next().is_some_and(|arg| {
        let value = match arg {
            Argument::Positional(x) if x.ellipsis.is_some() => return true,
            Argument::Positional(x) => x.value,
            Argument::Named(x) => x.value,
        };
        match strip(value) {
            Expression::Array(_) | Expression::LegacyArray(_) => true,
            Expression::Variable(Variable::Direct(v)) => {
                let var = lossy(v.name);
                (var.eq_ignore_ascii_case("$ids") || var.ends_with("Ids") || var.ends_with("_ids"))
                    && !s.scalars.contains(&var)
            }
            _ => false,
        }
    })
}

/// Laravel-homlokzat-e a statikus hívás osztálya (teljes névvel, importtal, vagy import nélküli globális álnévvel).
fn is_facade_name(s: &State, raw: &str, class: &str) -> bool {
    let bare = raw.trim_start_matches('\\');
    class
        .trim_start_matches('\\')
        .starts_with("Illuminate\\Support\\Facades\\")
        || (FACADES.contains(&bare) && !s.imports.contains(bare))
}

/// A következő láncszem eredménye; `None`: innen nincs típus.
fn next_kind(
    s: &State,
    kind: Kind,
    class: &str,
    name: &str,
    args: &ArgumentList<'_>,
) -> Option<Kind> {
    match kind {
        Kind::Facade => Some(Kind::Facade),
        Kind::Factory | Kind::Factories => match factory_link(name) {
            FactoryLink::Count => Some(Kind::Factories),
            FactoryLink::Create => (kind == Kind::Factory).then_some(Kind::Model),
            FactoryLink::CreateOne => Some(Kind::Model),
            FactoryLink::Many => None,
            FactoryLink::State => Some(kind),
        },
        _ if TYPE_CHANGING.contains(&name) => None,
        _ if builder_link(name) => Some(Kind::Builder),
        Kind::Model if SELF_ON_MODEL.contains(&name) => Some(Kind::Model),
        _ if FETCHERS.contains(&name) => (!finds_many(s, name, args)
            && (kind != Kind::Model || is_model(class)))
        .then_some(Kind::Model),
        Kind::Model => None,
        Kind::Builder | Kind::MaybeBuilder => Some(Kind::MaybeBuilder),
    }
}

impl Collector<'_, '_> {
    /// A lánc típusa, ha minden láncszeme igazolja.
    pub(super) fn chain_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        let (class, kind) = self.chain_state(s, e)?;
        matches!(kind, Kind::Facade | Kind::Model | Kind::Builder).then_some(class)
    }

    /// A típus csak a tábla szerint ismert, és a metódust a projekt is deklarálhatja (nem-modell osztályon:
    /// `Factory::make()`, `app(Foo::class)->fresh()`): ekkor a jelölt késleltetett lánc (`Ns\Factory::!make`), amelyet
    /// az index a deklaráció ismeretében old fel. A modellek (`…\Models\…`) és a homlokzatok maradnak tábla-típusúak.
    pub(super) fn declarable_chain(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        if !matches!(
            strip(e),
            Expression::Call(AstCall::Method(_) | AstCall::StaticMethod(_))
        ) {
            return None;
        }
        let (class, kind) = self.chain_state(s, e)?;
        if !matches!(kind, Kind::Model | Kind::Builder) || is_model(&class) || is_framework(&class)
        {
            return None;
        }
        let chain = self.chain_ref(s, e)?;
        let links: Vec<String> = chain
            .split('>')
            .enumerate()
            .map(|(at, link)| match link.rsplit_once("::") {
                Some((root, name)) if at == 0 => format!("{root}::{OWN_MARK}{name}"),
                _ if at > 0 && !link.starts_with(crate::lang::php::eloquent::ARG_LINK) => {
                    format!("{OWN_MARK}{link}")
                }
                _ => link.to_owned(),
            })
            .collect();
        Some(links.join(">"))
    }
    fn chain_state(&self, s: &State, e: &Expression<'_>) -> Option<(String, Kind)> {
        match strip(e) {
            Expression::Instantiation(i) => self
                .class(i.class)
                .map(|x| (s.resolver.resolve_class(&x), Kind::Model)),
            Expression::Call(AstCall::StaticMethod(c)) => {
                // `Auth::user()`: nem az `Auth`, hanem a felhasználó-modell (késleltetett lánc)
                if self.is_auth_user(s, e) {
                    return None;
                }
                let raw = self.class(c.class)?;
                let class = s.resolver.resolve_class(&raw);
                if is_facade_name(s, &raw, &class) {
                    return Some((class, Kind::Facade));
                }
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let name = lossy(m.value).to_ascii_lowercase();
                let kind = match name.as_str() {
                    "factory" if c.argument_list.arguments.is_empty() => Kind::Factory,
                    "factory" => Kind::Factories,
                    name if TYPE_CHANGING.contains(&name) => return None,
                    name if builder_link(name) => Kind::Builder,
                    name if FETCHERS.contains(&name) => {
                        if finds_many(s, name, &c.argument_list) {
                            return None;
                        }
                        Kind::Model
                    }
                    // modellen az ismeretlen statikus hívás scope lehet
                    _ if is_model(&class) => Kind::MaybeBuilder,
                    _ => return None,
                };
                Some((class, kind))
            }
            Expression::Call(AstCall::Method(c)) => {
                // a `PendingRequest` nem építő metódusa (`->get()`) választ ad: a fogadó típusa nem a változóé
                if self.builtin_return_type(s, c.object).is_some() {
                    return None;
                }
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let (class, kind) = self
                    .container_type(s, c.object)
                    .or_else(|| self.this_call_type(s, c.object))
                    .map(|class| (class, Kind::Model))
                    .or_else(|| self.chain_state(s, c.object))?;
                let name = lossy(m.value).to_ascii_lowercase();
                let kind = next_kind(s, kind, &class, &name, &c.argument_list)?;
                Some((class, kind))
            }
            _ => None,
        }
    }

    /// `$q = $q->where(..)->with(..)`: a változó saját magából induló lánca, amelyben nincs típusváltó láncszem — a
    /// változó típusa marad.
    pub(super) fn self_chain_keeps(&self, e: &Expression<'_>, var: &str) -> bool {
        let mut current = strip(e);
        let mut linked = false;
        loop {
            match current {
                Expression::Call(AstCall::Method(c)) => {
                    let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                        return false;
                    };
                    if TYPE_CHANGING.contains(&lossy(m.value).to_ascii_lowercase().as_str()) {
                        return false;
                    }
                    linked = true;
                    current = strip(c.object);
                }
                Expression::Variable(Variable::Direct(v)) => return linked && lossy(v.name) == var,
                _ => return false,
            }
        }
    }
}
