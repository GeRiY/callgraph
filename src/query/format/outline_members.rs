//! Az `outline` konténer-tagjai: konstansok, Vue `emits` / `models`, tulajdonságok (props); a kompakt alakban
//! a hosszú listák egy tördelt sorba vonva.

use crate::model::{Constant, Container, FileGraph, Method, Property};
use crate::query::QueryResult;
use std::fmt::Write as _;

/// A kompakt alak sor-szélessége (a tördelt listáké).
const WRAP: usize = 110;
/// Ennél hosszabb props-sorban az alapérték rövidítve.
const LONG_LINE: usize = 60;

/// A Vue-komponens `defineProps<X>()` típus-interfésze: a komponens props-listája már ugyanezeket mondja, ezért az
/// interfész nem külön konténer (a tulajdonság-halmazuk azonos, a komponens is a fájlban van).
pub(super) fn is_props_duplicate(g: &FileGraph, c: &Container) -> bool {
    if c.kind != "interface" {
        return false;
    }
    let names = |container: &Container| -> Vec<&str> {
        let mut names: Vec<&str> = g
            .properties
            .iter()
            .filter(|p| g.owns(container, p.container.as_deref(), p.line))
            .map(|p| p.name.trim_start_matches('$'))
            .collect();
        names.sort_unstable();
        names
    };
    let mine = names(c);
    !mine.is_empty()
        && g.containers
            .iter()
            .any(|other| other.kind == "component" && names(other) == mine)
}

/// A lista tördelve: `fejléc` + elemek `, `-vel, `WRAP` oszlopnál új (behúzott) sor.
fn wrapped(s: &mut String, head: &str, items: &[String]) {
    let mut line = head.to_owned();
    let mut first = true;
    for (i, item) in items.iter().enumerate() {
        let sep = if first { "" } else { " " };
        let last = i + 1 == items.len();
        let piece = format!("{sep}{item}{}", if last { "" } else { "," });
        if !first && line.chars().count() + piece.chars().count() > WRAP {
            s.push_str(&line);
            s.push('\n');
            line = format!("    {item}{}", if last { "" } else { "," });
        } else {
            line.push_str(&piece);
        }
        first = false;
    }
    s.push_str(&line);
    s.push('\n');
}

/// A konténer konstansai: az `emit:` / `model:` konstansok egy-egy `emits (N): a, b` / `models (N): …` sorban, a
/// többi `constants (N):` alatt soronként (`compact`: tördelt egy-két sorban).
pub(super) fn constants(
    s: &mut String,
    row: &QueryResult,
    c: &Container,
    locks: Option<&std::collections::HashMap<String, String>>,
    compact: bool,
) {
    let g = &row.graph;
    let all: Vec<&Constant> = g
        .constants
        .iter()
        .filter(|x| g.owns(c, x.container.as_deref(), x.line))
        .collect();
    let of_kind =
        |kind: &str| -> Vec<&Constant> { all.iter().copied().filter(|x| x.kind == kind).collect() };
    let emits = of_kind("emit");
    let models = of_kind("model");
    let slots = of_kind("slot");
    let exposes = of_kind("expose");
    let rest: Vec<&Constant> = all
        .iter()
        .copied()
        .filter(|x| {
            !matches!(
                x.kind.as_str(),
                "emit" | "model" | "slot" | "expose" | "react_comp" | "react_prop"
            )
        })
        .collect();
    if !rest.is_empty() {
        let items: Vec<String> = rest
            .iter()
            .map(|x| {
                let value = x
                    .value
                    .as_ref()
                    .map(|v| format!(" = {v}"))
                    .unwrap_or_default();
                let case = if x.kind == "enum_case" {
                    " [enum case]"
                } else {
                    ""
                };
                let locked = locks
                    .and_then(|locks| super::outline::locked_version(locks, x))
                    .map(|version| format!(" · lock {version}"))
                    .unwrap_or_default();
                format!("{}{value}{case}{locked}", x.name)
            })
            .collect();
        let head = format!("  constants ({}):", items.len());
        if compact && items.len() > 4 {
            wrapped(s, &format!("{head} "), &items);
        } else {
            writeln!(s, "{head}").unwrap();
            for item in items {
                writeln!(s, "    {item}").unwrap();
            }
        }
    }
    if !emits.is_empty() {
        let names: Vec<&str> = emits
            .iter()
            .map(|x| x.name.strip_prefix("emit:").unwrap_or(&x.name))
            .collect();
        writeln!(s, "  emits ({}): {}", names.len(), names.join(", ")).unwrap();
    }
    for (label, list, prefix) in [("slots", &slots, "slot:"), ("exposes", &exposes, "expose:")] {
        if !list.is_empty() {
            let names: Vec<&str> = list
                .iter()
                .map(|x| x.name.strip_prefix(prefix).unwrap_or(&x.name))
                .collect();
            writeln!(s, "  {label} ({}): {}", names.len(), names.join(", ")).unwrap();
        }
    }
    if !models.is_empty() {
        let items: Vec<String> = models
            .iter()
            .map(|x| {
                let name = x.name.strip_prefix("model:").unwrap_or(&x.name);
                match &x.value {
                    Some(value) => format!("{name}: {value}"),
                    None => name.to_owned(),
                }
            })
            .collect();
        writeln!(s, "  models ({}): {}", items.len(), items.join(", ")).unwrap();
    }
}

