//! The `trace` command's switches: `callgraph trace <target> [--project <alias|dir>]` (the task slice of a route,
//! controller action or page). A separate file so `args.rs` only grows by a line or two.

use crate::error::{CallgraphError, Result};

use super::CliArgs;

/// The command usage (shared by the CLI and the error message).
pub(crate) fn trace_usage() -> &'static str {
    crate::t!(
        "callgraph trace <target> [--effects [--full] | --to <B> | --budget [N]] [--depth N] [--project <alias|dir>]  (one compact chain, at most 30 lines: route -> middleware -> controller action -> FormRequest rules -> models -> Inertia page and its props -> child components; target: route::name, route:GET:/uri, a URI, Controller::method, file::method, Pages/X.vue, livewire:counter or filament:posts; --effects: the side effects the target can cause (db, event, queue, mail, http, cache, files, log) with file:line, depth 5 by default, at most 8; --to <B>: the call path (repeat --to: one tree connecting all targets, --full lifts its 25 lines) from the target to B with file:line per step, B's own effects, alternatives and the nearest reached methods if none, depth 6 by default, at most 8; B may be an effect kind (http, mail, \"db write\"): the path to each such call site; --budget [N]: what to read to change the target within ~N tokens, 600 by default: its body, callers with call sites, callee signatures, event/job wiring, tests)",
        "callgraph trace <cél> [--effects [--full] | --to <B> | --budget [N]] [--depth N] [--project <alias|mappa>]  (egy tömör lánc, legfeljebb 30 sor: route -> middleware -> controller-akció -> FormRequest-szabályok -> modellek -> Inertia-oldal és props-ai -> gyerek-komponensek; cél: route::név, route:GET:/uri, egy URI, Controller::metódus, fájl::metódus, Pages/X.vue, livewire:counter vagy filament:posts; --effects: a cél mellékhatásai (db, event, queue, mail, http, cache, files, log) fájl:sorral, alapból 5 mély, legfeljebb 8; --to <B>: a hívás-út (több --to: egy fa, amely mindet összeköti, a --full feloldja a 25 sort) a céltól B-ig lépésenként fájl:sorral, a B saját hatásaival, alternatívákkal, út híján a legközelebb elért metódusokkal, alapból 6 mély, legfeljebb 8; a B hatás-fajta is lehet (http, mail, \"db write\"): út minden ilyen hívási helyig; --budget [N]: mit olvass a cél módosításához kb. N tokenben, alapból 600: a törzse, a hívók hívási helyekkel, a hívottak aláírása, event/job bekötés, tesztek)"
    )
}

/// A `--effects` hívásmélysége: alapértelmezett és felső határ (a `--to`-é: `crate::algo::path`).
const DEFAULT_DEPTH: usize = crate::algo::effects::DEFAULT_DEPTH;
const MAX_DEPTH: usize = 8;

