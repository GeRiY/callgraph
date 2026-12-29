//! Egy tulajdonság (mező) minden hozzáférése egy PHP-fájlban: `$x->mezo`, `$x?->mezo`, `X::$mezo` — írásnál a művelettel
//! (`=`, `.=`, `??=`, `[]=`, `++`, `unset` …), a tartalmazó osztállyal és függvénnyel, a fogadó alakjával. Mellette a fájl
//! osztályai (ős, használt trait-ek, deklarálja-e a mezőt, van-e `__get` / `__set`). A `field` parancs általános
//! (nem Laravel-modell) módja olvassa (`crate::field`); a projekt-gráfba nem kerül.
//!
//! A változón / kifejezésen át elért helyek (`$order->mezo`, `$this->current->mezo`) a fogadó típusát is kapják, ha a
//! hívás-bejáró típuskövetése ismeri (`calls::receiver_types`: típusos paraméter, promotált konstruktor-paraméter,
//! típusos / `@var` property, `new X`) — kérésre, a fájl második bejárásával; az index formátuma nem változik.

use std::collections::{HashMap, HashSet};

use mago_span::HasSpan;
use mago_syntax::cst::Sequence;
use mago_syntax::cst::cst::*;
use mago_syntax::walker::{Walker, walk_program};

use crate::lang::php::parser::{MagoAdapter, ParsedFile, PhpParser};

/// A hozzáférés fogadója.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Receiver {
    /// `$this->mezo`
    This,
    /// `self::$mezo`, `static::$mezo`, `parent::$mezo`, `Osztaly::$mezo` (a név, ahogy a forrásban áll).
    Class(String),
    /// `$valtozo->mezo` (a változó neve `$` nélkül).
    Var(String),
    /// Más kifejezés (`$a->b->mezo`, `f()->mezo` …).
    Expr,
}

/// Egy hozzáférés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PropertySite {
    pub line: u32,
    /// Írásnál a művelet (`=`, `.=`, `[]=`, `++`, `unset` …); olvasásnál `None`.
    pub write: Option<String>,
    pub receiver: Receiver,
    /// A tartalmazó osztály / trait / enum rövid neve.
    pub class: Option<String>,
    /// A tartalmazó metódus / függvény neve (closure-ben is a külsőé).
    pub function: Option<String>,
    /// A fogadó (`$valtozo`, `$this->prop`, `f()`) feloldott osztálya, ha a hívás-bejáró típuskövetése ismeri: típusos
    /// paraméter, promotált konstruktor-paraméter, típusos / `@var` property, `new X` (`calls::receiver_types`).
    pub receiver_type: Option<String>,
    /// A típus nem deklarációból, hanem a változó egy nem-`new` értékadásából (hívás eredményéből) következtetett:
    /// arra elég, hogy az osztályé legyen a hely, arra nem, hogy más osztályéként kimaradjon.
    pub inferred: bool,
}

/// A fájl egy osztály-szerű deklarációja.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassDecl {
    pub name: String,
    /// A fájl névtere (`App\Models`), ha van.
    pub namespace: Option<String>,
    /// `class`, `trait`, `interface`, `enum`
    pub kind: &'static str,
    pub line: u32,
    /// Az ős rövid neve (`extends`).
    pub parent: Option<String>,
    /// A megvalósított (interfésznél: kiterjesztett) interfészek rövid nevei.
    pub implements: Vec<String>,
    /// A `use`-olt trait-ek rövid nevei.
    pub traits: Vec<String>,
    /// A mező deklarációjának sora (property vagy promotált konstruktor-paraméter), ha itt deklarált.
    pub declares: Option<u32>,
    /// A deklaráció típusa és láthatósága (`protected string`), ha van.
    pub declared_as: Option<String>,
    /// Van-e `__get` / `__set` (mágikus tulajdonságok).
    pub magic: bool,
}

/// A fájl eredménye.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PropertySites {
    pub classes: Vec<ClassDecl>,
    pub sites: Vec<PropertySite>,
}

