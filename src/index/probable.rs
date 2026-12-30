//! Név szerinti (`?`) egyezések „valószínű” (`≈`) előléptetése PHP-ban, és a feloldatlan metódushívások rejtett
//! diagnosztikája (`CALLGRAPH_DEBUG_UNRESOLVED=1`).
//!
//! Előléptetés (a hívás fogadója ismeretlen típusú, de a név szinte biztosan ezt a definíciót jelenti):
//! a) a fogadó változó / property neve az osztály neve (`$order->cancel()` → `Order`, `$orderItem` → `OrderItem`);
//! b) a metódusnevet a projekt pontosan egy osztálycsalád deklarálja, a név nem közhelyes, és a családban nincs `__call`.

use std::fmt::Write as _;
use std::sync::OnceLock;

use crate::model::Call;

/// Közhelyes / keretrendszer-metódusnevek (kisbetűvel): ezekre a „csak egy család deklarálja” nem bizonyíték.
pub(crate) const COMMON_NAMES: &[&str] = &[
    "get",
    "set",
    "find",
    "save",
    "update",
    "delete",
    "create",
    "handle",
    "make",
    "run",
    "execute",
    "render",
    "show",
    "store",
    "index",
    "toarray",
    "__construct",
    "__invoke",
    "boot",
    "register",
    "all",
    "first",
    "where",
    "with",
    "load",
    "count",
    "map",
    "filter",
    "each",
    "push",
    "add",
    "remove",
    "has",
    "is",
    "can",
    "validate",
    "send",
    "build",
    "apply",
    "process",
    "init",
    "reset",
    "clear",
    "close",
    "open",
    "start",
    "stop",
    "call",
    "fire",
    "dispatch",
    "query",
    "fetch",
    "value",
    "name",
    "id",
    "key",
    "data",
    // Collection / HTTP-válasz metódusnevek: gyakran ütköznek a projekt saját metódusaival
    "reject",
    "attach",
    "detach",
    "pluck",
    "put",
    "pull",
    "merge",
    "sum",
    "sort",
    "sortby",
    "groupby",
    "keyby",
    "flatten",
    "collect",
    "values",
    "keys",
    "contains",
    "json",
    "body",
    "status",
    "successful",
    "failed",
    "ok",
    "throw",
    "header",
    "headers",
    "last",
    "only",
    "except",
    "forget",
    "tojson",
];

/// Közhelyes metódusnév-e (kis-/nagybetű-független).
pub(crate) fn is_common(name: &str) -> bool {
    COMMON_NAMES.iter().any(|c| c.eq_ignore_ascii_case(name))
}

/// A fogadó (`Call::on`: `$order`, `this->order`) változó- / property-neve; `$this`, kifejezés: `None`.
fn receiver_name(on: &str) -> Option<&str> {
    let name = on.strip_prefix("this->").unwrap_or(on);
    let name = name.trim_start_matches('$');
    let plain = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    (plain && name != "this").then_some(name)
}

/// Kisbetűs, aláhúzás nélküli alak az összevetéshez (`order_item` == `OrderItem`).
fn squash(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// A fogadó neve az osztály rövid neve-e (`$order` / `$this->order` → `Order`; `$orderItem` → `OrderItem`).
pub(crate) fn names_class(on: &str, class_short: &str) -> bool {
    !class_short.is_empty()
        && receiver_name(on).is_some_and(|name| squash(name) == squash(class_short))
}

/// A hívás fogadójának alakja a diagnosztikához.
fn shape_of(call: &Call) -> &'static str {
    if call.kind == "static_call" {
        return "static";
    }
    match call.on.as_deref() {
        Some(on) if on.starts_with("<expr>") => "call()->m() chain",
        Some(on) if on.starts_with("this->") => "$this->prop",
        Some(on) if on.starts_with('$') => "$var",
        // fogadó nélkül = `$this->m()`, amit a saját osztály nem deklarál (örökölt / keretrendszer-metódus)
        None if call.kind != "static_call" => "$this->m() (inherited)",
        _ => "other",
    }
}

/// A felsorolt alakok sorrendben.
const SHAPES: [&str; 6] = [
    "$var",
    "$this->prop",
    "$this->m() (inherited)",
    "call()->m() chain",
    "static",
    "other",
];

