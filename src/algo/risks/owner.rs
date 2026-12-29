//! Saját hatókörű írás: a beírt példány a bejelentkezett felhasználó, vagy csak az ő relációin át érhető el?
//!
//! A forrásutasításból vett fogadót (`$user->themes()` a `->create(` előtt) követi vissza: felhasználó-kifejezés
//! (`auth()->user()`, `$request->user()`), `Authenticatable` / `#[CurrentUser]` paraméter és property, helyi
//! értékadás, illetve a hívó azonos pozíciójú / nevű argumentuma (legfeljebb `MAX_HOPS` ugrás). Ami nem dönthető el:
//! `Unknown`. Az argumentumokat a hívó forrásából vesszük: a tárolt (szűkített) gráf a PHP-argumentumokat nem tartja meg.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use super::authz::ClassRef;
use crate::algo::effects::{DEFAULT_DEPTH, Entry};
use crate::algo::{CallGraph, Certainty, NodeId};
use crate::model::{Call, FileGraph, Method, within_caller};

/// Ennyi hívón át követjük a paramétert / változót.
const MAX_HOPS: usize = 5;

/// A bejelentkezett felhasználó (vagy az azonosítója) bárhol egy feltételben.
static USER_EXPR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\?(?:\bAuth::(?:guard\([^()]*\)->)?(?:id|user)\(\)|\bauth\([^()]*\)->(?:guard\([^()]*\)->)?(?:id|user)\(\)|(?:\$request|\brequest\(\))->user\([^()]*\))")
        .expect("valid regex")
});

/// `$valtozo` vagy `$valtozo->tag`.
static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$(\w+)(?:->(\w+))?").expect("valid regex"));

/// Friss rekordot adó jobb oldal: `Model::create(..)`, `Model::query()->create(..)`, `new Model`.
static CREATES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:\\?[\w\\]+::(?:query\(\)->)?(?:create|forceCreate|createQuietly)\(|new [A-Z\\])",
    )
    .expect("valid regex")
});

/// Rekordot lekérő metódusnevek: a felhasználót paraméterül kapva az eredmény az ő hatóköre.
static RETRIEVES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:get|find|where|fetch|load|search|list|query|paginate|accessible|owned)|For|By|Accessible|Owned|User")
        .expect("valid regex")
});

/// A felhasználó-kifejezések eleje.
static AUTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\\?(?:(?:Illuminate\\Support\\Facades\\)?Auth::(?:guard\([^()]*\)->)?user\(\)|auth\([^()]*\)->(?:guard\([^()]*\)->)?user\(\)|request\(\)->user\([^()]*\))")
        .expect("valid regex")
});

/// A saját azonosító egy létrehozás adataiban: a tulajdon nem zárható ki.
static SELF_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\$(?:this->)?user->(?:id\b|getKey\(\))|[aA]uth(?:\(\)->|::)id\(\)|->user\(\)->id\b",
    )
    .expect("valid regex")
});

/// A beírt példány gazdája; a sorrend a súlyosság (a nagyobb nyer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Subject {
    /// A bejelentkezett felhasználó (vagy az ő relációja).
    Own,
    Unknown,
    /// Más: route-kötött modell, `Model::find`, statikus létrehozás.
    Other,
}

/// Egy utasítás a forrásban (kommentek és sztring-tartalmak nélkül): (első sor, utolsó sor, szöveg).
type Statement = (u32, u32, String);

/// Egy akció tulajdonos-elemzése.
pub(super) struct Owner<'a, 'g> {
    graph: &'g CallGraph,
    by_path: &'g HashMap<&'a str, &'a FileGraph>,
    classes: &'g HashMap<String, ClassRef<'a>>,
    read: &'g dyn Fn(&str) -> Option<String>,
    starts: &'g [NodeId],
    /// Hívott → (hívó, hívási sor) az akcióból biztos éleken elérhető részgráfban.
    parents: HashMap<NodeId, Vec<(NodeId, u32)>>,
    texts: RefCell<HashMap<String, Option<Rc<str>>>>,
}

