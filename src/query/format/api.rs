//! A publikus szerződés és a docblock-kivonat formázója.

use crate::i18n::Lang;
use crate::query::QueryResult;
use std::fmt::Write as _;

use super::Formatter;

mod inherited;

pub struct Api;

impl Formatter for Api {
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        let mut out = String::new();
        for row in rows {
            writeln!(
                out,
                "FILE  {}{}{}{}",
                row.graph.file,
                row.graph
                    .namespace
                    .as_ref()
                    .map(|n| format!("  NS:{n}"))
                    .unwrap_or_default(),
                crate::notes::mark(crate::notes::file_count(&row.notes)),
                crate::io::protect_mark(&row.graph.file)
            )
            .unwrap();
            out.push_str(&super::parse_error_lines(&row.graph, lang));
            if row.graph.containers.is_empty() {
                out.push_str(lang.pick(
                    "(procedural file — no class/interface/trait; --format outline shows the top-level calls)\n",
                    "(procedurális fájl — nincs class/interface/trait; --format outline mutatja a top-level hívásokat)\n",
                ));
                let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
                for call in row
                    .graph
                    .calls
                    .iter()
                    .filter(|call| call.caller.as_deref() == Some("__top__"))
                {
                    groups
                        .entry(call.category.clone())
                        .or_default()
                        .push(call.resolved.clone().unwrap_or_else(|| call.target.clone()));
                }
                let mut groups: Vec<_> = groups.into_iter().collect();
                groups.sort_by_key(|(category, _)| crate::model::category_rank(category));
                for (category, mut targets) in groups {
                    targets.sort();
                    targets.dedup();
                    writeln!(out, "  {category} {}", targets.join(", ")).unwrap();
                }
                continue;
            }
            for container in &row.graph.containers {
                write_container(&mut out, row, container, lang);
            }
        }
        out
    }
}

fn write_container(
    out: &mut String,
    row: &QueryResult,
    container: &crate::model::Container,
    lang: Lang,
) {
    let extends = join_non_empty(&container.extends, "extends");
    let implements = join_non_empty(&container.implements, "implements");
    let traits = join_non_empty(&container.traits, "uses");
    writeln!(
        out,
        "{} {}{}{}{}  L{}-{}",
        container.kind,
        container.name,
        extends,
        implements,
        traits,
        container.line,
        container.end_line
    )
    .unwrap();
    if let Some(doc) = &container.doc {
        writeln!(out, "  {doc}").unwrap();
    }
    let constants: Vec<_> = row
        .graph
        .constants
        .iter()
        .filter(|c| {
            row.graph.owns(container, c.container.as_deref(), c.line)
                && is_public(c.visibility.as_deref())
        })
        .collect();
    if !constants.is_empty() {
        let n = constants.len();
        out.push_str(&ltf!(
            lang,
            "  public constants ({n}):\n",
            "  publikus konstansok ({n}):\n"
        ));
        for constant in constants {
            writeln!(
                out,
                "    {}{}",
                constant.name,
                constant
                    .value
                    .as_ref()
                    .map(|v| format!(" = {v}"))
                    .unwrap_or_default()
            )
            .unwrap();
        }
    }
    let properties: Vec<_> = row
        .graph
        .properties
        .iter()
        // a JS/Vue-propnak a régi motorban nincs visibility-je, így a jq `== "public"` kihagyja
        .filter(|p| {
            !p.js
                && row.graph.owns(container, p.container.as_deref(), p.line)
                && is_public(Some(p.visibility.as_str()))
        })
        .collect();
    if !properties.is_empty() {
        let n = properties.len();
        out.push_str(&ltf!(
            lang,
            "  public properties ({n}):\n",
            "  publikus property-k ({n}):\n"
        ));
        // a név és a típus a fájl nyelvének alakjában (PHP: `típus $név`, Python: `név: típus`)
        let style = super::outline_members::PropStyle::of(&row.graph.file);
        for property in properties {
            writeln!(
                out,
                "    {}{}",
                super::outline_members::typed_name(style, property),
                if property.readonly { " [readonly]" } else { "" }
            )
            .unwrap();
        }
    }
    write_vue_contract(out, row, container);
    // PHP: az ősökből (trait > szülő) örökölt publikus metódusok és a felülírt törzsek
    let inherited = inherited::of(&row.graph, container);
    let mut methods: Vec<_> = row
        .graph
        .methods
        .iter()
        .filter(|m| {
            row.graph.owns(container, m.container.as_deref(), m.line)
                && is_public(m.visibility.as_deref())
        })
        .collect();
    if methods.is_empty() {
        out.push_str(lang.pick("  (no public methods)\n", "  (nincs publikus metódus)\n"));
    } else {
        let n = methods.len();
        out.push_str(&ltf!(
            lang,
            "  public API ({n}):\n",
            "  publikus felület ({n}):\n"
        ));
        methods.sort_by_key(|m| m.line);
        // metódusonként egy blokk (a sor és a doc): a számozott testvér-sorozatok (`series`) egy sorba vonhatók
        let mut blocks: Vec<(&crate::model::Method, String)> = Vec::with_capacity(methods.len());
        for method in methods {
            let mut block = String::new();
            write!(block, "    {}({})", method.name, method.params.join(", ")).unwrap();
            if let Some(return_type) = &method.return_type {
                write!(block, ": {return_type}").unwrap();
            }
            write!(block, "  L{}", method.line).unwrap();
            if method.is_static {
                block.push_str(" [static]");
            }
            let notes =
                crate::notes::method_count(&row.notes, method.container.as_deref(), &method.name);
            block.push_str(&crate::notes::mark(notes));
            block.push_str(&super::signature::doc_types_suffix(method));
            if let Some(target) = inherited
                .as_ref()
                .and_then(|found| found.overridden(&method.name))
            {
                block.push_str(&ltf!(lang, "  overrides {target}", "  felülírja: {target}"));
            }
            block.push('\n');
            if let Some(doc) = &method.doc {
                writeln!(block, "      {doc}").unwrap();
            }
            blocks.push((method, block));
        }
        // `--full` és a kijelölt metódusok: minden tag külön
        if row.std_calls || row.methods.is_some() {
            for (_, block) in &blocks {
                out.push_str(block);
            }
        } else {
            super::series::write_methods(out, &blocks, false, lang);
        }
    }
    // kijelölt metódusoknál a szakasz elmarad (a kérés a saját metódusokra szól)
    if let Some(found) = inherited.filter(|_| row.methods.is_none()) {
        out.push_str(&found.render(row.std_calls, lang));
    }
}