/// `trace <target> [--effects | --to <B>] [--depth N] [--project <alias|dir>]`.
pub(crate) fn parse_trace(args: &[String]) -> Result<CliArgs> {
    let usage = || CallgraphError::Usage(trace_usage().into());
    let mut target: Option<String> = None;
    let mut project = None;
    let mut effects = false;
    let mut to: Option<String> = None;
    let mut extra_to: Vec<String> = Vec::new();
    let mut depth: Option<usize> = None;
    let mut budget: Option<usize> = None;
    let mut full = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" if i + 1 < args.len() => {
                project = Some(args[i + 1].clone());
                i += 1;
            }
            x if x.starts_with("--project=") => project = Some(x["--project=".len()..].to_owned()),
            "--effects" => effects = true,
            "--full" => full = true,
            "--to" if i + 1 < args.len() && to.is_none() => {
                to = Some(args[i + 1].trim().to_owned());
                i += 1;
            }
            x if x.starts_with("--to=") && to.is_none() => {
                to = Some(x["--to=".len()..].trim().to_owned());
            }
            // a második, harmadik `--to`: az összekötő fa további végpontjai
            "--to" if i + 1 < args.len() && to.is_some() && !args[i + 1].trim().is_empty() => {
                extra_to.push(args[i + 1].trim().to_owned());
                i += 1;
            }
            x if x.starts_with("--to=")
                && to.is_some()
                && !x["--to=".len()..].trim().is_empty() =>
            {
                extra_to.push(x["--to=".len()..].trim().to_owned());
            }
            // a szám elhagyható: `--budget` önmagában az alapérték
            "--budget" => {
                let next = args
                    .get(i + 1)
                    .and_then(|value| value.parse::<usize>().ok());
                if next.is_some() {
                    i += 1;
                }
                budget = Some(next.unwrap_or(crate::algo::context::DEFAULT_BUDGET));
            }
            x if x.starts_with("--budget=") => {
                budget = Some(x["--budget=".len()..].parse().map_err(|_| usage())?);
            }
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
    // a `--to` és az `--effects` kizárják egymást; a `--depth` valamelyikhez tartozik; a 0 értelmetlen, a túl
    // nagy a felső határra szorul
    let clash = if to.as_deref().is_some_and(str::is_empty) {
        Some(crate::t!(
            "--to <B> expects a target",
            "a --to <B> egy célt vár"
        ))
    } else if to.is_some() && effects {
        Some(crate::t!(
            "--to <B> and --effects exclude each other: run them as two calls",
            "a --to <B> és az --effects kizárja egymást: két külön hívás"
        ))
    } else if budget.is_some() && (effects || to.is_some() || depth.is_some()) {
        Some(crate::t!(
            "--budget [N] stands alone: no --effects, --to <B> or --depth with it",
            "a --budget [N] magában áll: nincs mellette --effects, --to <B> vagy --depth"
        ))
    } else if budget == Some(0) || depth == Some(0) {
        Some(crate::t!(
            "--budget and --depth expect 1 or more",
            "a --budget és a --depth legalább 1"
        ))
    } else if depth.is_some() && !effects && to.is_none() {
        Some(crate::t!(
            "--depth N needs --effects or --to <B>",
            "a --depth N mellé --effects vagy --to <B> kell"
        ))
    } else if full && !effects && extra_to.is_empty() {
        Some(crate::t!(
            "--full needs --effects; try: callgraph trace <target> --effects --full",
            "a --full mellé --effects kell; így: callgraph trace <cél> --effects --full"
        ))
    } else {
        None
    };
    if let Some(reason) = clash {
        return Err(CallgraphError::Usage(format!(
            "{reason} (callgraph help trace)"
        )));
    }
    let effects = effects.then(|| depth.unwrap_or(DEFAULT_DEPTH).min(MAX_DEPTH));
    let to = to.map(|b| {
        (
            b,
            depth
                .unwrap_or(crate::algo::path::DEFAULT_DEPTH)
                .min(crate::algo::path::MAX_DEPTH),
        )
    });
    let budget = budget.map(|tokens| tokens.min(crate::algo::context::MAX_BUDGET));
    Ok(CliArgs::Trace {
        target,
        project,
        effects,
        to,
        extra_to,
        budget,
        full,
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
                effects: None,
                to: None,
                extra_to: vec![],
                budget: None,
                full: false
            }
        );
        assert_eq!(
            parse_trace(&s(&["--project=/x", "EventController::show"])).unwrap(),
            CliArgs::Trace {
                target: "EventController::show".into(),
                project: Some("/x".into()),
                effects: None,
                extra_to: vec![],
                to: None,
                budget: None,
                full: false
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
            &["a", "--to"],
            &["a", "--to", "b", "--effects"],
            &["a", "--to", "b", "--depth", "0"],
            &["a", "--to="],
            &["a", "--budget", "0"],
            &["a", "--budget", "5", "--effects"],
            &["a", "--budget=x"],
            &["a", "--full"],
            &["a", "--to", "b", "--full"],
            &["a", "--budget", "--depth", "2"],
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
        assert_eq!(depth(&["X::y", "--effects"]), Some(5));
        assert_eq!(depth(&["X::y", "--effects", "--depth", "2"]), Some(2));
        assert_eq!(depth(&["--depth=99", "X::y", "--effects"]), Some(8));
    }

    #[test]
    fn to_parses_the_second_endpoint_with_depth_six_by_default_capped_at_eight() {
        let to = |args: &[&str]| match parse_trace(&s(args)).unwrap() {
            CliArgs::Trace { to, effects, .. } => {
                assert_eq!(effects, None);
                to
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(to(&["A::x", "--to", "B::y"]), Some(("B::y".into(), 6)));
        assert_eq!(
            to(&["A::x", "--to=B::y", "--depth", "3"]),
            Some(("B::y".into(), 3))
        );
        assert_eq!(
            to(&["--depth=99", "A::x", "--to", "B::y"]),
            Some(("B::y".into(), 8))
        );
    }

    #[test]
    fn budget_takes_an_optional_number() {
        let budget = |args: &[&str]| match parse_trace(&s(args)).unwrap() {
            CliArgs::Trace { budget, .. } => budget,
            other => panic!("{other:?}"),
        };
        assert_eq!(budget(&["X::y"]), None);
        assert_eq!(budget(&["X::y", "--budget"]), Some(600));
        assert_eq!(budget(&["X::y", "--budget", "300"]), Some(300));
        assert_eq!(budget(&["--budget=900", "X::y"]), Some(900));
        assert_eq!(budget(&["--budget", "X::y"]), Some(600));
        assert_eq!(budget(&["X::y", "--budget", "999999"]), Some(4000));
    }

    #[test]
    fn a_repeated_to_collects_the_extra_targets_and_allows_full() {
        let parsed = parse_trace(&s(&[
            "A::x",
            "--to",
            "B::y",
            "--to=C::z",
            "--to",
            "D::w",
            "--full",
        ]))
        .unwrap();
        match parsed {
            CliArgs::Trace {
                to,
                extra_to,
                full,
                effects,
                ..
            } => {
                assert_eq!(to, Some(("B::y".into(), 6)));
                assert_eq!(extra_to, vec!["C::z".to_owned(), "D::w".to_owned()]);
                assert!(full && effects.is_none());
            }
            other => panic!("{other:?}"),
        }
        // egy cél mellett a `--full` továbbra is hiba; üres második cél, `--effects` mellett több cél is
        for bad in [
            &["A::x", "--to", "B::y", "--full"][..],
            &["A::x", "--to", "B::y", "--to", ""],
            &["A::x", "--to", "B::y", "--to", "C::z", "--effects"],
        ] {
            assert!(parse_trace(&s(bad)).is_err(), "{bad:?}");
        }
    }
}
