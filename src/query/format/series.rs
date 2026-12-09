//! Számozott testvér-sorozatok összevonása az `outline` és az `api` kimenetben: ha egy konténer legalább
//! `MIN_ALIKE` tagjának neve csak a záró számban tér el (`buildSection001` … `buildSection140`), és a kiírt
//! blokkjuk (szignatúra, jelzők, hívás-listák, megjegyzések) a névtől és a sortól eltekintve azonos, egy sor lesz
//! belőlük: `buildSection001…140()  L16-1578  (138 alike; 072, 119 differ; --full expands)`. Az eltérő tagok a
//! saját helyükön, teljes blokkal maradnak. A sorozat csak hézagmentes számozásnál vonódik össze (így a kihagyott
//! nevek a tartományból és az eltérők listájából kiszámolhatók); a `--full` mindent kibont.

use crate::i18n::Lang;

/// Ennyi egyforma tag alatt nincs összevonás.
const MIN_ALIKE: usize = 5;

/// Egy összevont sorozat.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Series {
    /// Az egyforma tagok sorszámai a bemenetben (növekvő).
    pub alike: Vec<usize>,
    /// A sorozat kiírt neve: `buildSection001…140`.
    pub label: String,
    /// A számtartományba eső, de eltérő tagok szám-végződései (`072`), szám szerint.
    pub differ: Vec<String>,
}

impl Series {
    /// A sor végi megjegyzés: `  (138 alike; 072, 119 differ; --full expands)`.
    pub(super) fn note(&self, lang: Lang) -> String {
        let n = self.alike.len();
        if self.differ.is_empty() {
            return crate::tfl!(
                lang,
                "  ({n} alike; --full expands)",
                "  ({n} egyforma; --full kibontja)"
            );
        }
        let differ = self.differ.join(", ");
        crate::tfl!(
            lang,
            "  ({n} alike; {differ} differ; --full expands)",
            "  ({n} egyforma; {differ} eltér; --full kibontja)"
        )
    }
}

/// A név a záró számjegyek előtt és a számjegyek: `buildSection072` → (`buildSection`, `072`). A fájlon belül
/// egyedivé tett név (`save@L5`) és a csupa szám nem sorozat-tag.
fn numbered(name: &str) -> Option<(&str, &str)> {
    let digits = name.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (prefix, suffix) = name.split_at(name.len() - digits);
    (digits > 0 && digits <= 9 && !prefix.is_empty() && !name.contains("@L"))
        .then_some((prefix, suffix))
}

/// Egy számozott tag: (sorszám a bemenetben, a szám, a szám-végződés szövege).
type Numbered<'a> = (usize, u64, &'a str);

/// Egy név-sorozat jelöltjei: (előtag, számjegyek száma) és a tagok.
type Group<'a> = ((&'a str, usize), Vec<Numbered<'a>>);

