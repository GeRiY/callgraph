//! A template által olvasott adatok (az outline `template()` sora alá): a kifejezések tag-láncai (`order.id`,
//! `cart.total`), a `v-for` ciklusváltozóján át olvasottak a forrásukhoz csoportosítva (`rows→row.sku`), és amit a
//! template a komponens-tageknek átad (`StatusBadge :status=order.status`). A fájl forrásából számol (a tárolt
//! gráfban nincs ilyen tény), szintaktikai közelítéssel: a hívott név (`fmt(x)`), a string-literál, az objektum-kulcs,
//! a nyíl-függvény paramétere, a slot-változó és a JS beépítettjei nem olvasások.

use super::expr::literal_ranges;
use super::facts::is_component_tag;
use super::node::{Element, Node, Prop};

/// Egy olvasás a template-ben.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateRead {
    /// Tag-lánc a komponens állapotán (`order.id`, `loading`).
    Plain(String),
    /// `v-for="alias in source"`: a ciklusváltozón át olvasott láncok (`row.sku`); üres, ha csak maga a ciklus áll.
    Loop {
        source: String,
        alias: String,
        members: Vec<String>,
    },
}

/// A template olvasásai és átadásai, az első előfordulás sorrendjében.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateReads {
    pub reads: Vec<TemplateRead>,
    /// Komponens-tagenként egy elem: `StatusBadge :status=order.status` (csak a dinamikus kötések és a `v-model`).
    pub binds: Vec<String>,
}

/// Egy láncból legfeljebb ennyi tag marad (`a.b.c`).
const MAX_SEGMENTS: usize = 3;
/// Egy komponens-tag legfeljebb ennyi kötése íródik ki (a többi `+N`).
const MAX_TAG_BINDS: usize = 4;
/// Egy kötés kifejezéséből legfeljebb ennyi karakter.
const MAX_BIND_CHARS: usize = 32;

/// Kulcsszavak és beépített globálisok: nem a komponens adatai.
const NOT_DATA: &[&str] = &[
    "$",
    "true",
    "false",
    "null",
    "undefined",
    "typeof",
    "in",
    "of",
    "instanceof",
    "new",
    "void",
    "await",
    "return",
    "if",
    "else",
    "let",
    "const",
    "var",
    "function",
    "delete",
    "as",
    "Math",
    "JSON",
    "Object",
    "Array",
    "Number",
    "String",
    "Boolean",
    "Date",
    "console",
    "window",
    "document",
    "parseInt",
    "parseFloat",
    "isNaN",
    "Infinity",
    "NaN",
    "Intl",
    "Symbol",
    "Promise",
    "$event",
    "$emit",
    "$attrs",
    "$slots",
    "$refs",
    "$el",
    "$options",
];