impl<'a, 'g> Owner<'a, 'g> {
    pub(super) fn new(
        graph: &'g CallGraph,
        by_path: &'g HashMap<&'a str, &'a FileGraph>,
        classes: &'g HashMap<String, ClassRef<'a>>,
        read: &'g dyn Fn(&str) -> Option<String>,
        starts: &'g [NodeId],
    ) -> Self {
        let mut parents: HashMap<NodeId, Vec<(NodeId, u32)>> = HashMap::new();
        let mut seen: HashSet<NodeId> = starts.iter().copied().collect();
        let mut queue: VecDeque<(NodeId, usize)> = starts.iter().map(|&s| (s, 0)).collect();
        while let Some((node, depth)) = queue.pop_front() {
            if depth >= DEFAULT_DEPTH || seen.len() > 2000 {
                continue;
            }
            for edge in graph.callees(node) {
                if graph.node(edge.to).is_leaf() || edge.certainty == Certainty::Guess {
                    continue;
                }
                parents
                    .entry(edge.to)
                    .or_default()
                    .push((node, edge.call_site.1));
                if seen.insert(edge.to) {
                    queue.push_back((edge.to, depth + 1));
                }
            }
        }
        Self {
            graph,
            by_path,
            classes,
            read,
            starts,
            parents,
            texts: RefCell::default(),
        }
    }

    /// Egy biztos adatbázis-írás (a célpont minden biztos helye) gazdája.
    pub(super) fn subject(&self, holder: NodeId, entry: &Entry) -> Subject {
        let verb = entry
            .label
            .rsplit(['→', ':'])
            .next()
            .unwrap_or(&entry.label)
            .trim();
        let more = entry.more.iter().filter(|p| !p.guess).map(|p| p.site.1);
        std::iter::once(entry.site.1)
            .chain(more)
            .map(|line| self.at_site(holder, verb, line))
            .max()
            .unwrap_or(Subject::Unknown)
    }

    fn at_site(&self, holder: NodeId, verb: &str, line: u32) -> Subject {
        let Some((file, _, _)) = self.method(holder) else {
            return Subject::Other;
        };
        let def = self.graph.node(holder);
        // `Order::create([..])`: új, nem a felhasználón át létrejövő rekord
        let fixed = file.calls.iter().find(|c| {
            c.line == line
                && c.kind == "static_call"
                && c.container.as_deref() == def.container.as_deref()
                && last_name(&c.target) == verb
        });
        if let Some(call) = fixed {
            // a szűkített gráfban csak az első argumentum marad meg: a többi a forrásutasításban
            let owned = call.args.iter().flatten().any(|a| SELF_ID.is_match(a))
                || self
                    .statements(holder)
                    .iter()
                    .any(|(from, to, text)| *from <= line && line <= *to && SELF_ID.is_match(text));
            return if owned {
                Subject::Unknown
            } else {
                Subject::Other
            };
        }
        let statements = self.statements(holder);
        if statements.is_empty() {
            return Subject::Other;
        }
        let creates = verb.to_ascii_lowercase().contains("create");
        let mut found: Option<Subject> = None;
        for (from, to, text) in &statements {
            if line < *from || *to < line {
                continue;
            }
            for receiver in receivers(text, verb) {
                let mut subject = self.expr(holder, receiver, 0);
                // `..->create(['user_id' => $user->id])`: lehet, hogy a sajátja
                if subject == Subject::Other && creates && SELF_ID.is_match(text) {
                    subject = Subject::Unknown;
                }
                found = found.max(Some(subject));
            }
        }
        found.unwrap_or(Subject::Unknown)
    }

