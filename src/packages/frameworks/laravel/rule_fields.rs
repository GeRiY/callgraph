//! A `validation` nézet forrása: a valódi validációs helyek mezőnkénti szabályai a PHP-forrásból — a FormRequest
//! (és Livewire) `rules()` visszaadott tömbje, az inline `->validate([..])` / `->validateWithBag('x', [..])` /
//! `Validator::make($x, [..])` / `validator($x, [..])` hívás tömbje (vagy a törzsben értékül adott változója), a
//! Livewire `$rules` property és a `#[Validate('..')]` attribútum. Minden más (seeder-tömb kulcsa, sablon-string,
//! generált TS) kimarad: a szabály-token önmagában nem validáció. Szövegből dolgozik, a megjegyzések előzetes
//! lecserélésével (a bájt-helyek és a sorok megmaradnak). Ami nem értelmezhető, kimarad — soha nem hiba.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::routes::{matching, strip_comments};
use crate::core::srcscan::{self, Dialect};

/// Az osztály-szintű források címkéi (a metódusnév helyén).
const PROPERTY: &str = "$rules";
const ATTRIBUTE: &str = "#[Validate]";
/// A metóduson kívüli (fájl-szintű) hívás címkéje.
const TOP: &str = "__top__";
/// Egy nem literál szabály-kifejezés (`Rule::exists(..)->where(..)`) legfeljebb ennyi karakter.
const MAX_RULE: usize = 60;

/// Egy mező szabályai: `title: required|string|max:255`. Üres `field`: kulcs nélküli elem (`...parent::rules()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldRule {
    pub field: String,
    pub rules: String,
    pub line: u32,
}

/// Egy validációs forrás (osztály + metódus) mezői.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleSource {
    /// Az osztály rövid neve; osztályon kívül (és névtelen osztályban) `None`.
    pub container: Option<String>,
    /// A metódus neve; osztály-szintű forrásnál `$rules` / `#[Validate]`, fájl-szinten `__top__`.
    pub method: String,
    /// A forrás (első) sora: a szabály-tömb nyitása, attribútumnál az attribútum sora.
    pub line: u32,
    pub fields: Vec<FieldRule>,
}

impl RuleSource {
    /// Osztály-szintű forrás-e (`$rules` property, `#[Validate]` attribútum): nem metódushoz tartozik.
    pub(crate) fn is_class_level(&self) -> bool {
        self.method == PROPERTY || self.method == ATTRIBUTE
    }

    /// Metóduson kívüli (fájl-szintű) forrás-e.
    pub(crate) fn is_top(&self) -> bool {
        self.method == TOP
    }
}

/// Egy osztály / metódus törzse: a nyitó és a záró kapcsos zárójel bájt-helye, és a neve.
struct Span {
    from: usize,
    to: usize,
    name: Option<String>,
}

struct Scan<'a> {
    /// A megjegyzés-mentes forrás.
    text: &'a str,
    /// A sorok kezdő bájt-helyei.
    starts: Vec<usize>,
    classes: Vec<Span>,
    methods: Vec<Span>,
    /// A már beolvasott tömbök nyitó helyei (egy tömb egyszer).
    seen: BTreeSet<usize>,
    out: Vec<RuleSource>,
}

/// A forrás (`text`: egy PHP-fájl) validációs forrásai, a soruk szerint rendezve.
pub(crate) fn rule_sources(text: &str) -> Vec<RuleSource> {
    let clean = strip_comments(text);
    let mut starts = vec![0usize];
    starts.extend(clean.match_indices('\n').map(|(i, _)| i + 1));
    let mut scan = Scan {
        text: &clean,
        starts,
        classes: class_spans(&clean),
        methods: method_spans(&clean),
        seen: BTreeSet::new(),
        out: Vec::new(),
    };
    scan.rules_methods();
    scan.inline_calls();
    scan.properties();
    scan.attributes();
    let mut out = scan.out;
    out.sort_by_key(|source| source.line);
    out
}

