//! Relatív behúzás: a beküldött tartalom közös behúzását levágjuk, és a cél helyének behúzását tesszük elé — a
//! tartalmon belüli (relatív) behúzás megmarad. Így az agent behúzás nélkül (vagy tetszőleges közös behúzással)
//! írhat, és a beágyazott kódnál sem kell soronként 8–16 szóközt kiírnia. Tiszta függvények.

/// Egy sor vezető szóközei / tabjai.
pub fn leading(line: &str) -> &str {
    let rest = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - rest.len()]
}

/// A fájl behúzás-egysége: tab, ha a behúzott sorok tabbal kezdődnek; különben a legkisebb nem nulla szóköz-
/// behúzás (2 vagy 4 a jellemző); ha nincs behúzott sor, 4 szóköz.
pub fn unit(lines: &[String]) -> String {
    let mut tabs = 0usize;
    let mut spaces = 0usize;
    let mut smallest = usize::MAX;
    for line in lines.iter().filter(|l| !l.trim().is_empty()) {
        let lead = leading(line);
        if lead.starts_with('\t') {
            tabs += 1;
        } else if !lead.is_empty() {
            spaces += 1;
            smallest = smallest.min(lead.len());
        }
    }
    if tabs > spaces {
        "\t".to_owned()
    } else if smallest == usize::MAX || smallest > 8 {
        "    ".to_owned()
    } else {
        " ".repeat(smallest)
    }
}

/// A tartalom átbehúzása: a nem üres sorok közös behúzását levágja, és a `base`-t teszi eléjük; az üres sorok
/// üresek maradnak (nem kapnak záró szóközt).
pub fn reindent(content: &[String], base: &str) -> Vec<String> {
    let common = content
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| leading(l))
        .reduce(common_prefix)
        .unwrap_or("")
        .len();
    content
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                format!("{base}{}", &line[common.min(line.len())..])
            }
        })
        .collect()
}

fn common_prefix<'a>(a: &'a str, b: &'a str) -> &'a str {
    let len = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    &a[..len]
}

/// Blokkot nyit-e a sor (a következő sor egy szinttel beljebb kerül): `{`, `(`, `[` vagy (Python / YAML) `:` a végén.
pub fn opens_block(line: &str) -> bool {
    let trimmed = line.trim_end();
    // a sor végi megjegyzés nem számít (`foo() { // x`)
    let code = trimmed
        .split_once("//")
        .map_or(trimmed, |(code, _)| code)
        .trim_end();
    code.ends_with(['{', '(', '[', ':'])
}

/// Az első nem üres sor behúzása a `lines[from..]` tartományban (ha nincs ilyen, üres).
pub fn first_indent(lines: &[String], from: usize) -> String {
    lines
        .iter()
        .skip(from)
        .find(|l| !l.trim().is_empty())
        .map(|l| leading(l).to_owned())
        .unwrap_or_default()
}