    /// Egy fogadó- / argumentum-kifejezés gazdája a `node` metódusban.
    fn expr(&self, node: NodeId, text: &str, depth: usize) -> Subject {
        if depth > MAX_HOPS {
            return Subject::Unknown;
        }
        let text = text.trim().trim_start_matches('&');
        if let Some(auth) = AUTH.find(text) {
            return scoped(&split_chain(&text[auth.end()..]));
        }
        if text.starts_with("new ") || text.starts_with("(new ") {
            return Subject::Other;
        }
        let parts = split_chain(text);
        let Some((&root, rest)) = parts.split_first() else {
            return Subject::Unknown;
        };
        // `$repo->getAllForUser($user)`, `Model::query()->whereBelongsTo($user)`: a felhasználóra szűkített eredmény
        if parts.iter().any(|part| self.takes_user(node, part, depth)) {
            return Subject::Own;
        }
        if root.contains("::") {
            return Subject::Other;
        }
        let Some(var) = root.strip_prefix('$').filter(|v| is_word(v)) else {
            return Subject::Unknown;
        };
        if var == "this" {
            return match rest.split_first() {
                None => self.receiver(node, depth),
                Some((&prop, after)) if self.current_property(node, prop) => scoped(after),
                Some(_) => Subject::Unknown,
            };
        }
        if let Some((first, after)) = rest.split_first()
            && first.starts_with("user(")
            && (var == "request" || self.param_type(node, var).ends_with("Request"))
        {
            return scoped(after);
        }
        match self.variable(node, var, depth) {
            Subject::Own => scoped(rest),
            // `$repo->find($id)` eredménye nem maga a `$repo`: a „más példány” csak relációkon át öröklődik
            Subject::Other if own_through(rest) != Subject::Own || self.is_helper(node, var) => {
                Subject::Unknown
            }
            other => other,
        }
    }

    /// Lekérő hívás-e a lánc-tag, amelyik a bejelentkezett felhasználót (vagy az azonosítóját) kapja.
    fn takes_user(&self, node: NodeId, part: &str, depth: usize) -> bool {
        let Some((head, _)) = part.split_once('(') else {
            return false;
        };
        let name = head.rsplit("::").next().unwrap_or(head);
        if !is_word(name)
            || !RETRIEVES.is_match(name)
            || ["Not", "except", "Except", "without", "Without", "Exclud"]
                .iter()
                .any(|mark| name.contains(mark))
        {
            return false;
        }
        call_arguments(part, name).iter().any(|args| {
            // `where('id', '!=', $user->id)`: az operátoros alak kizárhat is
            if name.to_ascii_lowercase().starts_with("where") && args.len() > 2 {
                return false;
            }
            args.iter().any(|arg| {
                let value = named(arg).map_or(arg.as_str(), |(_, value)| value);
                SELF_ID.find(value).is_some_and(|m| m.start() == 0)
                    || (value.starts_with(['$', 'a', 'A', 'r'])
                        && self.expr(node, value, depth + 1) == Subject::Own)
            })
        })
    }

    /// Egy vizsgálat (`abort_unless`, `abort_if`, `throw_unless`, `throw_if`, `Assert::..`), amelynek a feltételében
    /// a bejelentkezett felhasználó és egy rekord is szerepel: tulajdonos-ellenőrzés. `Some(true)`: feltétel nélkül áll.
    pub(super) fn guard(&self, node: NodeId) -> Option<bool> {
        let (file, _, _) = self.method(node)?;
        let def = self.graph.node(node);
        let mut found: Option<bool> = None;
        let mut statements: Option<Vec<Statement>> = None;
        for call in &file.calls {
            let name = last_name(&call.target);
            let assert = call.kind == "static_call"
                && call
                    .target
                    .rsplit_once("::")
                    .is_some_and(|(class, _)| short(class) == "Assert");
            let helper = call.kind == "func_call"
                && matches!(
                    name,
                    "abort_unless" | "abort_if" | "throw_unless" | "throw_if"
                );
            if !(assert || helper)
                || call.container.as_deref() != def.container.as_deref()
                || !(call.caller.as_deref() == Some(&*def.name)
                    || within_caller(call.caller.as_deref(), Some(&*def.name)))
            {
                continue;
            }
            let involved = statements
                .get_or_insert_with(|| self.statements(node))
                .iter()
                .filter(|(from, to, _)| *from <= call.line && call.line <= *to)
                .flat_map(|(_, _, text)| call_arguments(text, name))
                .any(|args| {
                    let condition = if assert {
                        args.join(", ")
                    } else {
                        args.first().cloned().unwrap_or_default()
                    };
                    self.involves(node, &condition)
                });
            if !involved {
                continue;
            }
            let conditional = file.control_flow.iter().any(|flow| {
                flow.container == call.container
                    && flow.caller == call.caller
                    && flow
                        .branches
                        .iter()
                        .any(|b| b.start_line <= call.line && call.line <= b.end_line)
            });
            found = Some(found.unwrap_or(false) || !conditional);
        }
        found
    }