/// The props shown under a React component.
const MAX_COMPONENT_PROPS: usize = 12;

/// `props (3): title*, size, …` under a React function component (`*` = required, `…` = more may be passed): the
/// `react_prop` facts of the file; nothing for a method that is no component.
pub(super) fn component_props(g: &FileGraph, m: &Method) -> Option<String> {
    let prefix = format!("{}.", m.name);
    let mut open = false;
    let mut comp = false;
    let mut names: Vec<String> = Vec::new();
    for c in g.constants.iter().filter(|c| c.container == m.container) {
        if c.kind == "react_comp" && c.name == m.name {
            comp = true;
            open = c.value.as_deref().is_some_and(|v| v.contains("open"));
        } else if c.kind == "react_prop"
            && let Some(name) = c.name.strip_prefix(&prefix)
        {
            names.push(format!(
                "{name}{}",
                if c.value.is_some() { "*" } else { "" }
            ));
        }
    }
    if !comp || (names.is_empty() && !open) {
        return None;
    }
    let total = names.len();
    let mut shown: Vec<String> = names.into_iter().take(MAX_COMPONENT_PROPS).collect();
    if total > MAX_COMPONENT_PROPS {
        shown.push(format!("+{}", total - MAX_COMPONENT_PROPS));
    }
    if open {
        shown.push("…".to_owned());
    }
    Some(format!("props ({total}): {}", shown.join(", ")))
}

/// A custom React hook: `useX` that runs a React hook itself.
pub(super) fn is_react_hook(g: &FileGraph, m: &Method) -> bool {
    let named = m
        .name
        .strip_prefix("use")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| c.is_ascii_uppercase());
    named
        && g.calls.iter().any(|c| {
            c.caller.as_deref() == Some(&m.name)
                && c.container.as_deref() == m.container.as_deref()
                && c.category == "composable_use"
                && c.resolved.as_deref().is_some_and(|r| {
                    r.starts_with("react::use") || r.starts_with("react::context:")
                })
        })
}

/// A tulajdonság-sor nyelvi alakja (a fájl kiterjesztéséből).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PropStyle {
    /// `típus $név` (PHP, Blade és minden ismeretlen kiterjesztés).
    Php,
    /// `név típus` (Go).
    Go,
    /// `név: típus`, típus nélkül csak a név (Python, Rust, Swift, Kotlin, JS / TS / Vue).
    Typed,
}

