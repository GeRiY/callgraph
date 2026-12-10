//! Swift hívás-kategorizálás (Chain of Responsibility a `core::Chain`-en): parser-független `CallInfo`-ból.

use std::collections::{HashMap, HashSet};

use super::known::{
    NATIVE_FUNCTIONS, NATIVE_METHODS, NATIVE_TYPES, SWIFTDATA_MODIFIERS, SWIFTDATA_TYPES,
    SWIFTUI_FUNCTIONS, SWIFTUI_MODIFIERS, SWIFTUI_VIEWS, is_in,
};
use crate::core::{Chain, Rule};

/// Egy hívás leírása a kategorizáláshoz.
#[derive(Debug, Clone, Default)]
pub(crate) struct CallInfo {
    /// A hívott név (az utolsó tag): `padding`, `load`, `Text`.
    pub name: String,
    /// Tag-hívás (`a.b()`, `.padding()`), nem puszta azonosító.
    pub member: bool,
    /// A lánc bal szélső azonosítója (`viewModel.load()` → `viewModel`; `JSONDecoder().decode` → `JSONDecoder`).
    pub root: Option<String>,
    /// A fogadó `self` / `Self`.
    pub on_self: bool,
    /// A fogadó maga is hívás vagy implicit tag (módosító-lánc: `Text("a").font(.x)`, `.padding()`).
    pub chained: bool,
    /// A hívás egy nézet `body`-jában / `some View` computed property-ben van.
    pub in_view: bool,
    /// A fogadó deklarált típusa, ha a deklarációból kiderül (`@Environment(\.modelContext) var context` →
    /// `ModelContext`).
    pub recv_type: Option<String>,
    /// Függvényszerű nagybetűs hívás (`Text(L("key"))`): egy másik hívás címke nélküli argumentuma, csupa címke
    /// nélküli argumentummal és trailing closure nélkül — a nézet-példányosítás (`Row(item: x)`) nem ilyen.
    pub fn_like: bool,
}

/// A fájl ismert nevei: a típusok (nézet-e) és a fájlban definiált függvények.
#[derive(Debug, Default)]
pub(crate) struct FileSymbols {
    /// Típusnév → SwiftUI-nézet-e.
    pub types: HashMap<String, bool>,
    /// A fájlban definiált függvény- és metódusnevek.
    pub functions: HashSet<String>,
    /// A fájlban deklarált protokollok.
    pub protocols: HashSet<String>,
    /// Típus (rövid név, extension-nél az alap típus) → a property-jei: név → típusnév (`vm` → `ChatViewModel`).
    pub props: HashMap<String, HashMap<String, String>>,
    /// Típus (rövid név, extension-nél az alap típus) → a metódusainak nevei: a metódus-hivatkozás és a
    /// tulajdonság-olvasás (`vm.save` / `vm.title`) megkülönböztetéséhez.
    pub methods: HashMap<String, HashSet<String>>,
}

/// A kategorizáló bemenete: a hívás és a fájl szimbólumai.
pub(crate) struct CategorizeInput<'a> {
    pub call: &'a CallInfo,
    pub symbols: &'a FileSymbols,
}

type SwiftRule = dyn for<'a> Rule<CategorizeInput<'a>, Output = &'static str> + Send + Sync;

/// A hívás-kategorizáló lánc (az első illeszkedő szabály dönt; tartalék: `external_call`).
pub(crate) struct Categorizer {
    chain: Chain<SwiftRule, &'static str>,
}

impl Default for Categorizer {
    fn default() -> Self {
        Self {
            chain: Chain::new(
                vec![
                    Box::new(Internal),
                    Box::new(SwiftData),
                    Box::new(Constructor),
                    Box::new(FreeFunction),
                    Box::new(Modifier),
                    Box::new(NativeMember),
                ],
                "external_call",
            ),
        }
    }
}