    /// Szerepel-e a feltételben a bejelentkezett felhasználó is és egy másik rekord (vagy kulcs) is.
    fn involves(&self, node: NodeId, condition: &str) -> bool {
        let auth = USER_EXPR.is_match(condition);
        let rest = USER_EXPR.replace_all(condition, " ");
        let mut record = rest.contains("$request->route(");
        // a saját hatókörű változók: a felhasználó maga, és az ő hatókörében lekért rekord is ilyen
        let mut own: HashSet<&str> = HashSet::new();
        let mut property = false;
        for found in VARIABLE.captures_iter(&rest) {
            let Some(var) = found.get(1).map(|m| m.as_str()) else {
                continue;
            };
            if var == "request" {
                continue;
            }
            if var == "this" {
                let Some(prop) = found.get(2) else { continue };
                if self.current_property(node, prop.as_str()) {
                    property = true;
                } else {
                    // `$this->service->..` / `$this->m()` nem rekord
                    let after = &rest[prop.end()..];
                    record |= !after.starts_with("->") && !after.starts_with('(');
                }
                continue;
            }
            if self.expr(node, &format!("${var}"), 0) == Subject::Own {
                own.insert(var);
            } else {
                record = true;
            }
        }
        let user = auth || property || !own.is_empty();
        // két saját változó (felhasználó + a hatókörében lekért rekord) is pár
        let pair = own.len() + usize::from(auth) + usize::from(property) >= 2;
        user && (record || pair)
    }

    /// Injektált segédosztály (repository / service), nem adat-példány.
    fn is_helper(&self, node: NodeId, var: &str) -> bool {
        let ty = self.param_type(self.enclosing(node), var);
        ty.ends_with("Repository") || ty.ends_with("Service")
    }

    /// Egy helyi változó / paraméter gazdája.
    fn variable(&self, node: NodeId, var: &str, depth: usize) -> Subject {
        let home = self.enclosing(node);
        // a closure saját paramétere egy gyűjtemény eleme: a saját gyűjteményé a felhasználóé
        if home != node && self.param_index(node, var).is_some() {
            return self.element(node, home, depth);
        }
        let statements = self.statements(home);
        let name = regex::escape(var);
        let (Ok(each), Ok(assign)) = (
            Regex::new(&format!(
                r"(?:foreach ?\( ?(.+?) )?\bas (?:\$\w+ ?=> ?)?&?\${name}\b"
            )),
            Regex::new(&format!(r"(?:^|[\s(])\${name} ?= ?([^=>\s].*)$")),
        ) else {
            return Subject::Unknown;
        };
        // `foreach ($sajatak as $x)`: a saját gyűjtemény eleme
        if let Some(found) = statements.iter().find_map(|(_, _, t)| each.captures(t)) {
            let own = found
                .get(1)
                .is_some_and(|m| self.expr(home, m.as_str(), depth + 1) == Subject::Own);
            return if own { Subject::Own } else { Subject::Unknown };
        }
        let values: Vec<(&str, &str)> = statements
            .iter()
            .filter_map(|(_, _, t)| Some((t.as_str(), assign.captures(t)?.get(1)?.as_str())))
            .filter(|(_, rhs)| !rhs.starts_with("null"))
            .collect();
        let assigned = values
            .iter()
            .map(|(_, rhs)| self.expr(home, rhs, depth + 1))
            .max();
        if let Some(subject) = assigned {
            return if subject != Subject::Own && self.fresh_owned(home, var, &values, depth) {
                Subject::Own
            } else {
                subject
            };
        }
        let Some(index) = self.param_index(home, var) else {
            return Subject::Unknown;
        };
        if self.current_param(home, var) {
            return Subject::Own;
        }
        if self.starts.contains(&home) {
            // az akció osztály-típusú paramétere route-kötött modell (vagy injektált), nem a felhasználó
            return if self.param_type(home, var).starts_with(char::is_uppercase) {
                Subject::Other
            } else {
                Subject::Unknown
            };
        }
        let callee = &*self.graph.node(home).name;
        self.calls_into(home)
            .map(|(caller, at, call)| {
                let mut sites: Vec<Vec<String>> = self
                    .statements(caller)
                    .iter()
                    .filter(|(from, to, _)| *from <= at && at <= *to)
                    .flat_map(|(_, _, text)| call_arguments(text, callee))
                    .collect();
                // forrás nélkül (vagy más alakú hívásnál, pl. `new X(..)`) a gráf argumentumai
                if sites.is_empty() {
                    sites.extend(call.and_then(|c| c.args.clone()));
                }
                sites
                    .iter()
                    .map(|args| {
                        argument(args, index, var)
                            .map_or(Subject::Unknown, |arg| self.expr(caller, arg, depth + 1))
                    })
                    .max()
                    .unwrap_or(Subject::Unknown)
            })
            .max()
            .unwrap_or(Subject::Unknown)
    }