fn ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn ident_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// A kifejezés a string-literálok nélkül (a helyükön szóköz; a sablon-literál `${…}` kódja megmarad).
fn masked(exp: &str) -> Vec<char> {
    let literals = literal_ranges(exp);
    exp.char_indices()
        .map(|(at, c)| {
            if literals.iter().any(|&(a, b)| at >= a && at < b) {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// A kifejezés azonosítói sorban (a tag-elérések nélkül: a `.` utáni név nem önálló azonosító).
fn identifiers(exp: &str) -> Vec<String> {
    let chars = masked(exp);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if ident_start(chars[i]) {
            let start = i;
            while i < chars.len() && ident_part(chars[i]) {
                i += 1;
            }
            if start == 0 || chars[start - 1] != '.' {
                out.push(chars[start..i].iter().collect());
            }
        } else {
            i += 1;
        }
    }
    out
}

/// A nyíl-függvények paraméterei (`row => …`, `(a, b) => …`): a `=>` előtti azonosító vagy zárójeles lista nevei.
fn arrow_params(chars: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    for at in 1..chars.len() {
        if !(chars[at] == '>' && chars[at - 1] == '=') {
            continue;
        }
        let mut end = at - 1;
        while end > 0 && chars[end - 1].is_whitespace() {
            end -= 1;
        }
        if end == 0 {
            continue;
        }
        let mut start = end;
        if chars[end - 1] == ')' {
            let mut depth = 0usize;
            while start > 0 {
                start -= 1;
                match chars[start] {
                    ')' => depth += 1,
                    '(' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        } else {
            while start > 0 && ident_part(chars[start - 1]) {
                start -= 1;
            }
        }
        let text: String = chars[start..end].iter().collect();
        out.extend(identifiers(&text));
    }
    out
}

/// A kifejezés olvasott tag-láncai sorban. A `skip` nevei (a komponens függvényei) önmagukban nem olvasások
/// (`:on-save="save"`); `handler`: eseménykezelő — a puszta név (`@click="onCancel"`) függvény-hivatkozás.
fn chains(exp: &str, skip: &[&str], handler: bool) -> Vec<String> {
    let chars = masked(exp);
    let params = arrow_params(&chars);
    let mut out: Vec<String> = Vec::new();
    // az előző nem-szóköz karakter, és az előző önálló szó (az `as Típus` kiszűréséhez)
    let mut before: Option<char> = None;
    let mut word_before = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            while i < chars.len() && (ident_part(chars[i]) || chars[i] == '.') {
                i += 1;
            }
            before = Some('0');
            word_before.clear();
            continue;
        }
        if !ident_start(c) {
            if !c.is_whitespace() {
                before = Some(c);
                word_before.clear();
            }
            i += 1;
            continue;
        }
        let mut segments: Vec<String> = Vec::new();
        loop {
            let start = i;
            while i < chars.len() && ident_part(chars[i]) {
                i += 1;
            }
            segments.push(chars[start..i].iter().collect());
            // `.név` vagy `?.név` folytatja a láncot
            let dot = match (chars.get(i).copied(), chars.get(i + 1).copied()) {
                (Some('.'), _) => i + 1,
                (Some('?'), Some('.')) => i + 2,
                _ => break,
            };
            if !chars.get(dot).copied().is_some_and(ident_start) {
                break;
            }
            i = dot;
        }
        let mut next = i;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        let after = chars.get(next).copied();
        let arrow = after == Some('=') && chars.get(next + 1) == Some(&'>');
        let member = before == Some('.');
        let typed = word_before == "as";
        let key =
            segments.len() == 1 && after == Some(':') && matches!(before, Some('{') | Some(','));
        before = Some('a');
        word_before = if segments.len() == 1 {
            segments[0].clone()
        } else {
            String::new()
        };
        if member || typed || key || arrow {
            continue;
        }
        // a hívott név nem olvasás, a fogadója igen (`items.filter(…)` → `items`)
        if after == Some('(') {
            segments.pop();
        }
        if segments.first().is_some_and(|root| root == "this") {
            segments.remove(0);
        }
        let Some(root) = segments.first() else {
            continue;
        };
        if NOT_DATA.contains(&root.as_str()) || params.contains(root) {
            continue;
        }
        if segments.len() == 1 && skip.contains(&root.as_str()) {
            continue;
        }
        if segments.len() > 1 && segments.last().is_some_and(|last| last == "length") {
            segments.pop();
        }
        segments.truncate(MAX_SEGMENTS);
        let chain = segments.join(".");
        if !out.contains(&chain) {
            out.push(chain);
        }
    }
    // a kezelő puszta neve (`@click="onCancel"`, `@click="form.reset"`) hivatkozás, nem adat
    if handler && out.len() == 1 && exp.trim().chars().all(|c| ident_part(c) || c == '.') {
        out.clear();
    }
    out
}

/// A `v-for` kifejezés részei: (a ciklusváltozó(k) szövege, a forrás szövege).
fn split_for(exp: &str) -> Option<(&str, &str)> {
    let at = [" in ", " of "]
        .iter()
        .filter_map(|word| exp.find(*word))
        .min()?;
    Some((exp[..at].trim(), exp[at + 4..].trim()))
}

/// Egy látható helyi név: ciklusváltozó (az olvasásai a ciklus csoportjába mennek) vagy rejtett (index,
/// slot-változó: nem a komponens adata).
struct Local {
    name: String,
    group: Option<usize>,
}

struct Walker<'a> {
    skip: &'a [&'a str],
    out: TemplateReads,
    locals: Vec<Local>,
}

impl Walker<'_> {
    fn record(&mut self, chain: String) {
        let root = chain.split('.').next().unwrap_or(&chain);
        match self.locals.iter().rev().find(|local| local.name == root) {
            Some(Local { group: None, .. }) => {}
            Some(Local {
                group: Some(at), ..
            }) => {
                if let TemplateRead::Loop { members, .. } = &mut self.out.reads[*at]
                    && !members.contains(&chain)
                {
                    members.push(chain);
                }
            }
            None => {
                let read = TemplateRead::Plain(chain);
                if !self.out.reads.contains(&read) {
                    self.out.reads.push(read);
                }
            }
        }
    }

    fn scan(&mut self, exp: &str, handler: bool) {
        for chain in chains(exp, self.skip, handler) {
            self.record(chain);
        }
    }

    /// `v-for="(row, i) in rows"`: a forrás olvasása, a ciklus csoportja és a helyi nevek.
    fn enter_for(&mut self, exp: &str) {
        let Some((left, right)) = split_for(exp) else {
            return;
        };
        let mut found = chains(right, self.skip, false);
        let source: String = if found.is_empty() {
            right.chars().take(MAX_BIND_CHARS).collect()
        } else {
            found.remove(0)
        };
        // a külső ciklus változóján át elért forrás (`item in row.items`) a külső ciklus olvasása is
        let root = source.split('.').next().unwrap_or(&source);
        if self
            .locals
            .iter()
            .any(|local| local.name == root && local.group.is_some())
        {
            self.record(source.clone());
        }
        for chain in found {
            self.record(chain);
        }
        let inner = left.trim_start_matches('(').trim_end_matches(')');
        // az első (legfelső szintű vessző előtti) rész az elem, a többi (index, kulcs) rejtett
        let mut depth = 0usize;
        let cut = inner
            .char_indices()
            .find(|&(_, c)| {
                match c {
                    '{' | '[' => depth += 1,
                    '}' | ']' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                c == ',' && depth == 0
            })
            .map_or(inner.len(), |(at, _)| at);
        let item = inner[..cut].trim();
        let alias: String = item.split_whitespace().collect::<Vec<_>>().join(" ");
        let known = self.out.reads.iter().position(|read| {
            matches!(read, TemplateRead::Loop { source: s, alias: a, .. } if *s == source && *a == alias)
        });
        let at = match known {
            Some(at) => at,
            None => {
                self.out.reads.push(TemplateRead::Loop {
                    source,
                    alias,
                    members: Vec::new(),
                });
                self.out.reads.len() - 1
            }
        };
        for name in identifiers(item) {
            self.locals.push(Local {
                name,
                group: Some(at),
            });
        }
        for name in identifiers(&inner[cut..]) {
            self.locals.push(Local { name, group: None });
        }
    }

    fn element(&mut self, el: &Element) {
        let kept = self.locals.len();
        // a `v-for` és a slot-változó az elem saját attribútumaira is érvényes
        for prop in &el.props {
            if let Prop::Dir {
                name,
                exp: Some(exp),
                ..
            } = prop
            {
                match name.as_str() {
                    "for" => self.enter_for(exp),
                    "slot" => {
                        for name in identifiers(exp) {
                            self.locals.push(Local { name, group: None });
                        }
                    }
                    _ => {}
                }
            }
        }
        let component = is_component_tag(&el.tag);
        let mut binds: Vec<String> = Vec::new();
        for prop in &el.props {
            let Prop::Dir {
                name,
                arg,
                exp: Some(exp),
                ..
            } = prop
            else {
                continue;
            };
            let label = match (name.as_str(), arg.as_deref()) {
                ("for" | "slot" | "pre" | "cloak" | "once", _) => continue,
                ("on", _) => {
                    self.scan(exp, true);
                    continue;
                }
                ("bind", Some(arg)) => format!(":{arg}"),
                ("bind", None) => "v-bind".to_owned(),
                ("model", Some(arg)) => format!("v-model:{arg}"),
                ("model", None) => "v-model".to_owned(),
                _ => {
                    self.scan(exp, false);
                    continue;
                }
            };
            self.scan(exp, false);
            if component {
                let short: String = exp.split_whitespace().collect::<Vec<_>>().join(" ");
                let short = if short.chars().count() > MAX_BIND_CHARS {
                    let cut: String = short.chars().take(MAX_BIND_CHARS - 1).collect();
                    format!("{cut}…")
                } else {
                    short
                };
                binds.push(format!("{label}={short}"));
            }
        }
        if !binds.is_empty() {
            let more = binds.len().saturating_sub(MAX_TAG_BINDS);
            binds.truncate(MAX_TAG_BINDS);
            let mut text = format!("{} {}", el.tag, binds.join(" "));
            if more > 0 {
                text.push_str(&format!(" +{more}"));
            }
            if !self.out.binds.contains(&text) {
                self.out.binds.push(text);
            }
        }
        self.walk(&el.children);
        self.locals.truncate(kept);
    }

    fn walk(&mut self, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Element(el) => self.element(el),
                Node::Interpolation { content, .. } => self.scan(content, false),
                Node::Text { .. } => {}
            }
        }
    }
}