/// A Vue-komponens szerződése: a `props:` (név, ismert típus, kötelező), az `emits:` és a `model:` lista; a JS-prop / emit
/// csak a JS-frontendből jön, így más nyelv kimenete nem változik.
fn write_vue_contract(out: &mut String, row: &QueryResult, container: &crate::model::Container) {
    let props: Vec<_> = row
        .graph
        .properties
        .iter()
        .filter(|p| p.js && row.graph.owns(container, p.container.as_deref(), p.line))
        .collect();
    if !props.is_empty() {
        let n = props.len();
        writeln!(out, "  props ({n}):").unwrap();
        for p in props {
            let ty = p
                .type_hint
                .as_deref()
                .filter(|t| !t.is_empty() && *t != "mixed");
            writeln!(
                out,
                "    {}{}{}{}",
                p.name,
                ty.map(|t| format!(": {t}")).unwrap_or_default(),
                p.default
                    .as_deref()
                    .map(|d| format!(" = {d}"))
                    .unwrap_or_default(),
                if p.readonly { " [required]" } else { "" }
            )
            .unwrap();
        }
    }
    let emits: Vec<_> = row
        .graph
        .constants
        .iter()
        .filter(|c| c.js && c.kind == "emit")
        .filter(|c| row.graph.owns(container, c.container.as_deref(), c.line))
        .collect();
    if !emits.is_empty() {
        let n = emits.len();
        writeln!(out, "  emits ({n}):").unwrap();
        for c in emits {
            writeln!(out, "    {}", c.name.trim_start_matches("emit:")).unwrap();
        }
    }
    let models: Vec<_> = row
        .graph
        .constants
        .iter()
        .filter(|c| c.js && c.kind == "model")
        .filter(|c| row.graph.owns(container, c.container.as_deref(), c.line))
        .collect();
    if !models.is_empty() {
        writeln!(out, "  model ({}):", models.len()).unwrap();
        for c in models {
            let ty = c.value.as_deref().filter(|t| *t != "mixed");
            writeln!(
                out,
                "    {}{}",
                c.name.trim_start_matches("model:"),
                ty.map(|t| format!(": {t}")).unwrap_or_default()
            )
            .unwrap();
        }
    }
}