    /// `$sajatak->each(fn ($x) => ..)`: a closure paramétere a bejárt gyűjtemény gazdájáé (ha az a felhasználóé).
    fn element(&self, closure: NodeId, home: NodeId, depth: usize) -> Subject {
        let Some((_, _, method)) = self.method(closure) else {
            return Subject::Unknown;
        };
        let line = method.line;
        let own = self
            .statements(home)
            .iter()
            .filter(|(from, to, _)| *from <= line && line <= *to)
            .any(|(_, _, text)| {
                ["each", "map", "transform", "filter"].iter().any(|verb| {
                    receivers(text, verb)
                        .iter()
                        .any(|r| self.expr(home, r, depth + 1) == Subject::Own)
                })
            });
        if own { Subject::Own } else { Subject::Unknown }
    }

    /// Itt létrehozott, a felhasználóhoz kötött rekord (`$p = X::create(..); $user->x()->attach($p)`).
    fn fresh_owned(&self, node: NodeId, var: &str, values: &[(&str, &str)], depth: usize) -> bool {
        if !values.iter().all(|(_, rhs)| CREATES.is_match(rhs)) {
            return false;
        }
        if values.iter().any(|(text, _)| SELF_ID.is_match(text)) {
            return true;
        }
        let wanted = format!("${var}");
        self.statements(node).iter().any(|(_, _, text)| {
            ["attach", "save", "associate"].iter().any(|verb| {
                call_arguments(text, verb)
                    .iter()
                    .any(|args| args.first().is_some_and(|a| *a == wanted))
                    && receivers(text, verb)
                        .iter()
                        .any(|r| self.expr(node, r, depth + 1) == Subject::Own)
            })
        })
    }

    /// `$this->save()` egy modell-metódusban: a hívó fogadója.
    fn receiver(&self, node: NodeId, depth: usize) -> Subject {
        let home = self.enclosing(node);
        self.calls_into(home)
            .map(
                |(caller, _, call)| match call.and_then(|c| c.on.as_deref()) {
                    Some(on) if !on.starts_with('<') => {
                        let on = if on.starts_with('$') {
                            on.to_owned()
                        } else {
                            format!("${on}")
                        };
                        self.expr(caller, &on, depth + 1)
                    }
                    _ => Subject::Unknown,
                },
            )
            .max()
            .unwrap_or(Subject::Unknown)
    }

