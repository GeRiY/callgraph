//! Az egész osztály nem használt: nincs hivatkozás az osztályra a saját fájlján kívülről (import, `new`, `X::`,
//! `X::class`, típusjelzés, öröklés, a nevét tartalmazó string), egyik metódusát sem hívják, és nem keretrendszer-osztály.

use std::collections::{HashMap, HashSet};

use crate::algo::project::Project;

/// Az azonosító-szerű darabok (kisbetűvel) egy szövegből: a `\`, `:`, `>`, `$`, szóköz … elválaszt.
fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Kisbetűs osztálynév → a fájlok sorszámai (a `facts` listában), amelyek hivatkoznak rá. Csak a `classes` nevei.
pub(super) fn references(
    project: &Project<'_>,
    classes: &HashSet<String>,
) -> HashMap<String, HashSet<usize>> {
    let mut found: HashMap<String, HashSet<usize>> = HashMap::new();
    let mut note = |text: &str, index: usize| {
        for token in tokens(text) {
            if classes.contains(&token) {
                found.entry(token).or_default().insert(index);
            }
        }
    };
    for (index, (_, graph)) in project.facts.iter().enumerate() {
        for (alias, full) in graph.imports.parts().0 {
            note(alias, index);
            note(full, index);
        }
        for container in &graph.containers {
            for parent in [&container.extends, &container.implements, &container.traits]
                .into_iter()
                .flatten()
                .flatten()
            {
                note(parent, index);
            }
        }
        for method in &graph.methods {
            for param in &method.params {
                note(param, index);
            }
            if let Some(ret) = &method.return_type {
                note(ret, index);
            }
        }
        for call in &graph.calls {
            note(&call.target, index);
            if let Some(resolved) = &call.resolved {
                note(resolved, index);
            }
        }
        for lit in &graph.strings {
            // mondat nem hivatkozás; az osztálynév-string (`App\Billing\X`, `X@m`) igen
            if !lit.value.contains(' ') {
                note(&lit.value, index);
            }
        }
    }
    found
}