/// A `field` nevű tulajdonság hozzáférései és a fájl osztályai.
pub(crate) fn property_sites(path: &str, source: &[u8], field: &str) -> PropertySites {
    MagoAdapter.parse(path, source, |parsed| {
        let mut state = State {
            parsed,
            field: field.trim_start_matches('$'),
            namespace: namespace_of(source),
            classes: Vec::new(),
            stack: Vec::new(),
            functions: Vec::new(),
            writes: HashMap::new(),
            sites: Vec::new(),
            offsets: Vec::new(),
            reassigned: HashSet::new(),
        };
        walk_program(&Collector, parsed.program, &mut state);
        // a fogadó-típusok csak akkor kellenek (második bejárás), ha van változón / kifejezésen át elért hely
        let typed = |receiver: &Receiver| matches!(receiver, Receiver::Var(_) | Receiver::Expr);
        if state.sites.iter().any(|site| typed(&site.receiver)) {
            let types = super::calls::receiver_types(parsed);
            for (site, offset) in state.sites.iter_mut().zip(&state.offsets) {
                if typed(&site.receiver) {
                    site.receiver_type = types.get(offset).cloned();
                }
            }
        }
        PropertySites {
            classes: state.classes,
            sites: state.sites,
        }
    })
}

/// A fájl névtere a forrásból (`namespace App\Models;` vagy `namespace App\Models {`): az első ilyen sor.
fn namespace_of(source: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(source);
    text.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("<?php").map_or(line, str::trim_start);
        let name = line.strip_prefix("namespace ")?;
        let name = name
            .trim_end_matches(|c: char| c == ';' || c == '{' || c.is_whitespace())
            .trim_start_matches('\\');
        (!name.is_empty()).then(|| name.to_owned())
    })
}