/// A tagok (`(név, kulcs)`: a kulcs a kiírt blokk a név és a sor nélkül; `None` = a tag nem vonható össze)
/// sorozatai. Egy sorozat: azonos előtag és számjegy-szám, hézagmentes számozás, és a leggyakoribb kulcsot legalább
/// `MIN_ALIKE` tag viseli — ezek az egyformák.
pub(super) fn find(members: &[(&str, Option<String>)]) -> Vec<Series> {
    // (előtag, számjegyek száma) → a tagok, az első előfordulás sorrendjében
    let mut groups: Vec<Group<'_>> = Vec::new();
    for (at, (name, key)) in members.iter().enumerate() {
        if key.is_none() {
            continue;
        }
        let Some((prefix, suffix)) = numbered(name) else {
            continue;
        };
        let Ok(number) = suffix.parse::<u64>() else {
            continue;
        };
        let id = (prefix, suffix.len());
        match groups.iter_mut().find(|(seen, _)| *seen == id) {
            Some((_, list)) => list.push((at, number, suffix)),
            None => groups.push((id, vec![(at, number, suffix)])),
        }
    }
    let mut found = Vec::new();
    for ((prefix, _), list) in groups {
        if list.len() < MIN_ALIKE {
            continue;
        }
        let low = list.iter().map(|(_, number, _)| *number).min().unwrap_or(0);
        let high = list.iter().map(|(_, number, _)| *number).max().unwrap_or(0);
        let mut numbers: Vec<u64> = list.iter().map(|(_, number, _)| *number).collect();
        numbers.sort_unstable();
        numbers.dedup();
        // hézag vagy ismétlődő szám: a nevek nem számolhatók vissza a tartományból
        if numbers.len() != list.len() || high - low + 1 != list.len() as u64 {
            continue;
        }
        // a leggyakoribb kulcs (holtversenynél az előbb látott)
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for (at, _, _) in &list {
            let key = members[*at].1.as_deref().unwrap_or_default();
            match counts.iter_mut().find(|(seen, _)| *seen == key) {
                Some((_, count)) => *count += 1,
                None => counts.push((key, 1)),
            }
        }
        let mut best: Option<(&str, usize)> = None;
        for (key, count) in counts {
            if best.is_none_or(|(_, most)| count > most) {
                best = Some((key, count));
            }
        }
        let Some((common, count)) = best else {
            continue;
        };
        if count < MIN_ALIKE {
            continue;
        }
        let same = |at: usize| members[at].1.as_deref() == Some(common);
        let mut alike: Vec<Numbered<'_>> = list
            .iter()
            .copied()
            .filter(|(at, _, _)| same(*at))
            .collect();
        alike.sort_by_key(|(_, number, _)| *number);
        let (Some(first), Some(last)) = (alike.first().copied(), alike.last().copied()) else {
            continue;
        };
        let mut differ: Vec<(u64, &str)> = list
            .iter()
            .filter(|(at, number, _)| !same(*at) && first.1 < *number && *number < last.1)
            .map(|(_, number, suffix)| (*number, *suffix))
            .collect();
        differ.sort_unstable();
        let mut indexes: Vec<usize> = alike.iter().map(|(at, _, _)| *at).collect();
        indexes.sort_unstable();
        found.push(Series {
            alike: indexes,
            label: format!("{prefix}{}…{}", first.2, last.2),
            differ: differ
                .into_iter()
                .map(|(_, suffix)| suffix.to_owned())
                .collect(),
        });
    }
    found
}