/// Az osztályok (class / trait / enum) törzsei; a névtelen osztály neve `None`.
fn class_spans(text: &str) -> Vec<Span> {
    static CLASS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:class|trait|enum)\s+(\w+)[^{;(]*\{").expect("valid regex")
    });
    CLASS
        .captures_iter(text)
        .filter_map(|c| {
            let all = c.get(0)?;
            // a `Foo::class` hivatkozás nem osztály-deklaráció
            if text.get(..all.start())?.ends_with("::") {
                return None;
            }
            let open = all.end() - 1;
            let close = matching(text, open, text.len())?;
            let name =
                Some(c[1].to_owned()).filter(|name| name != "extends" && name != "implements");
            Some(Span {
                from: open,
                to: close,
                name,
            })
        })
        .collect()
}

/// A nevesített függvények / metódusok törzsei (a closure nem az: a befoglaló metódusához tartozik).
fn method_spans(text: &str) -> Vec<Span> {
    static FUNCTION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bfunction\s+&?\s*(\w+)\s*\(").expect("valid regex"));
    FUNCTION
        .captures_iter(text)
        .filter_map(|c| {
            let open = c.get(0)?.end() - 1;
            let close = matching(text, open, text.len())?;
            let brace = close + text.get(close..)?.find(['{', ';'])?;
            if text.as_bytes().get(brace) != Some(&b'{') {
                return None;
            }
            let end = matching(text, brace, text.len())?;
            Some(Span {
                from: brace,
                to: end,
                name: Some(c[1].to_owned()),
            })
        })
        .collect()
}

/// A `at` helyet befoglaló legbelső törzs.
fn enclosing(spans: &[Span], at: usize) -> Option<&Span> {
    spans.iter().rfind(|span| span.from < at && at < span.to)
}

/// Ha a `at` helyen tömb-literál kezdődik (`[` vagy `array(`): a nyitó jel helye.
fn array_open(text: &str, at: usize) -> Option<usize> {
    static ARRAY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?i)array\s*\(").expect("valid regex"));
    let rest = text.get(at..)?;
    if rest.starts_with('[') {
        return Some(at);
    }
    ARRAY.find(rest).map(|found| at + found.end() - 1)
}

impl Scan<'_> {
    /// A (1-től számozott) sor a bájt-helyen.
    fn line_of(&self, at: usize) -> u32 {
        u32::try_from(self.starts.partition_point(|&start| start <= at)).unwrap_or(u32::MAX)
    }

    /// A `rules()` metódusok visszaadott tömbjei (`return [..]`, `return array_merge(parent::rules(), [..])`);
    /// ha nincs ilyen, a törzs első tömb-értékadása (`$rules = [..]; … return $rules;`).
    fn rules_methods(&mut self) {
        static RETURN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?i)\breturn\s*(?:array_merge\s*\(\s*(?:[^,\[\]()]+(?:\([^()]*\))?\s*,\s*)?)?(?:\[|array\s*\()",
            )
            .expect("valid regex")
        });
        static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\$\w+\s*=\s*(?:\[|array\s*\()").expect("valid regex")
        });
        let text = self.text;
        let bodies: Vec<(usize, usize)> = self
            .methods
            .iter()
            .filter(|span| span.name.as_deref() == Some("rules"))
            .map(|span| (span.from, span.to))
            .collect();
        for (from, to) in bodies {
            let Some(body) = text.get(from..to) else {
                continue;
            };
            let mut opens: Vec<usize> = RETURN
                .find_iter(body)
                .map(|found| from + found.end() - 1)
                .collect();
            if opens.is_empty() {
                opens = ASSIGN
                    .find_iter(body)
                    .take(1)
                    .map(|found| from + found.end() - 1)
                    .collect();
            }
            for open in opens {
                self.add(open, None);
            }
        }
    }

    /// Az inline validációk: `->validate([..])` / `Request::validate([..])` / `->validateWithBag('x', [..])` első
    /// tömb-argumentuma (vagy változója), a `Validator::make($x, [..])` / `validator($x, [..])` második argumentuma.
    fn inline_calls(&mut self) {
        static CALL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:(?:->|\bRequest\s*::)\s*validate(?:WithBag)?|Validator\s*::\s*make|\bvalidator)\s*\(")
                .expect("valid regex")
        });
        let text = self.text;
        let mut opens = Vec::new();
        for found in CALL.find_iter(text) {
            let open = found.end() - 1;
            let Some(close) = matching(text, open, text.len()) else {
                continue;
            };
            let args = srcscan::split_args(text, open + 1, close, Dialect::Php);
            let arg = if found.as_str().starts_with("->") || found.as_str().starts_with("Request") {
                args.iter()
                    .copied()
                    .find(|&(from, _)| array_open(text, from).is_some())
                    .or_else(|| {
                        args.iter().copied().find(|&(from, _)| {
                            text.get(from..).is_some_and(|rest| rest.starts_with('$'))
                        })
                    })
            } else {
                args.get(1).copied()
            };
            let Some((from, to)) = arg else {
                continue;
            };
            if let Some(at) = array_open(text, from).or_else(|| self.assigned(from, to)) {
                opens.push(at);
            }
        }
        for open in opens {
            self.add(open, None);
        }
    }

    /// A `from..to` argumentum `$változó`: a befoglaló metódusban (azon kívül a fájlban) az első tömb-értékadása.
    fn assigned(&self, from: usize, to: usize) -> Option<usize> {
        let text = self.text;
        let var = text.get(from..to)?.strip_prefix('$').filter(|name| {
            !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        })?;
        let (start, end) =
            enclosing(&self.methods, from).map_or((0, text.len()), |span| (span.from, span.to));
        let pattern = format!(r"\${}\s*=\s*(?:\[|(?i:array)\s*\()", regex::escape(var));
        let found = Regex::new(&pattern).ok()?.find(text.get(start..end)?)?;
        Some(start + found.end() - 1)
    }

    /// A Livewire 2 `protected $rules = [..]` property.
    fn properties(&mut self) {
        static RULES: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?:public|protected|private|var)\s+(?:static\s+)?(?:\??[\w\\]+\s+)?\$rules\s*=\s*(?:\[|(?i:array)\s*\()",
            )
            .expect("valid regex")
        });
        let opens: Vec<usize> = RULES
            .find_iter(self.text)
            .map(|found| found.end() - 1)
            .collect();
        for open in opens {
            self.add(open, Some(PROPERTY));
        }
    }

    /// A Livewire 3 `#[Validate('required|min:3')]` (régi nevén `#[Rule(..)]`) attribútum: a mező az utána álló
    /// property.
    fn attributes(&mut self) {
        static ATTR: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"#\[\s*\\?(?:[\w\\]+\\)?(?:Validate|Rule)\s*\(").expect("valid regex")
        });
        static VAR: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\$(\w+)").expect("valid regex"));
        let text = self.text;
        for found in ATTR.find_iter(text) {
            let open = found.end() - 1;
            let Some(close) = matching(text, open, text.len()) else {
                continue;
            };
            let args = srcscan::split_args(text, open + 1, close, Dialect::Php);
            let Some(arg) = args.first().and_then(|&(from, to)| text.get(from..to)) else {
                continue;
            };
            let arg = arg.strip_prefix("rule:").unwrap_or(arg);
            let Some(field) = text
                .get(close..)
                .and_then(|rest| VAR.captures(rest))
                .map(|c| c[1].to_owned())
            else {
                continue;
            };
            let container = enclosing(&self.classes, open).and_then(|span| span.name.clone());
            let line = self.line_of(found.start());
            let rule = FieldRule {
                field,
                rules: rule_text(arg),
                line,
            };
            self.push(container, ATTRIBUTE.to_owned(), line, vec![rule]);
        }
    }

    /// A `open` helyen nyíló szabály-tömb a forrásához; `label`: osztály-szintű címke (`None`: a befoglaló metódus).
    fn add(&mut self, open: usize, label: Option<&str>) {
        if !self.seen.insert(open) {
            return;
        }
        let fields = self.fields(open);
        if fields.is_empty() {
            return;
        }
        let container = enclosing(&self.classes, open).and_then(|span| span.name.clone());
        let method = match label {
            Some(label) => label.to_owned(),
            None => enclosing(&self.methods, open)
                .and_then(|span| span.name.clone())
                .unwrap_or_else(|| TOP.to_owned()),
        };
        let line = self.line_of(open);
        self.push(container, method, line, fields);
    }

    /// A mezők a forrásukhoz: azonos osztály + metódus egy csoport (a sora a legelső).
    fn push(
        &mut self,
        container: Option<String>,
        method: String,
        line: u32,
        fields: Vec<FieldRule>,
    ) {
        let same = self
            .out
            .iter_mut()
            .find(|source| source.container == container && source.method == method);
        match same {
            Some(source) => {
                source.line = source.line.min(line);
                source.fields.extend(fields);
            }
            None => self.out.push(RuleSource {
                container,
                method,
                line,
                fields,
            }),
        }
    }

    /// A `open` helyen nyíló tömb `'mező' => szabályok` elemei (és a `...kiterítés` elemek). Kulcsos elem nélkül
    /// (lista, Yii-szabály) üres: az nem Laravel szabály-tömb.
    fn fields(&self, open: usize) -> Vec<FieldRule> {
        let text = self.text;
        let Some(close) = matching(text, open, text.len()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut keyed = false;
        for (from, to) in srcscan::split_args(text, open + 1, close, Dialect::Php) {
            let Some(entry) = text.get(from..to) else {
                continue;
            };
            let line = self.line_of(from);
            if entry.starts_with("...") {
                out.push(FieldRule {
                    field: String::new(),
                    rules: shorten(&compact(entry)),
                    line,
                });
                continue;
            }
            let parts = srcscan::split_top(entry, "=>", Dialect::Php);
            if parts.len() < 2 {
                continue;
            }
            let key = parts[0];
            let value = entry.get(key.len() + 2..).unwrap_or("");
            keyed = true;
            out.push(FieldRule {
                field: literal(key).unwrap_or_else(|| compact(key)),
                rules: rule_text(value),
                line,
            });
        }
        if keyed { out } else { Vec::new() }
    }
}

