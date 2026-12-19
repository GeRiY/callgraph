//! PHP attribútumok (`#[Test]`, `#[Dataset('x', limit: 3)]`): a deklarációhoz kötött, forrásszöveg szerinti adatok.

use serde::{Deserialize, Serialize};

/// Egy attribútum-argumentum: a forrásszöveg szó szerint (nincs kiértékelés), a név a névvel hívottnál.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttrArg {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub value: String,
}

/// Egy attribútum: a leírt név, a `use` / névtér szerint feloldott teljes név, az argumentumok és a sor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribute {
    pub name: String,
    pub fqn: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<AttrArg>,
    pub line: u32,
}

/// Egy deklaráció attribútumai. `kind`: `class` (osztály / interfész / trait / enum), `method` (függvény is),
/// `property`, `param` (ilyenkor `param` a `$változó`, a `name` / `line` a tartalmazó metódusé).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttrSite {
    pub kind: String,
    pub container: Option<String>,
    pub name: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    pub attributes: Vec<Attribute>,
}

/// Egy paraméter attribútumai a metódus JSON-bejegyzésében (`paramAttributes`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParamAttrs<'a> {
    pub param: &'a str,
    pub attributes: &'a [Attribute],
}

/// A `#[Test]` attribútum rövid neve (PHPUnit `PHPUnit\Framework\Attributes\Test` vagy bármely `…\Test`).
pub fn is_test_attribute(a: &Attribute) -> bool {
    a.fqn.rsplit('\\').next() == Some("Test")
}

/// Az attribútumok tömör sora: `#[Test] #[Dataset('a', limit: 3)]`, legfeljebb `max` karakter (`…` a vágásnál).
pub fn compact(attrs: &[Attribute], max: usize) -> String {
    let mut out = String::new();
    for a in attrs {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str("#[");
        out.push_str(&a.name);
        if !a.args.is_empty() {
            let args: Vec<String> = a
                .args
                .iter()
                .map(|x| match &x.name {
                    Some(n) => format!("{n}: {}", x.value),
                    None => x.value.clone(),
                })
                .collect();
            out.push_str(&format!("({})", args.join(", ")));
        }
        out.push(']');
    }
    let flat = out.replace('\n', " ");
    if flat.chars().count() > max {
        let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        flat
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attr(name: &str, args: Vec<AttrArg>) -> Attribute {
        Attribute {
            name: name.into(),
            fqn: format!("X\\{name}"),
            args,
            line: 1,
        }
    }

    #[test]
    fn compact_shows_named_args_and_caps_with_an_ellipsis() {
        let args = vec![
            AttrArg {
                name: None,
                value: "'a'".into(),
            },
            AttrArg {
                name: Some("limit".into()),
                value: "3".into(),
            },
        ];
        let attrs = vec![attr("Test", vec![]), attr("Dataset", args)];
        assert_eq!(compact(&attrs, 60), "#[Test] #[Dataset('a', limit: 3)]");
        assert_eq!(compact(&attrs, 10), "#[Test] #…");
    }

    #[test]
    fn test_attribute_matches_any_namespace() {
        assert!(is_test_attribute(&attr("Test", vec![])));
        assert!(!is_test_attribute(&attr("Testing", vec![])));
    }
}