/// A blokkok kiírása: a sorozatok egyforma tagjai egy sorban (az első tag helyén, a közös blokkal), minden más
/// változatlanul. `blocks`: (a tag neve, a sortartomány-jelölése a blokk első sorában — pl. `  L16-25` —, a blokk
/// szövege); `keys`: a tag összevonási kulcsa (`None` = nem vonható össze); `span`: a sorozat tartomány-jelölése az
/// egyforma tagok sorszámaiból (pl. `  L16-1578`).
pub(super) fn write(
    out: &mut String,
    blocks: &[(&str, String, &str)],
    keys: Vec<Option<String>>,
    span: &dyn Fn(&[usize]) -> String,
    lang: Lang,
) {
    let members: Vec<(&str, Option<String>)> = blocks
        .iter()
        .zip(keys)
        .map(|((name, _, _), key)| (*name, key))
        .collect();
    let found = find(&members);
    for (at, (name, range, block)) in blocks.iter().enumerate() {
        let Some(series) = found.iter().find(|series| series.alike.contains(&at)) else {
            out.push_str(block);
            continue;
        };
        if series.alike.first() != Some(&at) {
            continue;
        }
        let text = block.replacen(*name, &series.label, 1).replacen(
            range.as_str(),
            &span(&series.alike),
            1,
        );
        let (head, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
        out.push_str(head);
        out.push_str(&series.note(lang));
        out.push('\n');
        out.push_str(rest);
    }
}

/// Metódus-blokkok kiírása a sorozatok összevonásával. `ranged`: a blokk első sorában a tartomány `  L16-25`
/// (outline), különben csak a kezdősor `  L16` (api); az összevont sor mindkét esetben `  L<első>-<utolsó vége>`.
/// Csak a hívható tagok (`name()`) vonhatók össze.
pub(super) fn write_methods(
    out: &mut String,
    blocks: &[(&crate::model::Method, String)],
    ranged: bool,
    lang: Lang,
) {
    let end = |m: &crate::model::Method| m.end_line.unwrap_or(m.line);
    let rows: Vec<(&str, String, &str)> = blocks
        .iter()
        .map(|(m, block)| {
            let range = if ranged {
                format!("  L{}-{}", m.line, end(m))
            } else {
                format!("  L{}", m.line)
            };
            (m.name.as_str(), range, block.as_str())
        })
        .collect();
    let keys: Vec<Option<String>> = rows
        .iter()
        .zip(blocks)
        .map(|((name, range, block), (m, _))| {
            (super::outline::parens(m) == "()").then(|| key(name, range, block))
        })
        .collect();
    let span = |alike: &[usize]| {
        let start = alike.first().map_or(0, |&at| blocks[at].0.line);
        let last = alike
            .iter()
            .map(|&at| end(blocks[at].0))
            .max()
            .unwrap_or(start);
        format!("  L{start}-{last}")
    };
    write(out, &rows, keys, &span, lang);
}

/// A blokk összevonási kulcsa: a szöveg a tag neve és a sortartomány-jelölése nélkül.
pub(super) fn key(name: &str, range: &str, block: &str) -> String {
    block.replacen(name, "\u{0}", 1).replacen(range, "", 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members(names: &[(&'static str, &'static str)]) -> Vec<(&'static str, Option<String>)> {
        names
            .iter()
            .map(|(name, key)| (*name, Some((*key).to_owned())))
            .collect()
    }

    #[test]
    fn a_numbered_run_with_equal_blocks_is_one_series() {
        let list = members(&[
            ("normalize", "n"),
            ("build01", "a"),
            ("build02", "a"),
            ("build03", "b"),
            ("build04", "a"),
            ("build05", "a"),
            ("build06", "a"),
            ("rebuild", "r"),
        ]);
        let found = find(&list);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].alike, [1, 2, 4, 5, 6]);
        assert_eq!(found[0].label, "build01…06");
        assert_eq!(found[0].differ, ["03"]);
        assert_eq!(
            found[0].note(Lang::En),
            "  (5 alike; 03 differ; --full expands)"
        );
    }

    #[test]
    fn different_call_sets_a_gap_or_a_short_run_are_not_collapsed() {
        // minden blokk más: nincs öt egyforma
        let differing = members(&[
            ("step1", "a"),
            ("step2", "b"),
            ("step3", "c"),
            ("step4", "d"),
            ("step5", "e"),
        ]);
        assert!(find(&differing).is_empty());
        // hézag a számozásban (a 3-as hiányzik)
        let gap = members(&[
            ("step1", "a"),
            ("step2", "a"),
            ("step4", "a"),
            ("step5", "a"),
            ("step6", "a"),
        ]);
        assert!(find(&gap).is_empty());
        // négy tag kevés
        let short = members(&[
            ("step1", "a"),
            ("step2", "a"),
            ("step3", "a"),
            ("step4", "a"),
        ]);
        assert!(find(&short).is_empty());
        // a `save@L5` jelölés nem számozás, a kulcs nélküli tag kimarad
        let marked: Vec<(&str, Option<String>)> =
            (1..=6).map(|_| ("save@L5", Some("a".to_owned()))).collect();
        assert!(find(&marked).is_empty());
        let unkeyed: Vec<(&str, Option<String>)> = vec![
            ("s1", None),
            ("s2", None),
            ("s3", None),
            ("s4", None),
            ("s5", None),
        ];
        assert!(find(&unkeyed).is_empty());
    }

    #[test]
    fn the_series_line_stands_at_the_first_member_with_the_shared_block() {
        let block = |name: &str, line: u32, calls: &str| {
            let range = format!("  L{line}-{}", line + 1);
            let text = format!("  {name}(){range}\n{calls}");
            (range, text)
        };
        let rows: Vec<(String, String, String)> = (1..=6)
            .map(|n| {
                let name = format!("make{n}");
                let calls = if n == 4 {
                    "    helper a, b\n"
                } else {
                    "    helper a\n"
                };
                let (range, text) = block(&name, n * 10, calls);
                (name, range, text)
            })
            .collect();
        let blocks: Vec<(&str, String, &str)> = rows
            .iter()
            .map(|(name, range, text)| (name.as_str(), range.clone(), text.as_str()))
            .collect();
        let keys = blocks
            .iter()
            .map(|(name, range, text)| Some(key(name, range, text)))
            .collect();
        let mut out = String::new();
        write(
            &mut out,
            &blocks,
            keys,
            &|alike: &[usize]| format!("  L10-{}", (alike.len() + 1) * 10 + 1),
            Lang::En,
        );
        assert_eq!(
            out,
            "  make1…6()  L10-61  (5 alike; 4 differ; --full expands)\n    helper a\n  make4()  L40-41\n    helper a, b\n"
        );
    }
}