impl PropStyle {
    pub(super) fn of(file: &str) -> Self {
        let ext = std::path::Path::new(file)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match ext.as_str() {
            "go" => Self::Go,
            "py" | "pyi" | "rs" | "swift" | "kt" | "kts" | "js" | "mjs" | "cjs" | "jsx" | "ts"
            | "mts" | "cts" | "tsx" | "vue" | "twig" => Self::Typed,
            _ => Self::Php,
        }
    }
}

/// A tulajdonság neve és típusa a nyelv alakjában: PHP `típus $név` (típus nélkül `mixed`), Go `név típus`, a többi
/// `név: típus` (típus nélkül csak a név). A Swift property wrapper elöl marad: `@State név: Típus`.
pub(super) fn typed_name(style: PropStyle, p: &Property) -> String {
    let name = p.name.trim_start_matches('$');
    let hint = p.type_hint.as_deref().map_or("", str::trim);
    if style == PropStyle::Php {
        let hint = if hint.is_empty() { "mixed" } else { hint };
        return format!("{hint} ${name}");
    }
    if hint.is_empty() {
        return name.to_owned();
    }
    if style == PropStyle::Go {
        return format!("{name} {hint}");
    }
    // a Swift property wrapperei (`@State String`, `@AppStorage("a b") Bool`) a név elé kerülnek
    let wrappers = wrapper_len(hint);
    let (wrapper, ty) = (hint[..wrappers].trim_end(), &hint[wrappers..]);
    match (wrapper.is_empty(), ty.is_empty()) {
        (true, _) => format!("{name}: {ty}"),
        (false, true) => format!("{wrapper} {name}"),
        (false, false) => format!("{wrapper} {name}: {ty}"),
    }
}

/// A típus elején álló `@Wrapper` / `@Wrapper(..)` szavak bájt-hossza (a követő szóközzel); nincs wrapper: 0.
fn wrapper_len(hint: &str) -> usize {
    let mut len = 0;
    while hint[len..].starts_with('@') {
        let mut depth = 0_usize;
        let mut end = hint.len();
        for (at, c) in hint[len..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ' ' if depth == 0 => {
                    end = len + at + 1;
                    break;
                }
                _ => {}
            }
        }
        len = end;
    }
    len
}

/// Egy tulajdonság sora (behúzás nélkül): a név és a típus a nyelv alakjában (`typed_name`), utána
/// `= alapérték [readonly] [static]`; ha a sor `LONG_LINE`-nál hosszabb, az alapérték rövidítve (`…`).
fn property_text(style: PropStyle, p: &Property) -> String {
    let flags = format!(
        "{}{}",
        if p.readonly { " [readonly]" } else { "" },
        if p.is_static { " [static]" } else { "" }
    );
    let base = typed_name(style, p);
    let Some(default) = p.default.as_deref() else {
        return format!("{base}{flags}");
    };
    let full = format!("{base} = {default}{flags}");
    if full.chars().count() <= LONG_LINE {
        return full;
    }
    let one: String = default
        .chars()
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    let room = LONG_LINE.saturating_sub(base.chars().count() + flags.chars().count() + 3);
    let cut: String = one.chars().take(room.max(12)).collect();
    format!("{base} = {cut}…{flags}")
}

/// A JS / Vue prop-lista helye a fejsorban: ` L8` (a `defineProps` sora), több soros deklarációnál ` L8-12`. Más
/// nyelv tulajdonságainál (és ha nem minden elem prop) üres: ott a tulajdonság a saját deklarációja.
fn props_place(own: &[&Property]) -> String {
    if own.is_empty() || !own.iter().all(|p| p.js) {
        return String::new();
    }
    let first = own.iter().map(|p| p.line).min().unwrap_or(0);
    let last = own.iter().map(|p| p.line).max().unwrap_or(0);
    match (first, last) {
        (0, _) => String::new(),
        (first, last) if first == last => format!(" L{first}"),
        (first, last) => format!(" L{first}-{last}"),
    }
}

