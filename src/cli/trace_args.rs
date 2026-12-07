//! The `trace` command's switches: `callgraph trace <target> [--project <alias|dir>]` (the task slice of a route,
//! controller action or page). A separate file so `args.rs` only grows by a line or two.

use crate::error::{CallgraphError, Result};

use super::CliArgs;

/// The command usage (shared by the CLI and the error message).
pub(crate) fn trace_usage() -> &'static str {
    crate::t!(
        "callgraph trace <target> [--effects [--depth N]] [--project <alias|dir>]  (one compact chain, at most 30 lines: route -> middleware -> controller action -> FormRequest rules -> models -> Inertia page and its props -> child components; target: route::name, route:GET:/uri, a URI, Controller::method, file::method, Pages/X.vue, livewire:counter or filament:posts; --effects: the side effects the target can cause (db, event, queue, mail, http, cache, files, log) with file:line, depth 4 by default, at most 8)",
        "callgraph trace <cél> [--effects [--depth N]] [--project <alias|mappa>]  (egy tömör lánc, legfeljebb 30 sor: route -> middleware -> controller-akció -> FormRequest-szabályok -> modellek -> Inertia-oldal és props-ai -> gyerek-komponensek; cél: route::név, route:GET:/uri, egy URI, Controller::metódus, fájl::metódus, Pages/X.vue, livewire:counter vagy filament:posts; --effects: a cél mellékhatásai (db, event, queue, mail, http, cache, files, log) fájl:sorral, alapból 4 mély, legfeljebb 8)"
    )
}

/// A `--effects` hívásmélysége: alapértelmezett és felső határ.
const DEFAULT_DEPTH: usize = 4;
const MAX_DEPTH: usize = 8;

/// `trace <target> [--effects [--depth N]] [--project <alias|dir>]`.
pub(crate) fn parse_trace(args: &[String]) -> Result<CliArgs> {
    let usage = || CallgraphError::Usage(trace_usage().into());
    let mut target: Option<String> = None;
    let mut project = None;
    let mut effects = false;
    let mut depth: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" if i + 1 < args.len() => {
                project = Some(args[i + 1].clone());
                i += 1;
            }
            x if x.starts_with("--project=") => project = Some(x["--project=".len()..].to_owned()),
            "--effects" => effects = true,
            "--depth" if i + 1 < args.len() => {
                depth = Some(args[i + 1].parse().map_err(|_| usage())?);
                i += 1;
            }
            x if x.starts_with("--depth=") => {
                depth = Some(x["--depth=".len()..].parse().map_err(|_| usage())?);
            }
            x if x.starts_with('-') => return Err(usage()),
            x if target.is_none() && !x.trim().is_empty() => target = Some(x.trim().to_owned()),
            _ => return Err(usage()),
        }
        i += 1;
    }
    let Some(target) = target else {
        return Err(usage());
    };
    if project.as_deref().is_some_and(str::is_empty) {
        return Err(usage());
    }
    // a `--depth` csak a `--effects`-hez tartozik; a 0 értelmetlen, a túl nagy a felső határra szorul
    if depth.is_some() && !effects || depth == Some(0) {
        return Err(usage());
    }
    let effects = effects.then(|| depth.unwrap_or(DEFAULT_DEPTH).min(MAX_DEPTH));
    Ok(CliArgs::Trace {
        target,
        project,
        effects,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn parses_target_and_project() {
        assert_eq!(
            parse_trace(&s(&["route::password.reset"])).unwrap(),
            CliArgs::Trace {
                target: "route::password.reset".into(),
                project: None,
                effects: None
            }
        );
        assert_eq!(
            parse_trace(&s(&["--project=/x", "EventController::show"])).unwrap(),
            CliArgs::Trace {
                target: "EventController::show".into(),
                project: Some("/x".into()),
                effects: None
            }
        );
        for bad in [
            &[][..],
            &["a", "b"],
            &["--all"],
            &["a", "--project"],
            &["a", "--depth", "3"],
            &["a", "--effects", "--depth", "0"],
            &["a", "--effects", "--depth", "x"],
            &[" "],
        ] {
            assert!(parse_trace(&s(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn effects_depth_defaults_to_four_and_is_capped_at_eight() {
        let depth = |args: &[&str]| match parse_trace(&s(args)).unwrap() {
            CliArgs::Trace { effects, .. } => effects,
            other => panic!("{other:?}"),
        };
        assert_eq!(depth(&["X::y", "--effects"]), Some(4));
        assert_eq!(depth(&["X::y", "--effects", "--depth", "2"]), Some(2));
        assert_eq!(depth(&["--depth=99", "X::y", "--effects"]), Some(8));
    }
}