    /// A metódus hívói a részgráfban: (hívó, hívási sor, a hívás adatai).
    fn calls_into(
        &self,
        node: NodeId,
    ) -> impl Iterator<Item = (NodeId, u32, Option<&'a Call>)> + '_ {
        let name = &*self.graph.node(node).name;
        self.parents
            .get(&node)
            .into_iter()
            .flatten()
            .map(move |&(caller, line)| {
                let def = self.graph.node(caller);
                let call = self.method(caller).and_then(|(file, _, _)| {
                    file.calls.iter().find(|c| {
                        c.line == line
                            && c.caller.as_deref() == Some(&*def.name)
                            && c.container.as_deref() == def.container.as_deref()
                            && last_name(&c.target) == name
                    })
                });
                (caller, line, call)
            })
    }

    /// A closure-t befoglaló metódus (más metódusnál önmaga).
    fn enclosing(&self, node: NodeId) -> NodeId {
        let Some((owner, _)) = self.graph.node(node).name.split_once(".{closure@") else {
            return node;
        };
        let mut at = node;
        for _ in 0..4 {
            let Some(&(parent, _)) = self.parents.get(&at).and_then(|p| p.first()) else {
                break;
            };
            at = parent;
            if &*self.graph.node(at).name == owner {
                return at;
            }
        }
        node
    }

    fn method(&self, node: NodeId) -> Option<(&'a FileGraph, &'g str, &'a Method)> {
        let path = self.graph.node_file(node);
        let file: &'a FileGraph = self.by_path.get(path)?;
        let def = self.graph.node(node);
        let method = file
            .methods
            .iter()
            .find(|m| m.container.as_deref() == def.container.as_deref() && m.name == *def.name)?;
        Some((file, path, method))
    }

    fn param_index(&self, node: NodeId, var: &str) -> Option<usize> {
        let (_, _, method) = self.method(node)?;
        method.params.iter().position(|p| param_name(p) == var)
    }

    /// A paraméter rövid típusneve (üres, ha nincs).
    fn param_type(&self, node: NodeId, var: &str) -> &'a str {
        self.method(node)
            .and_then(|(_, _, m)| m.params.iter().find(|p| param_name(p) == var))
            .map_or("", |p| type_of(p))
    }

    /// `Authenticatable $user` vagy `#[CurrentUser]`: a bejelentkezett felhasználó.
    fn current_param(&self, node: NodeId, var: &str) -> bool {
        self.method(node)
            .is_some_and(|(file, _, method)| current(file, method, var, self.param_type(node, var)))
    }

    /// `$this->user`: a bejelentkezett felhasználót hordozó property (az ősökben is).
    fn current_property(&self, node: NodeId, prop: &str) -> bool {
        if !is_word(prop) {
            return false;
        }
        let Some((file, _, _)) = self.method(node) else {
            return false;
        };
        let Some(container) = self.graph.node(node).container.as_deref() else {
            return false;
        };
        let namespace = file.namespace.as_deref().unwrap_or("").trim_matches('\\');
        let mut key = format!("{namespace}\\{container}")
            .trim_start_matches('\\')
            .to_ascii_lowercase();
        let assign = format!("$this->{prop} = ");
        for _ in 0..4 {
            let Some(class) = self.classes.get(&key) else {
                break;
            };
            let typed = class.graph.properties.iter().any(|p| {
                p.container.as_deref() == Some(class.name)
                    && p.name.trim_start_matches('$') == prop
                    && p.type_hint
                        .as_deref()
                        .is_some_and(|t| short(t) == "Authenticatable")
            });
            if typed {
                return true;
            }
            let ctor =
                class.graph.methods.iter().find(|m| {
                    m.container.as_deref() == Some(class.name) && m.name == "__construct"
                });
            if let Some(ctor) = ctor {
                let param = ctor.params.iter().find(|p| param_name(p) == prop);
                if param.is_some_and(|p| current(class.graph, ctor, prop, type_of(p))) {
                    return true;
                }
                let assigned = self.lines_of(class.path, ctor).iter().any(|(_, _, t)| {
                    t.split_once(&assign).is_some_and(|(_, rhs)| {
                        AUTH.is_match(rhs)
                            || rhs.strip_prefix('$').is_some_and(|v| {
                                ctor.params.iter().any(|p| {
                                    param_name(p) == v && current(class.graph, ctor, v, type_of(p))
                                })
                            })
                    })
                });
                if assigned {
                    return true;
                }
            }
            match &class.parent {
                Some(parent) => key.clone_from(parent),
                None => break,
            }
        }
        false
    }

    fn statements(&self, node: NodeId) -> Vec<Statement> {
        self.method(node)
            .map_or_else(Vec::new, |(_, path, method)| self.lines_of(path, method))
    }