/// Egy sima string-literál belseje (`'required'` → `required`).
fn literal(text: &str) -> Option<String> {
    let t = text.trim();
    let quote = t.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let inner = t.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.is_empty() && !inner.contains(quote)).then(|| inner.to_owned())
}

/// A kifejezés egy sorban: a szóközök összevonva, a láncolt hívás a fogadójához tapasztva.
fn compact(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" ->", "->")
        .replace(" ::", "::")
}

/// Legfeljebb `MAX_RULE` karakter (a többi `…`).
fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_RULE {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(MAX_RULE).collect();
    out.push('…');
    out
}

/// Egy mező szabályai egy sorban: a string-literál változatlan (`required|max:255`), a tömb elemei `|`-rel
/// összefűzve (a nem literál elem — `Rule::in([..])`, `new Enum(..)` — rövidítve), más kifejezés rövidítve.
fn rule_text(value: &str) -> String {
    let t = value.trim();
    if let Some(text) = literal(t) {
        return text;
    }
    if let Some(open) = array_open(t, 0)
        && let Some(close) = matching(t, open, t.len())
        && t.get(close + 1..)
            .is_some_and(|rest| rest.trim().is_empty())
    {
        return srcscan::split_args(t, open + 1, close, Dialect::Php)
            .into_iter()
            .filter_map(|(from, to)| t.get(from..to))
            .map(|item| literal(item).unwrap_or_else(|| shorten(&compact(item))))
            .collect::<Vec<_>>()
            .join("|");
    }
    shorten(&compact(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(source: &RuleSource) -> Vec<String> {
        source
            .fields
            .iter()
            .map(|f| format!("L{} {}: {}", f.line, f.field, f.rules))
            .collect()
    }

    const REQUEST: &str = r"<?php

namespace App\Http\Requests;

class StoreBookRequest extends FormRequest
{
    public function rules(): array
    {
        return [
            // 'ghost' => 'required',
            'title' => ['required', 'string', 'max:255'],
            'isbn' => 'nullable|digits:13',
            'shelf_id' => [
                'required',
                Rule::exists('shelves', 'id')
                    ->whereNull('deleted_at'),
            ],
            'tags.*' => ['string'],
            ...$this->extraRules(),
        ];
    }

    public function messages(): array
    {
        return ['title.required' => 'Kell cím.', 'email' => 'x'];
    }
}
";

    #[test]
    fn form_request_rules_give_one_line_per_field() {
        let sources = rule_sources(REQUEST);
        assert_eq!(sources.len(), 1, "{sources:?}");
        let source = &sources[0];
        assert_eq!(source.container.as_deref(), Some("StoreBookRequest"));
        assert_eq!((source.method.as_str(), source.line), ("rules", 9));
        assert!(!source.is_class_level() && !source.is_top());
        assert_eq!(
            lines(source),
            vec![
                "L11 title: required|string|max:255",
                "L12 isbn: nullable|digits:13",
                "L13 shelf_id: required|Rule::exists('shelves', 'id')->whereNull('deleted_at')",
                "L18 tags.*: string",
                "L19 : ...$this->extraRules()",
            ]
        );
    }

    const CONTROLLER: &str = r"<?php

class BookController
{
    private const KEYS = ['email' => 'x', 'required' => true];

    public function store(Request $request)
    {
        $data = $request->validate([
            'email' => 'required|email',
            'age' => ['nullable', 'integer'],
        ]);
        $request->session()->invalidate();
        $this->service->validate($token, $purpose);
    }

    public function update(Request $request)
    {
        $rules = ['name' => 'required'];
        $request->validate($rules);
        Validator::make($request->all(), [
            'note' => ['max:500'],
        ])->validate();
    }

    public function seed()
    {
        return ['email' => 'a@b.c', 'role' => 'required'];
    }
}
";

    #[test]
    fn inline_validation_is_read_and_plain_arrays_are_not() {
        let sources = rule_sources(CONTROLLER);
        let got: Vec<(&str, u32, Vec<String>)> = sources
            .iter()
            .map(|s| (s.method.as_str(), s.line, lines(s)))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "store",
                    9,
                    vec![
                        "L10 email: required|email".to_owned(),
                        "L11 age: nullable|integer".to_owned(),
                    ]
                ),
                (
                    "update",
                    19,
                    vec![
                        "L19 name: required".to_owned(),
                        "L22 note: max:500".to_owned(),
                    ]
                ),
            ]
        );
    }

    #[test]
    fn livewire_rules_property_and_validate_attribute() {
        let text = r"<?php

class EditPost extends Component
{
    #[Validate('required|min:3')]
    public string $title = '';

    #[Validate(['required', 'email'])]
    public $email;

    protected $rules = [
        'body' => 'required',
    ];
}

Route::post('/x', function (Request $request) {
    $request->validate(['q' => 'string']);
});
";
        let sources = rule_sources(text);
        let got: Vec<(Option<&str>, &str, Vec<String>)> = sources
            .iter()
            .map(|s| (s.container.as_deref(), s.method.as_str(), lines(s)))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    Some("EditPost"),
                    "#[Validate]",
                    vec![
                        "L5 title: required|min:3".to_owned(),
                        "L8 email: required|email".to_owned(),
                    ]
                ),
                (
                    Some("EditPost"),
                    "$rules",
                    vec!["L12 body: required".to_owned()]
                ),
                (None, "__top__", vec!["L17 q: string".to_owned()]),
            ]
        );
        assert!(sources[0].is_class_level() && sources[2].is_top());
    }

    #[test]
    fn a_long_rule_expression_is_shortened() {
        let text = "<?php\nclass R {\n    public function rules() {\n        return ['a' => $this->flag ? ['required', 'string', 'max:255', 'min:3'] : ['nullable', 'string', 'max:255']];\n    }\n}\n";
        let sources = rule_sources(text);
        let rules = &sources[0].fields[0].rules;
        assert!(
            rules.starts_with("$this->flag ? ['required'") && rules.ends_with('…'),
            "{rules}"
        );
        assert_eq!(rules.chars().count(), MAX_RULE + 1);
    }
}
