//! Teszt-segédek: kézzel épített, `App` névterű PHP-szerű fájl-gráfok (osztály + metódusok + feloldott hívások).

use crate::model::{Call, Container, FileGraph, FileGraphBuilder, Method};

/// Egy metódus: (név, sor, hívásai: (a hívott `App\B::y` alakban, a hívás sora)).
pub(super) type Def<'a> = (&'a str, u32, &'a [(&'a str, u32)]);

pub(super) fn container(name: &str) -> Container {
    Container {
        kind: "class".to_owned(),
        name: name.to_owned(),
        line: 1,
        end_line: 99,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    }
}

pub(super) fn method(container: Option<&str>, name: &str, line: u32, params: &[&str]) -> Method {
    Method {
        container: container.map(str::to_owned),
        name: name.to_owned(),
        line,
        end_line: Some(line + 2),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: None,
        params: params.iter().map(|p| (*p).to_owned()).collect(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

fn call(container: Option<&str>, caller: &str, target: &str, line: u32) -> Call {
    let short = target.rsplit("::").next().unwrap_or(target);
    Call::new("method_call", short, "external_call")
        .at(line)
        .within(container.map(str::to_owned), Some(caller.to_owned()))
        .resolved(Some(target.to_owned()))
}

/// Egy `App` névterű osztály a megadott metódusokkal.
pub(super) fn class(path: &str, name: &str, defs: &[Def<'_>]) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container(name));
    for (method_name, line, calls) in defs {
        builder.method(method(Some(name), method_name, *line, &[]));
        for (target, at) in *calls {
            builder.call(call(Some(name), method_name, target, *at));
        }
    }
    (path.to_owned(), builder.build())
}

/// Mint a `class`, de a `parent` (`App` névterű) osztályból származik.
pub(super) fn child(path: &str, name: &str, parent: &str, defs: &[Def<'_>]) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    let mut declared = container(name);
    declared.extends = Some(vec![format!("App\\{parent}")]);
    builder.container(declared);
    for (method_name, line, calls) in defs {
        builder.method(method(Some(name), method_name, *line, &[]));
        for (target, at) in *calls {
            builder.call(call(Some(name), method_name, target, *at));
        }
    }
    (path.to_owned(), builder.build())
}

/// Egy névtér nélküli, konténer nélküli függvény (globális segéd).
pub(super) fn function(
    path: &str,
    name: &str,
    line: u32,
    calls: &[(&str, u32)],
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.method(method(None, name, line, &[]));
    for (target, at) in calls {
        builder.call(call(None, name, target, *at));
    }
    (path.to_owned(), builder.build())
}

/// Egy osztály konstruktorral (`params`: `Típus $név` alakban) és egy `use` importtal minden típushoz.
pub(super) fn with_ctor(
    path: &str,
    name: &str,
    params: &[&str],
    imports: &[&str],
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container(name));
    builder.method(method(Some(name), "__construct", 5, params));
    for full in imports {
        let alias = full.rsplit('\\').next().unwrap_or(full);
        builder.import(alias.to_owned(), (*full).to_owned());
    }
    (path.to_owned(), builder.build())
}

/// A (út, gráf) párok a `CallGraph::build` bemenetéhez.
pub(super) fn borrowed(files: &[(String, FileGraph)]) -> Vec<(&str, &FileGraph)> {
    files
        .iter()
        .map(|(path, graph)| (path.as_str(), graph))
        .collect()
}