impl Categorizer {
    /// A hívás kategóriája.
    pub(crate) fn categorize(&self, call: &CallInfo, symbols: &FileSymbols) -> &'static str {
        self.chain.resolve(&CategorizeInput { call, symbols })
    }
}

fn is_type_name(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

/// `self.x()` vagy a fájlban definiált függvény puszta hívása → `internal_helper`. A nagybetűs név is az, ha a
/// fájl `func`-ként deklarálja és nem típus (`func L(_ key: String)` → `L("key")` hívás, nem nézet).
struct Internal;
impl Rule<CategorizeInput<'_>> for Internal {
    type Output = &'static str;
    fn apply(&self, i: &CategorizeInput<'_>) -> Option<&'static str> {
        let c = i.call;
        let local = i.symbols.functions.contains(&c.name);
        let not_type = !i.symbols.types.contains_key(&c.name);
        ((c.on_self && local) || (!c.member && not_type && local)).then_some("internal_helper")
    }
}

/// SwiftData: `ModelContext` / `ModelContainer` fogadón hívott metódus (`context.insert(item)`), a típusok
/// konstruktora (`FetchDescriptor<Item>()`) és a `.modelContainer(for:)` módosító → `swiftdata_api`.
struct SwiftData;
impl Rule<CategorizeInput<'_>> for SwiftData {
    type Output = &'static str;
    fn apply(&self, i: &CategorizeInput<'_>) -> Option<&'static str> {
        let c = i.call;
        let user_type = i.symbols.types.contains_key(&c.name);
        let typed_receiver = c
            .recv_type
            .as_deref()
            .is_some_and(|t| is_in(SWIFTDATA_TYPES, t));
        let constructor = !c.member && !user_type && is_in(SWIFTDATA_TYPES, &c.name);
        let modifier = c.member && is_in(SWIFTDATA_MODIFIERS, &c.name);
        (typed_receiver || constructor || modifier).then_some("swiftdata_api")
    }
}

/// Típus-konstruktor (`Text("a")`, `Todo(...)`, `TodoRow(...)`).
struct Constructor;
impl Rule<CategorizeInput<'_>> for Constructor {
    type Output = &'static str;
    fn apply(&self, i: &CategorizeInput<'_>) -> Option<&'static str> {
        let c = i.call;
        if c.member || !is_type_name(&c.name) {
            return None;
        }
        Some(match i.symbols.types.get(&c.name) {
            Some(true) => "component_use",
            Some(false) => "instantiation",
            None if is_in(SWIFTUI_VIEWS, &c.name) => "swiftui_view",
            None if is_in(NATIVE_TYPES, &c.name) => "native_swift",
            // ismeretlen, függvényszerű hívás (`Text(L("key"))`): függvény, nem nézet (`FreeFunction`)
            None if c.fn_like => return None,
            None if c.in_view => "component_use",
            None => "instantiation",
        })
    }
}

/// Puszta, kisbetűs függvényhívás (nem a fájlban definiált).
struct FreeFunction;
impl Rule<CategorizeInput<'_>> for FreeFunction {
    type Output = &'static str;
    fn apply(&self, i: &CategorizeInput<'_>) -> Option<&'static str> {
        let c = i.call;
        if c.member {
            return None;
        }
        Some(if is_in(SWIFTUI_FUNCTIONS, &c.name) {
            "swiftui_api"
        } else if is_in(NATIVE_FUNCTIONS, &c.name) {
            "native_swift"
        } else {
            "global_helper"
        })
    }
}

/// SwiftUI-módosító: ismert név egy lánc / implicit tag / SwiftUI-nézet / nézet-törzs fogadón.
struct Modifier;
impl Rule<CategorizeInput<'_>> for Modifier {
    type Output = &'static str;
    fn apply(&self, i: &CategorizeInput<'_>) -> Option<&'static str> {
        let c = i.call;
        let view_root = c
            .root
            .as_deref()
            .is_some_and(|r| is_in(SWIFTUI_VIEWS, r) || i.symbols.types.get(r) == Some(&true));
        (is_in(SWIFTUI_MODIFIERS, &c.name) && (c.chained || view_root || c.in_view))
            .then_some("swiftui_modifier")
    }
}

/// Natív típus statikus / példány-metódusa, vagy ismert stdlib-metódus bármilyen fogadón.
struct NativeMember;
impl Rule<CategorizeInput<'_>> for NativeMember {
    type Output = &'static str;
    fn apply(&self, i: &CategorizeInput<'_>) -> Option<&'static str> {
        let c = i.call;
        let native_root = c
            .root
            .as_deref()
            .is_some_and(|r| is_in(NATIVE_TYPES, r) && !i.symbols.types.contains_key(r));
        let own_method = c.on_self && i.symbols.functions.contains(&c.name);
        (!own_method && (native_root || is_in(NATIVE_METHODS, &c.name))).then_some("native_swift")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols() -> FileSymbols {
        let mut s = FileSymbols::default();
        s.types.insert("TodoRow".into(), true);
        s.types.insert("Todo".into(), false);
        s.functions.insert("save".into());
        s
    }

    fn cat(call: CallInfo) -> &'static str {
        Categorizer::default().categorize(&call, &symbols())
    }

    fn bare(name: &str) -> CallInfo {
        CallInfo {
            name: name.into(),
            ..CallInfo::default()
        }
    }

    fn member(root: &str, name: &str) -> CallInfo {
        CallInfo {
            name: name.into(),
            member: true,
            root: Some(root.into()),
            on_self: root == "self",
            ..CallInfo::default()
        }
    }

    #[test]
    fn local_functions_are_internal() {
        assert_eq!(cat(bare("save")), "internal_helper");
        assert_eq!(cat(member("self", "save")), "internal_helper");
    }

    #[test]
    fn constructors_by_kind() {
        assert_eq!(cat(bare("TodoRow")), "component_use");
        assert_eq!(cat(bare("Todo")), "instantiation");
        assert_eq!(cat(bare("VStack")), "swiftui_view");
        assert_eq!(cat(bare("UUID")), "native_swift");
        assert_eq!(cat(bare("Unknown")), "instantiation");
        let in_view = CallInfo {
            in_view: true,
            ..bare("Unknown")
        };
        assert_eq!(cat(in_view), "component_use");
    }

    #[test]
    fn a_capitalized_function_call_is_not_a_view() {
        // a fájl `func L(_:)`-t deklarál: a nézet-törzsben is függvényhívás
        let mut own = symbols();
        own.functions.insert("L".into());
        let in_view = CallInfo {
            in_view: true,
            ..bare("L")
        };
        assert_eq!(
            Categorizer::default().categorize(&in_view, &own),
            "internal_helper"
        );
        // másik fájlban deklarált `L`: `Text(L("key"))` függvényszerű argumentum → függvény, nem komponens
        let fn_like = CallInfo {
            in_view: true,
            fn_like: true,
            ..bare("L")
        };
        assert_eq!(cat(fn_like), "global_helper");
        // az ismert nézet-típus függvényszerű alakban is komponens
        let row = CallInfo {
            in_view: true,
            fn_like: true,
            ..bare("TodoRow")
        };
        assert_eq!(cat(row), "component_use");
    }

    #[test]
    fn free_functions() {
        assert_eq!(cat(bare("print")), "native_swift");
        assert_eq!(cat(bare("withAnimation")), "swiftui_api");
        assert_eq!(cat(bare("helper")), "global_helper");
    }

    #[test]
    fn members() {
        let chained = CallInfo {
            chained: true,
            ..member("Text", "padding")
        };
        assert_eq!(cat(chained), "swiftui_modifier");
        assert_eq!(cat(member("DispatchQueue", "async")), "native_swift");
        assert_eq!(cat(member("todos", "append")), "native_swift");
        assert_eq!(cat(member("viewModel", "load")), "external_call");
    }
}
