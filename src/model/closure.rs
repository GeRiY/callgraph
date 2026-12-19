//! PHP-closure és nyíl-függvény csomópont: maga a csomópont egy `Method`-bejegyzés (`kind`: `closure`, Pest-tesztnél
//! `test`; a neve `<befoglaló>.{closure@<sor>}`, fájl-szinten `{closure@<sor>}`), ez a hozzá tartozó többletadat. A
//! JSON-ba nem kerül (a `FileGraph::closures` a kimenetben a `closures` tömb), a pack rekordjába igen.

use serde::{Deserialize, Serialize};

/// A closure-azonosító jelölője a névben: `{closure@14}`, azonos soron a másodiktól `{closure@14:2}`.
pub const CLOSURE_MARK: &str = "{closure@";

/// A név closure-csomópont neve-e (`register.{closure@14}`, `{closure@3}`, `m.{closure@4}.{closure@5}`).
pub fn is_closure_name(name: &str) -> bool {
    name.ends_with('}') && name.contains(CLOSURE_MARK)
}

/// A név utolsó closure-tagja (`register.{closure@14}` → `{closure@14}`); más névnél maga a név.
pub fn short_closure_name(name: &str) -> &str {
    name.rfind(CLOSURE_MARK).map_or(name, |at| &name[at..])
}

/// A `caller` a `holder` hívó (metódus / függvény / `__top__`) closure-leszármazottja-e: a closure hívásai a closure
/// saját nevén állnak, a befoglaló mégis „birtokolja” őket (ciklus-tények, útvonal-fájlok).
pub fn within_caller(caller: Option<&str>, holder: Option<&str>) -> bool {
    let Some(caller) = caller else { return false };
    let holder = holder.filter(|h| *h != "__top__").unwrap_or("");
    let rest = if holder.is_empty() {
        caller
    } else {
        match caller.strip_prefix(holder) {
            Some(rest) => match rest.strip_prefix('.') {
                Some(rest) => rest,
                None => return false,
            },
            None => return false,
        }
    };
    rest.starts_with(CLOSURE_MARK)
}

/// Egy closure / nyíl-függvény többletadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosureMeta {
    /// A `Method::container` párja (a befoglaló osztály).
    pub container: Option<String>,
    /// A `Method::name` párja: `register.{closure@14}`.
    pub name: String,
    /// A befoglaló szimbólum: metódus / függvény neve, `__top__` (fájl-szint), vagy a befoglaló closure teljes neve.
    pub enclosing: String,
    /// A closure kezdő oszlopa (1-alapú): azonos soron a sorrendet ez adja.
    pub column: u32,
    /// Nyíl-függvény (`fn () =>`), nem `function () {}`.
    pub arrow: bool,
    /// A `use (...)` változói (`$a`, `&$b`).
    #[serde(default)]
    pub uses: Vec<String>,
    /// A hívás, amelynek argumentuma: `factory(AppointmentService::class)`, `test('cancellation')`.
    #[serde(default)]
    pub label: Option<String>,
    /// Pest-szerep: `test` (`test()` / `it()`), `container` (`describe()`), `helper` (`beforeEach()`…).
    #[serde(default)]
    pub role: Option<String>,
}

impl ClosureMeta {
    /// A rövid azonosító (`{closure@14}`).
    pub fn short(&self) -> &str {
        short_closure_name(&self.name)
    }

    /// A kimeneten látszó név: a Pest-teszt leírása (`test('cancellation')`), különben a rövid azonosító.
    pub fn display(&self) -> &str {
        match (&self.role, &self.label) {
            (Some(role), Some(label)) if role == "test" => label,
            _ => self.short(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closure_names_and_ownership() {
        assert!(is_closure_name("{closure@3}"));
        assert!(is_closure_name("register.{closure@14:2}"));
        assert!(!is_closure_name("register"));
        assert_eq!(
            short_closure_name("m.{closure@4}.{closure@5}"),
            "{closure@5}"
        );
        assert!(within_caller(Some("m.{closure@4}"), Some("m")));
        assert!(within_caller(Some("{closure@4}"), Some("__top__")));
        assert!(within_caller(Some("{closure@4}"), None));
        assert!(!within_caller(Some("m"), Some("m")));
        assert!(!within_caller(Some("mm.{closure@4}"), Some("m")));
    }
}
