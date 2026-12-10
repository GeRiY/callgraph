//! `trace <cél> --budget N`: „add, ami a cél módosításához kell” kb. N token alatt (bájt / 4).
//!
//! Szakaszok: `== body` (a cél törzse a fájlbeli sorszámokkal: `33 │ kód`; rögzített, a keret 40%-ára vágva `…`-tal),
//! `== callers` (hívási hely fájl:sorral és a hívóval, mélység 1–2), `== callees` (a hívott definíciók aláírása,
//! mélység 1–2; jelölés a típus szerint: `(interface)`, `(trait)`, `(abstract)`, a megvalósítás `(impl)`), `== wiring`
//! (event → figyelő, job: a kiváltó hely és a figyelő — a csak típus-jelzésből felismert `?`-lel —, alatta a figyelő
//! által indított job: `  út:sor  → Job::handle  út:sor`), `== tests` (a tesztből hívók, soronként egy; a
//! fájl-szintű hívónál csak `út:sor  kód`). A sorokat a rangjuk szerint adja hozzá mohón a keretig (előbb minden
//! szakasz legjobb sora): a rang a sor csomópontjának a célból indított személyre szabott PageRankja (mindkét irányú
//! élekkel: hívott 1.0, hívó 0.7, bekötés / közvetett 0.8, találgatás 0.3), holtversenyben a régi pontszám
//! (`fontosság / (1 + mélység)^1.5`; fontosság: PageRank 0.6, belépési pont 0.2, biztos él 0.2).
//! Lábléc: `(~T tokens of N; +K omitted — raise --budget)`.

mod collect;
#[cfg(test)]
mod tests;
mod text;

use std::collections::HashSet;

use super::effects::def_label;
use super::{CallGraph, NodeId};
use crate::i18n::Lang;
use collect::{Env, Item, Section, body, collect};
pub(crate) use text::Source;
use text::{Lines, clip};

/// A keret alapértéke (CLI) és felső határa, token-ban.
pub(crate) const DEFAULT_BUDGET: usize = 600;
pub(crate) const MAX_BUDGET: usize = 4000;

/// A lábléc becsült bájtjai (a keretből előre lefoglalva).
const FOOTER_RESERVE: usize = 80;
/// A törzs a keret ennyi százalékát kaphatja, legalább `MIN_BODY` bájtot.
const BODY_PERCENT: usize = 40;
const MIN_BODY: usize = 240;
/// A törzs egy sora legfeljebb ennyi karakter.
const BODY_WIDTH: usize = 110;

const SECTIONS: [Section; 4] = [
    Section::Callers,
    Section::Callees,
    Section::Wiring,
    Section::Tests,
];

fn heading(section: Section) -> &'static str {
    match section {
        Section::Callers => "== callers\n",
        Section::Callees => "== callees\n",
        Section::Wiring => "== wiring\n",
        Section::Tests => "== tests\n",
    }
}

/// A sor bájtköltsége, a szakasz-fejléccel, ha az még nincs kint.
fn cost(item: &Item, shown: &HashSet<Section>) -> usize {
    item.text.len()
        + 1
        + if shown.contains(&item.section) {
            0
        } else {
            heading(item.section).len()
        }
}

/// A törzs a kerethez vágva: a sorok és hogy levágtunk-e.
fn clipped_body(all: &[String], cap: usize) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut bytes = "== body\n".len();
    for line in all {
        let line = clip(line, BODY_WIDTH);
        if !out.is_empty() && bytes + line.len() + 1 + "…\n".len() > cap {
            return (out, true);
        }
        bytes += line.len() + 1;
        out.push(line);
    }
    (out, false)
}

/// A kiválasztott sorok indexei: előbb szakaszonként a legjobb, aztán pontszám szerint, amíg belefér.
fn select(items: &[Item], mut room: usize) -> Vec<usize> {
    let mut chosen: Vec<usize> = Vec::new();
    let mut shown: HashSet<Section> = HashSet::new();
    let mut take = |at: usize, room: &mut usize, chosen: &mut Vec<usize>| {
        let needed = cost(&items[at], &shown);
        if chosen.contains(&at) || needed > *room {
            return;
        }
        *room -= needed;
        shown.insert(items[at].section);
        chosen.push(at);
    };
    for section in SECTIONS {
        let best = items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.section == section)
            .min_by(|a, b| a.1.rank(b.1).then(a.0.cmp(&b.0)))
            .map(|(at, _)| at);
        if let Some(at) = best {
            take(at, &mut room, &mut chosen);
        }
    }
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| items[a].rank(&items[b]).then(a.cmp(&b)));
    for at in order {
        take(at, &mut room, &mut chosen);
    }
    chosen
}

fn footer(tokens: usize, budget: usize, omitted: usize, lang: Lang) -> String {
    if omitted == 0 {
        crate::tfl!(
            lang,
            "(~{} tokens of {})\n",
            "(~{} token a {}-ból)\n",
            tokens,
            budget
        )
    } else {
        crate::tfl!(
            lang,
            "(~{} tokens of {}; +{} omitted — raise --budget)\n",
            "(~{} token a {}-ból; +{} kihagyva — emeld a --budget értékét)\n",
            tokens,
            budget,
            omitted
        )
    }
}

/// A cél kontextusa `budget` token alatt. A `rel` az útvonalat a projekthez viszonyítja, a `source` a fájl szövegét adja.
pub(crate) fn build(
    graph: &CallGraph,
    target: NodeId,
    rel: &dyn Fn(&str) -> String,
    source: Source<'_>,
    budget: usize,
    lang: Lang,
) -> String {
    let budget = budget.max(1);
    let lines = Lines::new(source);
    let env = Env::new(graph, rel, &lines, target);
    let info = graph.node(target);
    let mut text = format!(
        "context {}  {}:{}-{}\n",
        def_label(graph, target),
        rel(graph.node_file(target)),
        info.line,
        info.end_line
    );
    let total = budget.saturating_mul(4);
    let body_cap = (total * BODY_PERCENT / 100).max(MIN_BODY);
    let (body_lines, clipped) = clipped_body(&body(&env, target), body_cap);
    if !body_lines.is_empty() {
        text.push_str("== body\n");
        for line in &body_lines {
            text.push_str(line);
            text.push('\n');
        }
        if clipped {
            text.push_str("…\n");
        }
    }
    let items = collect(&env, target);
    let room = total.saturating_sub(text.len() + FOOTER_RESERVE);
    let mut chosen = select(&items, room);
    let omitted = items.len() - chosen.len();
    chosen.sort_by(|&a, &b| {
        (items[a].section, items[a].depth)
            .cmp(&(items[b].section, items[b].depth))
            .then(items[a].rank(&items[b]))
            .then(a.cmp(&b))
    });
    let mut current: Option<Section> = None;
    for &at in &chosen {
        let item = &items[at];
        if current != Some(item.section) {
            text.push_str(heading(item.section));
            current = Some(item.section);
        }
        text.push_str(&item.text);
        text.push('\n');
    }
    let estimate = footer(0, budget, omitted, lang);
    let tokens = (text.len() + estimate.len()).div_ceil(4);
    text.push_str(&footer(tokens, budget, omitted, lang));
    text
}
