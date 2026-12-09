//! A Vue outline `template()` blokkjának adat-sora: amit a template olvas, amit a komponens-tageknek átad, és a
//! propot elfedő script-lokális (`reads order.id, rows→row.sku,row.status · binds StatusBadge :status=order.status ·
//! order (local, shadows prop)`). A fájl forrásából számol (a gráfban nincs ilyen tény); legfeljebb két sor.

use crate::i18n::Lang;
use crate::lang::js::{Sfc, TemplateRead, TemplateReads, shadowed_props, template_reads};
use crate::model::FileGraph;

/// Legfeljebb ennyi olvasás, cikluson belüli lánc és komponens-kötés íródik ki (a többi `+N`).
const MAX_READS: usize = 10;
const MAX_LOOP_READS: usize = 4;
const MAX_BINDS: usize = 3;
/// Ennél hosszabb sornál a kötések külön sorba kerülnek.
const MAX_LINE: usize = 140;

/// A lista első `max` eleme, a többi helyén `+N`.
fn capped(mut items: Vec<String>, max: usize, separator: &str) -> String {
    let more = items.len().saturating_sub(max);
    items.truncate(max);
    if more > 0 {
        items.push(format!("+{more}"));
    }
    items.join(separator)
}

/// Az olvasások és kötések sorai (`    ` behúzással); a `shadowed` a propot elfedő helyi nevek.
fn render(found: &TemplateReads, shadowed: &[String], lang: Lang) -> String {
    let reads: Vec<String> = found
        .reads
        .iter()
        .map(|read| match read {
            TemplateRead::Plain(chain) => chain.clone(),
            TemplateRead::Loop {
                source,
                alias,
                members,
            } if members.is_empty() => format!("{source}→{alias}"),
            TemplateRead::Loop {
                source, members, ..
            } => format!("{source}→{}", capped(members.clone(), MAX_LOOP_READS, ",")),
        })
        .collect();
    let mut parts: Vec<String> = Vec::new();
    if !reads.is_empty() {
        let list = capped(reads, MAX_READS, ", ");
        parts.push(ltf!(lang, "reads {list}", "olvas {list}"));
    }
    // a template a helyi változót látja, nem az azonos nevű propot — csak ha olvassa is
    let read_roots: Vec<&str> = found
        .reads
        .iter()
        .map(|read| match read {
            TemplateRead::Plain(chain) => chain.as_str(),
            TemplateRead::Loop { source, .. } => source.as_str(),
        })
        .map(|chain| chain.split('.').next().unwrap_or(chain))
        .collect();
    for name in shadowed
        .iter()
        .filter(|name| read_roots.contains(&name.as_str()))
    {
        parts.push(ltf!(
            lang,
            "{name} (local, shadows prop)",
            "{name} (lokális, elfedi a propot)"
        ));
    }
    let binds = if found.binds.is_empty() {
        None
    } else {
        let list = capped(found.binds.clone(), MAX_BINDS, ", ");
        Some(ltf!(lang, "binds {list}", "átad {list}"))
    };
    let first = parts.join(" · ");
    match binds {
        None if first.is_empty() => String::new(),
        None => format!("    {first}\n"),
        Some(binds) if first.is_empty() => format!("    {binds}\n"),
        Some(binds) if first.chars().count() + binds.chars().count() > MAX_LINE => {
            format!("    {first}\n    {binds}\n")
        }
        Some(binds) => format!("    {first} · {binds}\n"),
    }
}

/// A `.vue` fájl `template()` blokkja alá kerülő sorok; üres, ha a fájl nem Vue, nem olvasható, vagy a template
/// semmit sem olvas.
pub(super) fn lines(g: &FileGraph, lang: Lang) -> String {
    if !g.file.to_ascii_lowercase().ends_with(".vue") {
        return String::new();
    }
    let Ok(text) = std::fs::read_to_string(&g.file) else {
        return String::new();
    };
    let sfc = Sfc::parse(&text);
    let functions: Vec<&str> = g
        .methods
        .iter()
        .filter(|method| method.kind.as_deref() != Some("template"))
        .map(|method| method.name.as_str())
        .collect();
    let Some(found) = template_reads(&text, &sfc, &functions) else {
        return String::new();
    };
    let props: Vec<&str> = g
        .properties
        .iter()
        .map(|property| property.name.as_str())
        .collect();
    render(&found, &shadowed_props(&text, &sfc, &props), lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TemplateReads {
        TemplateReads {
            reads: vec![
                TemplateRead::Plain("order.id".into()),
                TemplateRead::Plain("order.status".into()),
                TemplateRead::Loop {
                    source: "rows".into(),
                    alias: "row".into(),
                    members: vec!["row.sku".into(), "row.status".into()],
                },
                TemplateRead::Plain("cart.total".into()),
            ],
            binds: vec!["StatusBadge :status=order.status".into()],
        }
    }

    #[test]
    fn the_template_line_lists_reads_the_shadowing_local_and_binds() {
        let text = render(
            &sample(),
            &["order".to_owned(), "unread".to_owned()],
            Lang::En,
        );
        assert_eq!(
            text,
            "    reads order.id, order.status, rows→row.sku,row.status, cart.total · order (local, shadows prop) · binds StatusBadge :status=order.status\n"
        );
        let hu = render(&sample(), &["order".to_owned()], Lang::Hu);
        assert_eq!(
            hu,
            "    olvas order.id, order.status, rows→row.sku,row.status, cart.total · order (lokális, elfedi a propot) · átad StatusBadge :status=order.status\n"
        );
    }

    #[test]
    fn long_lists_are_capped_and_a_long_line_puts_the_binds_on_their_own_line() {
        let mut found = sample();
        found.reads = (0..14)
            .map(|at| TemplateRead::Plain(format!("form.field_number_{at}")))
            .collect();
        found.reads.push(TemplateRead::Loop {
            source: "items".into(),
            alias: "item".into(),
            members: Vec::new(),
        });
        let text = render(&found, &[], Lang::En);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].ends_with("form.field_number_9, +5"), "{text}");
        assert_eq!(lines[1], "    binds StatusBadge :status=order.status");
        // semmi olvasás, semmi kötés: nincs sor
        assert_eq!(render(&TemplateReads::default(), &[], Lang::En), "");
        // ciklus olvasott tag nélkül: a forrás és a ciklusváltozó
        let only = TemplateReads {
            reads: vec![found.reads[14].clone()],
            binds: Vec::new(),
        };
        assert_eq!(render(&only, &[], Lang::En), "    reads items→item\n");
    }
}