    fn lines_of(&self, path: &str, method: &Method) -> Vec<Statement> {
        let text = self
            .texts
            .borrow_mut()
            .entry(path.to_owned())
            .or_insert_with(|| (self.read)(path).map(Rc::from))
            .clone();
        text.map_or_else(Vec::new, |text| {
            statements(&text, method.line, method.end_line.unwrap_or(method.line))
        })
    }
}

/// A felhasználón át csak relációk (`->account->contacts()`, `->fill(..)`)? Más hívás (`->find($id)`) bizonytalan.
fn own_through(segments: &[&str]) -> Subject {
    let plain = segments.iter().all(|s| {
        is_word(s.strip_suffix("()").unwrap_or(s))
            || s.starts_with("fill(")
            || s.starts_with("forceFill(")
    });
    if plain {
        Subject::Own
    } else {
        Subject::Unknown
    }
}

/// A felhasználótól induló lánc: relációk, vagy egy reláció (`themes()`) utáni bármilyen szűkítés (`->findOrFail($id)`).
fn scoped(segments: &[&str]) -> Subject {
    let relation = segments.iter().position(|s| {
        s.strip_suffix("()").is_some_and(|name| {
            is_word(name)
                && !matches!(
                    name,
                    "query" | "newQuery" | "newModelQuery" | "newInstance" | "getConnection"
                )
        })
    });
    match relation {
        Some(at) if at + 1 < segments.len() => Subject::Own,
        _ => own_through(segments),
    }
}

fn is_word(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn short(ty: &str) -> &str {
    ty.trim_start_matches('?').rsplit('\\').next().unwrap_or(ty)
}

fn last_name(target: &str) -> &str {
    target.rsplit("::").next().unwrap_or(target)
}

/// A `name(..)` hívások argumentumai az utasításban (felső szintű vesszők mentén; a `function name(` nem hívás).
fn call_arguments(text: &str, name: &str) -> Vec<Vec<String>> {
    let mark = format!("{name}(");
    text.match_indices(&mark)
        .filter(|&(at, _)| {
            let head = &text[..at];
            !head.ends_with("function ")
                && !head
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
        })
        .map(|(at, _)| {
            let rest = &text[at + mark.len()..];
            let (mut args, mut depth, mut from, mut end) = (Vec::new(), 0i32, 0, rest.len());
            for (i, byte) in rest.bytes().enumerate() {
                match byte {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' if depth == 0 => {
                        end = i;
                        break;
                    }
                    b')' | b']' => depth -= 1,
                    b',' if depth == 0 => {
                        args.push(rest[from..i].trim().to_owned());
                        from = i + 1;
                    }
                    _ => {}
                }
            }
            let last = rest[from..end].trim();
            if !last.is_empty() {
                args.push(last.to_owned());
            }
            args
        })
        .collect()
}

/// Nevesített argumentum (`param: x`) neve és értéke; `self::X` nem az.
fn named(arg: &str) -> Option<(&str, &str)> {
    let (name, value) = arg.split_once(':')?;
    let name = name.trim_end();
    (is_word(name) && !value.starts_with(':')).then(|| (name, value.trim_start()))
}

/// A `param` nevű (`index`. helyű) paraméternek átadott argumentum: nevesített vagy pozíció szerinti.
fn argument<'t>(args: &'t [String], index: usize, param: &str) -> Option<&'t str> {
    args.iter()
        .filter_map(|a| named(a))
        .find_map(|(name, value)| (name == param).then_some(value))
        .or_else(|| {
            args.get(index)
                .map(String::as_str)
                .filter(|a| named(a).is_none())
        })
}

/// `"Authenticatable readonly $user"` → `user`.
fn param_name(param: &str) -> &str {
    param
        .split_whitespace()
        .find_map(|token| token.trim_start_matches(['&', '.']).strip_prefix('$'))
        .unwrap_or("")
}

fn type_of(param: &str) -> &str {
    param
        .split_whitespace()
        .next()
        .filter(|t| !t.trim_start_matches(['&', '.']).starts_with('$'))
        .map_or("", short)
}