/// A konténer tulajdonságai a fájl nyelvének alakjában (`compact`, vagy nem PHP nyelv: 4 fölött tördelt sorban).
pub(super) fn properties(s: &mut String, g: &FileGraph, c: &Container, compact: bool) {
    let style = PropStyle::of(&g.file);
    let own: Vec<&Property> = g
        .properties
        .iter()
        .filter(|p| g.owns(c, p.container.as_deref(), p.line))
        .collect();
    let items: Vec<String> = own.iter().map(|p| property_text(style, p)).collect();
    if items.is_empty() {
        return;
    }
    let head = format!("  properties ({}){}:", items.len(), props_place(&own));
    // a nem PHP nyelvek rövid `név: típus` elemei mindig tördelt sorba kerülnek (egy dataclass 10+ mezője 1-2 sor)
    if (compact || style != PropStyle::Php) && items.len() > 4 {
        wrapped(s, &format!("{head} "), &items);
    } else {
        writeln!(s, "{head}").unwrap();
        for item in items {
            writeln!(s, "    {item}").unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prop(name: &str, type_hint: Option<&str>) -> Property {
        Property {
            container: Some("User".to_owned()),
            name: name.to_owned(),
            line: 1,
            type_hint: type_hint.map(str::to_owned),
            visibility: "public".to_owned(),
            is_static: false,
            readonly: false,
            doc: None,
            default: None,
            js: false,
        }
    }

    #[test]
    fn a_js_prop_list_carries_its_line_and_other_properties_do_not() {
        let mut title = prop("title", Some("string"));
        title.js = true;
        title.line = 8;
        let mut size = prop("size", Some("number"));
        size.js = true;
        size.line = 8;
        assert_eq!(props_place(&[&title, &size]), " L8");
        size.line = 10;
        assert_eq!(props_place(&[&title, &size]), " L8-10");
        // PHP / más nyelv: nincs hely a fejsorban
        let plain = prop("name", Some("str"));
        assert_eq!(props_place(&[&plain]), "");
        assert_eq!(props_place(&[&title, &plain]), "");
        assert_eq!(props_place(&[]), "");
    }

    #[test]
    fn the_property_style_follows_the_file_extension() {
        assert_eq!(PropStyle::of("app/Models/User.php"), PropStyle::Php);
        assert_eq!(PropStyle::of("resources/views/a.blade.php"), PropStyle::Php);
        assert_eq!(PropStyle::of("models/user.py"), PropStyle::Typed);
        assert_eq!(PropStyle::of("src/User.TS"), PropStyle::Typed);
        assert_eq!(PropStyle::of("pkg/user.go"), PropStyle::Go);
        assert_eq!(PropStyle::of("noext"), PropStyle::Php);
    }

    #[test]
    fn properties_are_written_in_the_language_style() {
        let typed = prop("name", Some("str"));
        let bare = prop("tags", None);
        assert_eq!(property_text(PropStyle::Php, &typed), "str $name");
        assert_eq!(property_text(PropStyle::Php, &bare), "mixed $tags");
        assert_eq!(property_text(PropStyle::Typed, &typed), "name: str");
        assert_eq!(property_text(PropStyle::Typed, &bare), "tags");
        assert_eq!(property_text(PropStyle::Go, &typed), "name str");
        // a Swift property wrapper elöl marad
        let state = prop("newTitle", Some("@State String"));
        assert_eq!(
            property_text(PropStyle::Typed, &state),
            "@State newTitle: String"
        );
        let stored = prop("counts", Some("@AppStorage(\"a b\") @Lazy [String: Int]"));
        assert_eq!(
            property_text(PropStyle::Typed, &stored),
            "@AppStorage(\"a b\") @Lazy counts: [String: Int]"
        );
        assert_eq!(
            property_text(PropStyle::Typed, &prop("env", Some("@Environment"))),
            "@Environment env"
        );
        let mut flagged = prop("size", Some("number"));
        flagged.default = Some("3".to_owned());
        flagged.readonly = true;
        assert_eq!(
            property_text(PropStyle::Typed, &flagged),
            "size: number = 3 [readonly]"
        );
    }
}