/// A csomópontfa olvasásai; a `skip` a komponens függvényeinek nevei.
pub(super) fn collect(nodes: &[Node], skip: &[&str]) -> TemplateReads {
    let mut walker = Walker {
        skip,
        out: TemplateReads::default(),
        locals: Vec::new(),
    };
    walker.walk(nodes);
    walker.out
}

/// A `<script setup>` legfelső szintű deklarációi közül azok, amelyek neve egy prop neve (a `names`-ből): a template
/// ilyenkor a helyi változót látja, nem a propot. A legfelső szint a blokk legkisebb behúzása; a
/// `const { order } = defineProps()` (maga a prop) nem számít.
pub(super) fn shadowing(script: &str, names: &[&str]) -> Vec<String> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let base = script
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(indent)
        .min()
        .unwrap_or(0);
    let mut out: Vec<String> = Vec::new();
    for line in script.lines().filter(|line| indent(line) == base) {
        let mut rest = line.trim_start();
        for word in ["export ", "async "] {
            rest = rest.strip_prefix(word).unwrap_or(rest).trim_start();
        }
        let Some(declared) = ["const ", "let ", "var ", "function "]
            .iter()
            .find_map(|word| rest.strip_prefix(*word))
        else {
            continue;
        };
        let name: String = declared
            .trim_start()
            .chars()
            .take_while(|&c| ident_part(c))
            .collect();
        if names.contains(&name.as_str()) && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::parser;
    use super::*;
    use crate::lang::js::LineIndex;

    fn reads(template: &str, skip: &[&str]) -> TemplateReads {
        let lines = LineIndex::new(template);
        collect(&parser::parse(template, 0, template.len(), &lines), skip)
    }

    fn plain(name: &str) -> TemplateRead {
        TemplateRead::Plain(name.to_owned())
    }

    #[test]
    fn reads_follow_the_template_and_loop_reads_group_under_their_source() {
        let found = reads(
            concat!(
                "<div>\n  <h1>Order #{{ order.id }}</h1>\n",
                "  <p>{{ order.status }} / {{ statusText(order.status) }}</p>\n",
                "  <StatusBadge :status=\"order.status\" label=\"x\" />\n",
                "  <li v-for=\"row in rows\" :key=\"row.sku\">{{ row.sku }}: {{ row.status }}</li>\n",
                "  <button @click=\"onCancel\">Cancel</button>\n  <span>{{ cart.total }}</span>\n</div>\n",
            ),
            &["statusText", "onCancel"],
        );
        assert_eq!(
            found.reads,
            vec![
                plain("order.id"),
                plain("order.status"),
                TemplateRead::Loop {
                    source: "rows".into(),
                    alias: "row".into(),
                    members: vec!["row.sku".into(), "row.status".into()],
                },
                plain("cart.total"),
            ]
        );
        assert_eq!(found.binds, vec!["StatusBadge :status=order.status"]);
    }

    #[test]
    fn calls_literals_keys_params_and_slot_props_are_no_reads() {
        let found = reads(
            concat!(
                "<div :class=\"{ active: isActive, 'big': size > 3 }\" v-if=\"items.filter(i => i.ok).length\">\n",
                "  {{ ok ? 'yes' : fallback }} {{ $t('title') }} {{ Math.max(a, b) }} {{ `${user?.name} x` }}\n",
                "  <Row v-for=\"(item, at) in order.items\" :key=\"at\" v-model=\"item.qty\" @pick=\"choose(item, $event)\">\n",
                "    <template #cell=\"{ value }\">{{ value }} {{ item.sku }} {{ total }}</template>\n",
                "  </Row>\n</div>\n",
            ),
            &["choose"],
        );
        assert_eq!(
            found.reads,
            vec![
                plain("isActive"),
                plain("size"),
                plain("items"),
                plain("ok"),
                plain("fallback"),
                plain("a"),
                plain("b"),
                plain("user.name"),
                TemplateRead::Loop {
                    source: "order.items".into(),
                    alias: "item".into(),
                    members: vec!["item.qty".into(), "item".into(), "item.sku".into()],
                },
                plain("total"),
            ]
        );
        assert_eq!(found.binds, vec!["Row :key=at v-model=item.qty"]);
    }

    #[test]
    fn a_nested_loop_source_is_a_read_of_the_outer_loop() {
        let found = reads(
            "<ul><li v-for=\"row in rows\"><b v-for=\"tag in row.tags\">{{ tag.name }}</b></li></ul>",
            &[],
        );
        assert_eq!(
            found.reads,
            vec![
                TemplateRead::Loop {
                    source: "rows".into(),
                    alias: "row".into(),
                    members: vec!["row.tags".into()],
                },
                TemplateRead::Loop {
                    source: "row.tags".into(),
                    alias: "tag".into(),
                    members: vec!["tag.name".into()],
                },
            ]
        );
    }

    #[test]
    fn a_top_level_script_local_named_like_a_prop_shadows_it() {
        let script = concat!(
            "\nconst props = defineProps<{ order: Order; rows: Row[] }>();\n",
            "const order = reactive<Order>({ ...props.order });\n",
            "function load() {\n  const rows = [];\n}\n",
        );
        assert_eq!(shadowing(script, &["order", "rows"]), vec!["order"]);
        // a destrukturált prop maga a prop
        assert!(shadowing("const { order } = defineProps(['order']);\n", &["order"]).is_empty());
    }
}