struct State<'p, 'a> {
    parsed: &'p ParsedFile<'a>,
    field: &'p str,
    namespace: Option<String>,
    classes: Vec<ClassDecl>,
    /// A nyitott osztály-szerű deklarációk (anonim osztálynál `None`).
    stack: Vec<Option<String>>,
    /// A nyitott metódusok / függvények.
    functions: Vec<String>,
    /// Az írás-célként megjelölt hozzáférések kezdő offsete → a művelet.
    writes: HashMap<u32, String>,
    sites: Vec<PropertySite>,
    /// A helyek kezdő offsete (a `sites`-szal párhuzamosan): a fogadó-típusok kulcsa.
    offsets: Vec<u32>,
    /// Az aktuális függvényben nem-`new` értékkel felülírt változók (`$` nélkül): a típusuk csak következtetett.
    reassigned: HashSet<String>,
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Az utolsó névtér-tag: `\App\Models\User` → `User`.
fn short(name: &str) -> String {
    name.rsplit('\\').next().unwrap_or(name).to_owned()
}

impl State<'_, '_> {
    fn open_class(
        &mut self,
        kind: &'static str,
        name: &[u8],
        span: mago_span::Span,
        (parent, implements): (Option<String>, Vec<String>),
        members: &Sequence<'_, ClassLikeMember<'_>>,
    ) {
        let name = lossy(name);
        let mut decl = ClassDecl {
            name: name.clone(),
            namespace: self.namespace.clone(),
            kind,
            line: self.parsed.line_of(span.start.offset),
            parent,
            implements,
            traits: Vec::new(),
            declares: None,
            declared_as: None,
            magic: false,
        };
        for member in members.iter() {
            match member {
                ClassLikeMember::TraitUse(u) => decl.traits.extend(
                    u.trait_names
                        .iter()
                        .map(|t| short(&self.parsed.text(t.span()))),
                ),
                ClassLikeMember::Property(p) => self.property(p, &mut decl),
                ClassLikeMember::Method(m) => {
                    let method = lossy(m.name.value);
                    if method.eq_ignore_ascii_case("__get") || method.eq_ignore_ascii_case("__set")
                    {
                        decl.magic = true;
                    }
                    if method.eq_ignore_ascii_case("__construct") {
                        for param in m.parameter_list.parameters.iter() {
                            if param.modifiers.is_empty() || !self.is_field(param.variable.name) {
                                continue;
                            }
                            decl.declares
                                .get_or_insert(self.parsed.line_of(param.span().start.offset));
                            decl.declared_as.get_or_insert_with(|| {
                                self.describe(&param.modifiers, param.hint.as_ref())
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        self.classes.push(decl);
        self.stack.push(Some(name));
    }

    fn property(&self, p: &Property<'_>, decl: &mut ClassDecl) {
        let (modifiers, hint, items): (_, _, Vec<&PropertyItem<'_>>) = match p {
            Property::Plain(p) => (&p.modifiers, p.hint.as_ref(), p.items.iter().collect()),
            Property::Hooked(p) => (&p.modifiers, p.hint.as_ref(), vec![&p.item]),
        };
        for item in items {
            let variable = match item {
                PropertyItem::Abstract(i) => &i.variable,
                PropertyItem::Concrete(i) => &i.variable,
            };
            if self.is_field(variable.name) {
                decl.declares
                    .get_or_insert(self.parsed.line_of(variable.span().start.offset));
                decl.declared_as
                    .get_or_insert_with(|| self.describe(modifiers, hint));
            }
        }
    }

    /// `protected ?string` — a módosítók és a típus a forrás szerint.
    fn describe(&self, modifiers: &Sequence<'_, Modifier<'_>>, hint: Option<&Hint<'_>>) -> String {
        let mut parts: Vec<String> = modifiers
            .iter()
            .map(|m| self.parsed.text(m.span()))
            .collect();
        if let Some(hint) = hint {
            parts.push(self.parsed.text(hint.span()));
        }
        parts.join(" ")
    }

    fn is_field(&self, name: &[u8]) -> bool {
        let name = name.strip_prefix(b"$").unwrap_or(name);
        name == self.field.as_bytes()
    }

    fn close_class(&mut self) {
        self.stack.pop();
    }

    /// Írás-célként jelöli a kifejezés tulajdonság-hozzáférését (tömb-elem / -hozzáfűzés és lista-bontás belsejében is).
    fn mark(&mut self, target: &Expression<'_>, op: &str) {
        match target.unparenthesized() {
            Expression::Access(Access::Property(a)) => {
                self.writes.insert(a.span().start.offset, op.to_owned());
            }
            Expression::Access(Access::StaticProperty(a)) => {
                self.writes.insert(a.span().start.offset, op.to_owned());
            }
            Expression::ArrayAccess(a) => self.mark(a.array, if op == "=" { "[]=" } else { op }),
            Expression::ArrayAppend(a) => self.mark(a.array, if op == "=" { "[]=" } else { op }),
            Expression::Array(Array { elements, .. }) | Expression::List(List { elements, .. }) => {
                for element in elements.iter() {
                    match element {
                        ArrayElement::KeyValue(e) => self.mark(e.value, op),
                        ArrayElement::Value(e) => self.mark(e.value, op),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn record(&mut self, offset: u32, receiver: Receiver) {
        let inferred = matches!(&receiver, Receiver::Var(name) if self.reassigned.contains(name));
        self.offsets.push(offset);
        self.sites.push(PropertySite {
            line: self.parsed.line_of(offset),
            write: self.writes.get(&offset).cloned(),
            receiver,
            class: self.stack.last().cloned().flatten(),
            function: self.functions.last().cloned(),
            receiver_type: None,
            inferred,
        });
    }

    /// A függvény belépése: a változók következtetett típusai nem öröklődnek át.
    fn open_function(&mut self, name: &[u8]) {
        self.functions.push(lossy(name));
        self.reassigned.clear();
    }

    /// `$x = <érték>`: `new X`-nél a típus biztos, minden más értéknél csak következtetett.
    fn note_assignment(&mut self, n: &Assignment<'_>) {
        if !n.operator.is_assign() {
            return;
        }
        let Expression::Variable(Variable::Direct(v)) = n.lhs.unparenthesized() else {
            return;
        };
        let name = lossy(v.name.strip_prefix(b"$").unwrap_or(v.name));
        if matches!(n.rhs.unparenthesized(), Expression::Instantiation(_)) {
            self.reassigned.remove(&name);
        } else {
            self.reassigned.insert(name);
        }
    }

    fn receiver(&self, object: &Expression<'_>) -> Receiver {
        match object.unparenthesized() {
            Expression::Variable(Variable::Direct(v)) => {
                let name = lossy(v.name.strip_prefix(b"$").unwrap_or(v.name));
                if name == "this" {
                    Receiver::This
                } else {
                    Receiver::Var(name)
                }
            }
            _ => Receiver::Expr,
        }
    }
}

struct Collector;

impl<'ast, 'arena, 'p, 'a> Walker<'ast, 'arena, State<'p, 'a>> for Collector {
    fn walk_in_class(&self, n: &'ast Class<'arena>, s: &mut State<'p, 'a>) {
        let parent = n.extends.as_ref().and_then(|e| {
            e.types
                .iter()
                .next()
                .map(|t| short(&s.parsed.text(t.span())))
        });
        let implements = n
            .implements
            .as_ref()
            .map(|i| {
                i.types
                    .iter()
                    .map(|t| short(&s.parsed.text(t.span())))
                    .collect()
            })
            .unwrap_or_default();
        s.open_class(
            "class",
            n.name.value,
            n.span(),
            (parent, implements),
            &n.members,
        );
    }
    fn walk_out_class(&self, _: &'ast Class<'arena>, s: &mut State<'p, 'a>) {
        s.close_class();
    }
    fn walk_in_trait(&self, n: &'ast Trait<'arena>, s: &mut State<'p, 'a>) {
        s.open_class(
            "trait",
            n.name.value,
            n.span(),
            (None, Vec::new()),
            &n.members,
        );
    }
    fn walk_out_trait(&self, _: &'ast Trait<'arena>, s: &mut State<'p, 'a>) {
        s.close_class();
    }
    fn walk_in_interface(&self, n: &'ast Interface<'arena>, s: &mut State<'p, 'a>) {
        let extends = n
            .extends
            .as_ref()
            .map(|e| {
                e.types
                    .iter()
                    .map(|t| short(&s.parsed.text(t.span())))
                    .collect()
            })
            .unwrap_or_default();
        s.open_class(
            "interface",
            n.name.value,
            n.span(),
            (None, extends),
            &n.members,
        );
    }
    fn walk_out_interface(&self, _: &'ast Interface<'arena>, s: &mut State<'p, 'a>) {
        s.close_class();
    }
    fn walk_in_enum(&self, n: &'ast Enum<'arena>, s: &mut State<'p, 'a>) {
        let implements = n
            .implements
            .as_ref()
            .map(|i| {
                i.types
                    .iter()
                    .map(|t| short(&s.parsed.text(t.span())))
                    .collect()
            })
            .unwrap_or_default();
        s.open_class(
            "enum",
            n.name.value,
            n.span(),
            (None, implements),
            &n.members,
        );
    }
    fn walk_out_enum(&self, _: &'ast Enum<'arena>, s: &mut State<'p, 'a>) {
        s.close_class();
    }
    fn walk_in_anonymous_class(&self, _: &'ast AnonymousClass<'arena>, s: &mut State<'p, 'a>) {
        s.stack.push(None);
    }
    fn walk_out_anonymous_class(&self, _: &'ast AnonymousClass<'arena>, s: &mut State<'p, 'a>) {
        s.close_class();
    }

    fn walk_in_method(&self, n: &'ast Method<'arena>, s: &mut State<'p, 'a>) {
        s.open_function(n.name.value);
    }
    fn walk_out_method(&self, _: &'ast Method<'arena>, s: &mut State<'p, 'a>) {
        s.functions.pop();
    }
    fn walk_in_function(&self, n: &'ast Function<'arena>, s: &mut State<'p, 'a>) {
        s.open_function(n.name.value);
    }
    fn walk_out_function(&self, _: &'ast Function<'arena>, s: &mut State<'p, 'a>) {
        s.functions.pop();
    }

    fn walk_in_assignment(&self, n: &'ast Assignment<'arena>, s: &mut State<'p, 'a>) {
        let op = s.parsed.text(n.operator.span());
        s.mark(n.lhs, op.trim());
        s.note_assignment(n);
    }
    fn walk_in_unary_prefix(&self, n: &'ast UnaryPrefix<'arena>, s: &mut State<'p, 'a>) {
        if n.operator.is_increment_or_decrement() {
            let op = s.parsed.text(n.operator.span());
            s.mark(n.operand, op.trim());
        }
    }
    fn walk_in_unary_postfix(&self, n: &'ast UnaryPostfix<'arena>, s: &mut State<'p, 'a>) {
        let op = s.parsed.text(n.operator.span());
        s.mark(n.operand, op.trim());
    }
    fn walk_in_unset(&self, n: &'ast Unset<'arena>, s: &mut State<'p, 'a>) {
        for value in n.values.iter() {
            s.mark(value, "unset");
        }
    }

    fn walk_in_property_access(&self, n: &'ast PropertyAccess<'arena>, s: &mut State<'p, 'a>) {
        if let ClassLikeMemberSelector::Identifier(p) = &n.property
            && s.is_field(p.value)
        {
            let receiver = s.receiver(n.object);
            s.record(n.span().start.offset, receiver);
        }
    }
    fn walk_in_null_safe_property_access(
        &self,
        n: &'ast NullSafePropertyAccess<'arena>,
        s: &mut State<'p, 'a>,
    ) {
        if let ClassLikeMemberSelector::Identifier(p) = &n.property
            && s.is_field(p.value)
        {
            let receiver = s.receiver(n.object);
            s.record(n.span().start.offset, receiver);
        }
    }
    fn walk_in_static_property_access(
        &self,
        n: &'ast StaticPropertyAccess<'arena>,
        s: &mut State<'p, 'a>,
    ) {
        let Variable::Direct(v) = &n.property else {
            return;
        };
        if !s.is_field(v.name) {
            return;
        }
        let class = short(&s.parsed.text(n.class.span()));
        s.record(n.span().start.offset, Receiver::Class(class));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"<?php
namespace App;

class Order extends Model
{
    use HasStatus;
    protected ?string $status = null;

    public function cancel(): void
    {
        $this->status = 'cancelled';
        $this->log[] = $this->status;
    }

    public function touch(): void
    {
        $this->status .= '!';
        $this->count++;
        unset($this->status);
        [$this->status, $x] = f();
    }
}

class Shipment
{
    public function __construct(private string $status) {}

    public function ship(Order $order): void
    {
        $order->status = 'shipped';
        echo $order?->status;
        $fn = function () use ($order) { $order->status ??= 'x'; };
        $this->items[0]->status = 'y';
    }
}

function helper($o) { return $o->status; }
"#;

    fn sites() -> PropertySites {
        property_sites("a.php", SRC.as_bytes(), "status")
    }

    #[test]
    fn finds_reads_and_every_kind_of_write_with_context() {
        let found = sites();
        type Row<'a> = (u32, Option<&'a str>, Option<&'a str>, Option<&'a str>);
        let rows: Vec<Row<'_>> = found
            .sites
            .iter()
            .map(|s| {
                (
                    s.line,
                    s.write.as_deref(),
                    s.class.as_deref(),
                    s.function.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (11, Some("="), Some("Order"), Some("cancel")),
                (12, None, Some("Order"), Some("cancel")),
                (17, Some(".="), Some("Order"), Some("touch")),
                (19, Some("unset"), Some("Order"), Some("touch")),
                (20, Some("="), Some("Order"), Some("touch")),
                (30, Some("="), Some("Shipment"), Some("ship")),
                (31, None, Some("Shipment"), Some("ship")),
                (32, Some("??="), Some("Shipment"), Some("ship")),
                (33, Some("="), Some("Shipment"), Some("ship")),
                (37, None, None, Some("helper")),
            ]
        );
        assert_eq!(found.sites[0].receiver, Receiver::This);
        assert_eq!(found.sites[5].receiver, Receiver::Var("order".into()));
        assert_eq!(found.sites[8].receiver, Receiver::Expr);
    }

    #[test]
    fn receivers_carry_the_tracked_type_and_classes_their_namespace() {
        let src = "<?php\nnamespace App;\nuse App\\Models\\Order;\nclass Report implements Countable\n{\n    /** @var Order */\n    private $current;\n    public function run(Ticket $ticket, $loose)\n    {\n        $made = new Order();\n        $found = Order::find(1);\n        return [$ticket->status, $loose->status, $this->current->status, $made->status, $found->status];\n    }\n}\n";
        let found = property_sites("r.php", src.as_bytes(), "status");
        let types: Vec<(Option<&str>, bool)> = found
            .sites
            .iter()
            .map(|s| (s.receiver_type.as_deref(), s.inferred))
            .collect();
        assert_eq!(
            types,
            vec![
                // típusos paraméter
                (Some("App\\Ticket"), false),
                // típus nélkül
                (None, false),
                // `@var` property
                (Some("App\\Models\\Order"), false),
                // `new X`
                (Some("App\\Models\\Order"), false),
                // hívás eredménye: csak következtetett
                (Some("App\\Models\\Order"), true),
            ]
        );
        assert_eq!(found.classes[0].namespace.as_deref(), Some("App"));
        assert_eq!(found.classes[0].implements, vec!["Countable".to_owned()]);
        // `$this` fogadónál nincs típus-keresés
        assert_eq!(sites().sites[0].receiver_type, None);
    }

    #[test]
    fn a_declared_type_survives_an_unrelated_assignment_in_the_method() {
        let src = "<?php\nnamespace App;\nclass Report\n{\n    private Order $current;\n    public function run(Ticket $ticket)\n    {\n        $made = new Invoice();\n        $other = $this->load();\n        return [$ticket->status, $this->current->status, $made->status];\n    }\n}\n";
        let found = property_sites("r.php", src.as_bytes(), "status");
        let types: Vec<Option<&str>> = found
            .sites
            .iter()
            .map(|s| s.receiver_type.as_deref())
            .collect();
        assert_eq!(
            types,
            vec![
                Some("App\\Ticket"),
                Some("App\\Order"),
                Some("App\\Invoice")
            ]
        );
    }
    #[test]
    fn array_element_writes_and_increments_count_as_writes() {
        let found = property_sites(
            "b.php",
            b"<?php\nclass A { function f() { $this->items[] = 1; $this->items['k'] = 2; ++$this->n; $this->n--; A::$items = []; } }\n",
            "items",
        );
        let ops: Vec<_> = found.sites.iter().map(|s| s.write.as_deref()).collect();
        assert_eq!(ops, vec![Some("[]="), Some("[]="), Some("=")]);
        assert_eq!(found.sites[2].receiver, Receiver::Class("A".into()));
        let n = property_sites(
            "b.php",
            b"<?php\nclass A { function f() { ++$this->n; $this->n--; } }\n",
            "n",
        );
        let ops: Vec<_> = n.sites.iter().map(|s| s.write.as_deref()).collect();
        assert_eq!(ops, vec![Some("++"), Some("--")]);
    }

    #[test]
    fn records_the_classes_with_parent_traits_declaration_and_magic() {
        let found = sites();
        let order = &found.classes[0];
        assert_eq!(order.name, "Order");
        assert_eq!(order.parent.as_deref(), Some("Model"));
        assert_eq!(order.traits, vec!["HasStatus".to_owned()]);
        assert_eq!(order.declares, Some(7));
        assert_eq!(order.declared_as.as_deref(), Some("protected ?string"));
        let shipment = &found.classes[1];
        assert_eq!(shipment.declares, Some(26));
        assert_eq!(shipment.declared_as.as_deref(), Some("private string"));
        let magic = property_sites(
            "m.php",
            b"<?php\nclass M { public function __get($k) {} }\n",
            "x",
        );
        assert!(magic.classes[0].magic);
        assert_eq!(magic.classes[0].declares, None);
    }
}
