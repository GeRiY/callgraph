//! Feloldatlan fogadójú metódushívás: a frontend `?::név` célt ad (Rust: `x.név()`, ha `x` típusa nem
//! következtethető). A `Típus::név` alakú hívó-keresés ezekre név szerint illeszkedik, bizonytalanként (`?`).

use regex::Regex;

/// A feloldatlan fogadó jelölése a cél elején.
pub(crate) const UNKNOWN_RECEIVER: &str = "?::";

/// Feloldatlan fogadójú (`?::név`) cél-e.
pub(crate) fn is_uncertain(target: &str) -> bool {
    target.starts_with(UNKNOWN_RECEIVER)
}

/// A cél puszta neve: `?::név` → `név`, más célnál a cél maga.
pub(crate) fn bare_name(target: &str) -> &str {
    target.strip_prefix(UNKNOWN_RECEIVER).unwrap_or(target)
}

/// A minta utolsó `::` utáni azonosítója (`Store::fetch`, `Store::fetch$`, `Store::fetch\(` → `fetch`).
pub(crate) fn pattern_name(pattern: &str) -> Option<&str> {
    let (_, tail) = pattern.rsplit_once("::")?;
    let tail = tail.trim_end_matches('$');
    let tail = tail.strip_suffix("\\b").unwrap_or(tail);
    let tail = tail.strip_suffix("\\(").unwrap_or(tail);
    (!tail.is_empty() && tail.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(tail)
}

/// Egy `?::név` cél név szerinti illeszkedése: a puszta névre illeszkedik a minta, vagy a minta
/// `Típus::név` alakú, és a neve egyezik (kis-/nagybetű-függetlenül, mint a keresés).
pub(crate) fn uncertain_match(regex: &Regex, target: &str) -> bool {
    let Some(name) = target.strip_prefix(UNKNOWN_RECEIVER) else {
        return false;
    };
    regex.is_match(name)
        || pattern_name(regex.as_str()).is_some_and(|wanted| wanted.eq_ignore_ascii_case(name))
}

/// Ismeretlen fogadó-típusú hívás-e a `name` névre: `név`, `?::név`, vagy változó-fogadó (`cart.név`,
/// `$cart->név`, `self.repo.név` — kisbetűs minősítő). A más osztályra feloldott hívás (`Other::név`,
/// `Other.név`) nem a keresett metódus hívója.
pub(crate) fn unknown_receiver(target: &str, name: &str) -> bool {
    if target.eq_ignore_ascii_case(name) {
        return true;
    }
    let Some(qualifier) = ["::", "->", "."]
        .iter()
        .find_map(|sep| target.strip_suffix(name).and_then(|t| t.strip_suffix(sep)))
    else {
        return false;
    };
    let last = qualifier
        .rsplit(['.', ':', '\\', '>', '-', '$'])
        .find(|p| !p.is_empty())
        .unwrap_or(qualifier);
    qualifier == "?"
        || last
            .chars()
            .next()
            .is_some_and(|c| c.is_lowercase() || c == '_')
}

/// Illeszkedik-e a minta a hívás-célra. A kicsomagolt használat (`const { site } = usePageChrome(); site.x()` → cél
/// `usePageChrome().site.x`) a hívás eredményének tagját hívja, nem a `usePageChrome`-ot: ilyen célnál a minta csak
/// a `().` utáni részre illik (maga a `usePageChrome()` hívás külön él). Kivétel: a composable-tagot kereső minta
/// (`…::useX\(\)\.load`, lásd `anchor::composable_forms`) a közvetlen tag hívására (`…::useX().load`) a teljes
/// célra is illik.
pub(crate) fn target_matches(regex: &Regex, target: &str) -> bool {
    match target.split_once("().") {
        Some((_, rest)) => {
            regex.is_match(rest)
                || (!rest.contains('.')
                    && regex.as_str().contains(COMPOSABLE_MEMBER)
                    && regex.is_match(target))
        }
        None => regex.is_match(target),
    }
}

/// A composable-tag keresésére épített minta jele (`useX().load` → `useX\(\)\.load`).
pub(crate) const COMPOSABLE_MEMBER: &str = r"\(\)\.";

/// Ismert keretrendszer- / könyvtár-névterek első szegmense: az ilyen osztály statikus hívásából induló lánc
/// (`DB::table(…)->where(…)->update()`) a keretrendszer objektumán hív, nem a projekt egy metódusán.
const VENDOR_ROOTS: &[&str] = &[
    "Illuminate",
    "Laravel",
    "Symfony",
    "Doctrine",
    "Carbon",
    "Livewire",
    "Filament",
    "Inertia",
    "Spatie",
    "League",
    "GuzzleHttp",
    "Psr",
    "Monolog",
    "Yii",
    "Cake",
    "Laminas",
    "Slim",
    "Twig",
    "Ramsey",
    "Maatwebsite",
];

/// A Laravel globális homlokzat-aliasai (névtér nélkül írva: `\DB::table(…)`).
const FACADE_ALIASES: &[&str] = &[
    "DB",
    "Cache",
    "Auth",
    "Storage",
    "Http",
    "Mail",
    "Log",
    "Queue",
    "Event",
    "Route",
    "Schema",
    "Redis",
    "Session",
    "Cookie",
    "Config",
    "Bus",
    "Gate",
    "Notification",
    "Validator",
    "Artisan",
    "Broadcast",
    "Crypt",
    "Hash",
    "Lang",
    "RateLimiter",
    "URL",
];

/// Keretrendszer-osztály statikus hívásából / homlokzatából induló, feloldatlan lánc-e a fogadó (PHP: az él `on`
/// mezője a késleltetett lánc-típus, `Illuminate\Support\Facades\DB::table>where`). Az ilyen lánc végén hívott metódus
/// (`->update()`) nem név szerinti jelöltje egy projekt-metódusnak (`OrderController::update`).
pub(crate) fn framework_chain(receiver: Option<&str>) -> bool {
    let mark = crate::model::Call::chain_on("");
    let Some(chain) = receiver.and_then(|on| on.strip_prefix(mark.as_str())) else {
        return false;
    };
    // a reláció-property-ből induló lánc (`Ns\X::.user>…`) fogadója a reláció célja, nem a gyökér osztálya
    if super::returns::relation_rooted(chain) {
        return false;
    }
    let Some((class, _)) = chain.split_once("::") else {
        return false;
    };
    let class = class.trim_start_matches('\\');
    match class.split_once('\\') {
        Some((root, _)) => VENDOR_ROOTS
            .iter()
            .any(|vendor| vendor.eq_ignore_ascii_case(root)),
        None => FACADE_ALIASES.contains(&class),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_rooted_at_a_framework_static_is_not_a_name_only_candidate() {
        let on = |chain: &str| crate::model::Call::chain_on(chain);
        assert!(framework_chain(Some(&on(
            "Illuminate\\Support\\Facades\\DB::table>where"
        ))));
        assert!(framework_chain(Some(&on("DB::table"))));
        assert!(framework_chain(Some(&on(
            "\\Symfony\\Component\\Finder\\Finder::create>in"
        ))));
        // a projekt saját osztályából induló lánc és a változó-fogadó marad jelölt
        assert!(!framework_chain(Some(&on(
            "App\\Support\\Builder::make>where"
        ))));
        assert!(!framework_chain(Some(&on("Builder::make"))));
        assert!(!framework_chain(Some("$order")));
        assert!(!framework_chain(Some("<expr>")));
        assert!(!framework_chain(None));
    }

    #[test]
    fn destructured_use_does_not_match_the_composable() {
        let re = regex("usePageChrome");
        assert!(target_matches(&re, "chrome.ts::usePageChrome"));
        assert!(!target_matches(&re, "chrome.ts::usePageChrome().site.x"));
        assert!(target_matches(&regex("push"), "useRouter().push"));
        // a composable-tagot kereső minta a közvetlen tag hívására a teljes célra illik, a mélyebb használatra nem
        let member = regex(r"(?-i)(^|\W)((a/useX\.js|@/useX)::useX\(\)\.(load|refresh))$");
        assert!(target_matches(&member, "a/useX.js::useX().refresh"));
        assert!(target_matches(&member, "@/useX::useX().load"));
        assert!(!target_matches(&member, "@/useX::useX().load.x"));
        assert!(!target_matches(&re, "other"));
    }

    fn regex(pattern: &str) -> Regex {
        regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
            .unwrap()
    }

    #[test]
    fn type_method_pattern_matches_unknown_receiver_by_name() {
        assert!(uncertain_match(&regex("Store::fetch"), "?::fetch"));
        assert!(uncertain_match(&regex("Store::fetch$"), "?::fetch"));
        assert!(uncertain_match(&regex("^fetch$"), "?::fetch"));
        assert!(!uncertain_match(&regex("Store::fetch"), "?::fetch_all"));
        assert!(!uncertain_match(&regex("Store::fetch"), "fetch"));
        assert!(!uncertain_match(&regex("Store::save"), "?::fetch"));
    }

    #[test]
    fn variable_and_unknown_receivers_are_name_only_matches() {
        assert!(unknown_receiver("total", "total"));
        assert!(unknown_receiver("?::total", "total"));
        assert!(unknown_receiver("cart.total", "total"));
        assert!(unknown_receiver("$cart->total", "total"));
        assert!(unknown_receiver("self.repo.total", "total"));
        assert!(!unknown_receiver("Other::total", "total"));
        assert!(!unknown_receiver("App\\Models\\Other::total", "total"));
        assert!(!unknown_receiver("cart.subtotal", "total"));
    }

    #[test]
    fn bare_names() {
        assert!(is_uncertain("?::run"));
        assert!(!is_uncertain("Runner::run"));
        assert_eq!(bare_name("?::run"), "run");
        assert_eq!(bare_name("run"), "run");
    }
}