/// Egy alak darabszáma és legfeljebb 3 példája (`fájl:sor`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ShapeCount {
    pub count: usize,
    pub examples: Vec<String>,
}

/// A feloldatlan metódushívások alakonként (a `SHAPES` sorrendjében).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Breakdown {
    pub shapes: [ShapeCount; 6],
}

/// A feloldatlan PHP-metódushívások (`method_call` / `nullsafe_method_call` / `static_call` feloldott cél nélkül)
/// megszámolása a fogadó alakja szerint.
pub(crate) fn breakdown<'a>(calls: impl IntoIterator<Item = (&'a str, &'a Call)>) -> Breakdown {
    let mut out = Breakdown::default();
    for (file, call) in calls {
        let method = matches!(
            call.kind.as_str(),
            "method_call" | "nullsafe_method_call" | "static_call"
        );
        if !method || call.resolved.is_some() || !crate::lang::filetype::is_php_path(file) {
            continue;
        }
        let shape = shape_of(call);
        let at = SHAPES
            .iter()
            .position(|s| *s == shape)
            .unwrap_or(SHAPES.len() - 1);
        let slot = &mut out.shapes[at];
        slot.count += 1;
        if slot.examples.len() < 3 {
            slot.examples.push(format!("{file}:{}", call.line));
        }
    }
    out
}

/// A kiírandó szöveg (alakonként egy sor; üres alak kimarad).
pub(crate) fn render(found: &Breakdown) -> String {
    let mut out = String::new();
    for (name, slot) in SHAPES.iter().zip(&found.shapes) {
        if slot.count > 0 {
            let _ = writeln!(
                out,
                "unresolved {name} {} e.g. {}",
                slot.count,
                slot.examples.join(", ")
            );
        }
    }
    out
}

/// Be van-e kapcsolva a diagnosztika (a folyamatban egyszer olvasva, mint a `timing`).
pub(crate) fn debug_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("CALLGRAPH_DEBUG_UNRESOLVED").is_ok_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(kind: &str, on: Option<&str>, line: u32) -> Call {
        let mut call = Call::new(kind, "cancel", "external_call").at(line);
        call.on = on.map(str::to_owned);
        call
    }

    #[test]
    fn the_receiver_name_must_be_the_class_name() {
        assert!(names_class("$order", "Order"));
        assert!(names_class("this->order", "Order"));
        assert!(names_class("$orderItem", "OrderItem"));
        assert!(names_class("$order_item", "OrderItem"));
        assert!(!names_class("$orders", "Order"));
        assert!(!names_class("this", "This"));
        assert!(!names_class("<expr>", "Expr"));
        assert!(!names_class("$o", "Order"));
    }

    #[test]
    fn common_names_are_recognised_case_insensitively() {
        assert!(is_common("save"));
        assert!(is_common("toArray"));
        assert!(!is_common("cancelOrder"));
    }

    #[test]
    fn the_breakdown_counts_receiver_shapes_and_keeps_three_examples() {
        let calls = [
            call("method_call", Some("$a"), 1),
            call("method_call", Some("$b"), 2),
            call("nullsafe_method_call", Some("$c"), 3),
            call("method_call", Some("$d"), 4),
            call("method_call", Some("this->repo"), 5),
            call("method_call", Some("<expr>"), 6),
            call("static_call", None, 7),
            call("method_call", None, 8),
        ];
        let mut resolved = call("method_call", Some("$z"), 9);
        resolved.resolved = Some("A::cancel".into());
        let all = calls
            .iter()
            .chain(std::iter::once(&resolved))
            .map(|c| ("/p/a.php", c));
        let found = breakdown(all.chain(std::iter::once(("/p/a.rs", &calls[0]))));
        let counts: Vec<usize> = found.shapes.iter().map(|s| s.count).collect();
        assert_eq!(counts, [4, 1, 1, 1, 1, 0]);
        assert_eq!(found.shapes[2].examples, ["/p/a.php:8"]);
        assert_eq!(found.shapes[0].examples.len(), 3);
        assert_eq!(found.shapes[1].examples, ["/p/a.php:5"]);
        let text = render(&found);
        assert!(text.contains("unresolved $var 4 e.g. /p/a.php:1"), "{text}");
        assert_eq!(text.lines().count(), 5);
    }
}
