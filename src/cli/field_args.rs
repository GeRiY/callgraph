//! A `field` parancs kapcsolói: `callgraph field <Osztály>.<mező> [--project <alias|mappa>]` (egy PHP-osztály mezőjének
//! írásai / olvasásai, Laravel-modellnél minden érintési pontja, `crate::field`). Külön fájlban, hogy az `args.rs` csak egy-egy sorral bővüljön.

use crate::error::{CallgraphError, Result};
use crate::field::Target;

use super::CliArgs;

/// `field <Osztály>.<mező> [--project <alias|mappa>]`.
pub(crate) fn parse_field(args: &[String]) -> Result<CliArgs> {
    let usage = || CallgraphError::Usage(crate::field::usage().into());
    let mut target: Option<String> = None;
    let mut project = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" if i + 1 < args.len() => {
                project = Some(args[i + 1].clone());
                i += 1;
            }
            x if x.starts_with("--project=") => project = Some(x["--project=".len()..].to_owned()),
            x if x.starts_with('-') => return Err(usage()),
            x if target.is_none() => target = Some(x.trim().to_owned()),
            _ => return Err(usage()),
        }
        i += 1;
    }
    let Some(target) = target.filter(|target| Target::parse(target).is_some()) else {
        return Err(usage());
    };
    if project.as_deref().is_some_and(str::is_empty) {
        return Err(usage());
    }
    Ok(CliArgs::Field { target, project })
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
            parse_field(&s(&["Client.phone"])).unwrap(),
            CliArgs::Field {
                target: "Client.phone".into(),
                project: None
            }
        );
        assert_eq!(
            parse_field(&s(&["--project=/x", "App\\Models\\Client::phone"])).unwrap(),
            CliArgs::Field {
                target: "App\\Models\\Client::phone".into(),
                project: Some("/x".into())
            }
        );
        assert_eq!(
            parse_field(&s(&["Client.phone", "--project", "shop"])).unwrap(),
            CliArgs::Field {
                target: "Client.phone".into(),
                project: Some("shop".into())
            }
        );
        for bad in [
            &[][..],
            &["Client"],
            &["Client.phone", "Order.total"],
            &["--all"],
            &["Client.phone", "--project"],
            &["Client."],
            &["Client.phone", "--project="],
        ] {
            assert!(parse_field(&s(bad)).is_err(), "{bad:?}");
        }
    }
}