/// Publikus elem: `public` (PHP / JS / Swift) vagy Rust `pub` (a `pub(crate)` / `pub(super)` nem).
/// A Rust trait-implementációk metódusai is `pub`-ok (a trait-en át hívhatók), így ezek is listázódnak.
fn is_public(visibility: Option<&str>) -> bool {
    matches!(visibility, Some("public" | "pub"))
}

fn join_non_empty(values: &Option<Vec<String>>, label: &str) -> String {
    values
        .as_ref()
        .filter(|v| !v.is_empty())
        .map(|v| format!(" {label} {}", v.join(", ")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::FormatterRegistry;
    use crate::core::SourceFile;
    use crate::i18n::Lang;
    use crate::lang::LanguageRegistry;
    use crate::query::QueryResult;

    fn api(path: &str, text: &str) -> String {
        let language = LanguageRegistry::with_defaults();
        let file = SourceFile::new(path, text.as_bytes().to_vec(), None);
        let analyzer = language.for_path(std::path::Path::new(path)).unwrap();
        let rows = [QueryResult::new(
            analyzer.analyze(&file).unwrap().graph,
            None,
        )];
        FormatterRegistry::with_defaults()
            .in_lang(Lang::En)
            .render_with("api", &rows, None, None)
            .unwrap()
    }

    #[test]
    fn vue_api_lists_props_and_emits() {
        let sfc = "<script setup lang=\"ts\">\nconst props = defineProps<{ title: string; size?: number }>();\nconst emit = defineEmits<{ (e: 'save', v: number): void; (e: 'close'): void }>();\n</script>\n<template><div>{{ props.title }}</div></template>\n";
        let out = api("src/Comp.vue", sfc);
        assert!(out.contains("  props (2):\n"), "{out}");
        assert!(out.contains("    title: string [required]\n"), "{out}");
        assert!(out.contains("    size: number\n"), "{out}");
        assert!(out.contains("  emits (2):\n    close\n    save\n"), "{out}");
    }

    #[test]
    fn vue_options_api_lists_array_props_and_emits() {
        let sfc = "<script>\nexport default { props: ['a', 'b'], emits: ['go'] };\n</script>\n";
        let out = api("src/Opt.vue", sfc);
        assert!(out.contains("  props (2):\n    a\n    b\n"), "{out}");
        assert!(out.contains("  emits (1):\n    go\n"), "{out}");
    }

    #[test]
    fn components_without_props_and_other_languages_have_no_such_lists() {
        let out = api("src/Plain.vue", "<template><p>hi</p></template>\n");
        assert!(
            !out.contains("props (") && !out.contains("emits ("),
            "{out}"
        );
        let out = api(
            "src/a.ts",
            "export class A { public go(x: number): void {} }\n",
        );
        assert!(
            !out.contains("props (") && !out.contains("emits ("),
            "{out}"
        );
        assert!(out.contains("go(") && out.contains("public API"), "{out}");
    }

    /// Egy osztály `count` darab `make<NN>` metódussal; a `special` sorszámúé más szignatúrájú.
    fn numbered(count: usize, special: usize) -> String {
        let mut text = String::from(
            "<?php\nclass Report\n{\n    public function head(): string { return ''; }\n",
        );
        for n in 1..=count {
            let params = if n == special {
                "int $n, bool $deep"
            } else {
                "int $n"
            };
            text.push_str(&format!(
                "    public function make{n:02}({params}): array {{ return []; }}\n"
            ));
        }
        text.push_str("}\n");
        text
    }

    #[test]
    fn numbered_siblings_with_one_signature_are_one_line() {
        let out = api("app/Report.php", &numbered(8, 3));
        assert!(out.contains("  public API (9):\n"), "{out}");
        assert!(out.contains("    head(): string  L4\n"), "{out}");
        // hét egyforma egy sorban, az eltérő (03) a saját helyén, teljes szignatúrával
        assert!(
            out.contains(
                "    make01…08(int $n): array  L5-12  (7 alike; 03 differ; --full expands)\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("    make03(int $n, bool $deep): array  L7\n"),
            "{out}"
        );
        assert!(!out.contains("make02("), "{out}");
    }

    /// Trait-ek, absztrakt szülő és két leszármazott egy fájlban (a sorszámok a kimenetben állnak).
    const CHAIN: &str = "<?php
namespace App;
trait Audited
{
    public function describe(): string { return 'a'; }
    public function tag(): string { return 'a'; }
}
trait Extra
{
    public function tag(): string { return 'x'; }
}
abstract class Base
{
    use Audited;
    public function charge(float $amount): bool { return true; }
    public function tag(): string { return 'b'; }
    abstract public function send(float $amount): bool;
    private function secret(): void {}
    protected function inner(): void {}
}
class Card extends Base
{
    public function charge(float $amount): bool { return parent::charge($amount); }
    public function send(float $amount): bool { return true; }
}
class Paypal extends Base
{
    use Extra;
    public function send(float $amount): bool { return true; }
}
";

    /// A `class <name>` konténer szakasza a kimenetből.
    fn section<'a>(out: &'a str, name: &str) -> &'a str {
        let start = out.find(&format!("class {name} ")).expect(out);
        let rest = &out[start..];
        let end = rest[1..]
            .find("\nclass ")
            .or_else(|| rest[1..].find("\ntrait "))
            .map_or(rest.len(), |at| at + 2);
        &rest[..end]
    }

    #[test]
    fn inherited_methods_name_the_body_that_runs_and_overrides_are_marked() {
        let out = api("app/Chain.php", CHAIN);
        let card = section(&out, "Card");
        // a saját metódus a szülő törzsét írja felül; az absztrakt deklaráció megvalósítása nem felülírás
        assert!(
            card.contains("    charge(float $amount): bool  L23  overrides Base::charge\n"),
            "{out}"
        );
        assert!(
            card.contains("    send(float $amount): bool  L24\n"),
            "{out}"
        );
        // a szülő saját metódusa megelőzi a szülő trait-jéét (osztály > trait); privát / védett tag nem sor
        assert!(
            card.contains(
                "  inherited:\n    tag(): string  ← Base :16\n    describe(): string  ← Audited :5 (trait via Base)\n"
            ),
            "{out}"
        );
        assert!(!card.contains("secret") && !card.contains("inner"), "{out}");
        assert!(!card.contains("Audited :6"), "{out}");
    }

    #[test]
    fn a_trait_of_the_class_beats_the_parent() {
        let out = api("app/Chain.php", CHAIN);
        let paypal = section(&out, "Paypal");
        // osztály > trait > szülő: a `tag` a saját trait-é, nem a szülőé; a `charge` a szülőé, a `describe` a szülő trait-jéé
        assert!(
            paypal.contains(
                "  inherited:\n    tag(): string  ← Extra :10 (trait)\n    charge(float $amount): bool  ← Base :15\n    describe(): string  ← Audited :5 (trait via Base)\n"
            ),
            "{out}"
        );
        assert!(!paypal.contains("← Base :16"), "{out}");
        assert!(!paypal.contains("overrides"), "{out}");
        // az absztrakt szülő a saját trait-jének metódusait örökli; a saját `tag` a trait-ét írja felül
        let base = section(&out, "Base");
        assert!(
            base.contains("    tag(): string  L16  overrides Audited::tag\n"),
            "{out}"
        );
        assert!(
            base.contains("  inherited:\n    describe(): string  ← Audited :5 (trait)\n"),
            "{out}"
        );
    }

    #[test]
    fn the_inherited_list_is_capped_and_a_class_without_parents_has_none() {
        let mut text = String::from("<?php\nclass Wide\n{\n");
        for n in 0..15 {
            text.push_str(&format!(
                "    public function m{}(): int {{ return {n}; }}\n",
                (b'a' + n) as char
            ));
        }
        text.push_str("}\nclass Narrow extends Wide\n{\n}\n");
        let out = api("app/Wide.php", &text);
        let narrow = section(&out, "Narrow");
        assert!(
            narrow.contains("  (no public methods)\n  inherited:\n"),
            "{out}"
        );
        assert!(narrow.contains("    ma(): int  ← Wide :4\n"), "{out}");
        assert!(narrow.contains("    ml(): int  ← Wide :15\n"), "{out}");
        assert!(!narrow.contains("mm()"), "{out}");
        assert!(narrow.contains("    +3 more (--full)\n"), "{out}");
        assert!(!section(&out, "Wide").contains("inherited"), "{out}");
    }

    #[test]
    fn a_short_run_or_differing_signatures_stay_separate() {
        // négy egyforma kevés az összevonáshoz
        let out = api("app/Report.php", &numbered(4, 0));
        assert!(out.contains("    make01(int $n): array  L5\n"), "{out}");
        assert!(out.contains("    make04(int $n): array  L8\n"), "{out}");
        assert!(!out.contains("alike"), "{out}");
    }
}