fn current(file: &FileGraph, method: &Method, var: &str, ty: &str) -> bool {
    ty == "Authenticatable"
        || file
            .param_attributes_of(method.container.as_deref(), &method.name, method.line)
            .iter()
            .any(|p| {
                p.param.trim_start_matches('$') == var
                    && p.attributes.iter().any(|a| short(&a.name) == "CurrentUser")
            })
}

/// A lánc felső szintű `->` mentén vágva (a zárójelen belüli nem vág), üres elemek nélkül.
fn split_chain(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut parts, mut depth, mut from, mut at) = (Vec::new(), 0i32, 0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'-' | b'?' if depth == 0 => {
                let arrow = if bytes[at..].starts_with(b"->") {
                    2
                } else if bytes[at..].starts_with(b"?->") {
                    3
                } else {
                    0
                };
                if arrow > 0 {
                    parts.push(&text[from..at]);
                    at += arrow;
                    from = at;
                    continue;
                }
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&text[from..]);
    parts.retain(|p| !p.is_empty());
    parts
}

/// A `->verb(` hívások fogadói az utasításban.
fn receivers<'t>(text: &'t str, verb: &str) -> Vec<&'t str> {
    let mark = format!("->{verb}(");
    text.match_indices(&mark)
        .map(|(at, _)| {
            let head = &text[..at];
            let bytes = head.as_bytes();
            let mut from = bytes.len();
            while from > 0 {
                let last = bytes[from - 1];
                if last == b')' || last == b']' {
                    let mut depth = 0i32;
                    let mut open = from;
                    while open > 0 {
                        open -= 1;
                        match bytes[open] {
                            b')' | b']' => depth += 1,
                            b'(' | b'[' => depth -= 1,
                            _ => {}
                        }
                        if depth == 0 {
                            break;
                        }
                    }
                    if depth != 0 {
                        break;
                    }
                    from = open;
                } else if last.is_ascii_alphanumeric()
                    || matches!(last, b'_' | b'$' | b'\\')
                    || !last.is_ascii()
                {
                    from -= 1;
                } else if head[..from].ends_with("->") || head[..from].ends_with("::") {
                    from -= 2;
                } else {
                    break;
                }
            }
            &head[from..]
        })
        .collect()
}

/// A `first..=last` sorok utasításai (`;` `{` `}` mentén), kommentek és sztring-tartalmak nélkül, a `->` / `::`
/// körüli szóközök nélkül.
fn statements(source: &str, first: u32, last: u32) -> Vec<Statement> {
    static SPACES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*(\?->|->|::)\s*").expect("valid regex"));
    let mut out = Vec::new();
    let mut text = String::new();
    let (mut from, mut line) = (first.max(1), first.max(1));
    let mut chars = source
        .split_inclusive('\n')
        .skip(from as usize - 1)
        .take((last.max(from) - from + 1) as usize)
        .flat_map(str::chars)
        .peekable();
    let mut flush = |text: &mut String, from: u32, to: u32| {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !flat.is_empty() {
            let flat = SPACES.replace_all(&flat, "$1").replace("?->", "->");
            out.push((from, to, flat));
        }
        text.clear();
    };
    while let Some(ch) = chars.next() {
        match ch {
            '\'' | '"' => {
                while let Some(inner) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == ch {
                        break;
                    } else if inner == '\n' {
                        line += 1;
                    }
                }
                text.push_str("''");
                continue;
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for inner in chars.by_ref() {
                    if star && inner == '/' {
                        break;
                    }
                    star = inner == '*';
                    if inner == '\n' {
                        line += 1;
                    }
                }
                continue;
            }
            '/' | '#' if ch == '#' && chars.peek() != Some(&'[') || chars.peek() == Some(&'/') => {
                for inner in chars.by_ref() {
                    if inner == '\n' {
                        line += 1;
                        break;
                    }
                }
                text.push(' ');
                continue;
            }
            ';' | '{' | '}' => {
                flush(&mut text, from, line);
                continue;
            }
            _ => {}
        }
        if text.trim().is_empty() {
            from = line;
        }
        text.push(ch);
        if ch == '\n' {
            line += 1;
        }
    }
    flush(&mut text, from, line);
    out
}
