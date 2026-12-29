//! A helyi változók típusa és késleltetett lánca: értékadás, elágazás / ciklus utáni egyeztetés, closure-hatókör.

use super::{elements::Elem, helpers::Collector, narrow::NarrowFrame, state::State};
use crate::lang::php::analysis::type_tracker::{TypeMap, TypeTracker};
use crate::lang::php::printer::{lossy, strip_expr as strip};
use mago_span::HasSpan;
use mago_syntax::cst::*;
use std::collections::{HashMap, HashSet};

/// Egy változó ismert állapota: (osztály, késleltetett visszatérési lánc, reláció-property lánc, kollekció-elem).
pub(super) type VarState = (Option<String>, Option<String>, Option<String>, Option<Elem>);

/// Egy változó egy elágazáson / cikluson belül.
pub(super) struct Branch {
    /// Az állapot a blokk előtt.
    before: VarState,
    /// A blokk előtt nem volt értéke (se paraméter, se értékadás).
    fresh: bool,
    /// A blokkban kapott értékek.
    values: Vec<VarState>,
}

pub(super) type BranchFrame = HashMap<String, Branch>;

/// A closure belépése előtti változó-állapot.
pub(super) struct ScopeSave {
    tracker: TypeMap,
    return_vars: HashMap<String, String>,
    relation_vars: HashMap<String, String>,
    assigned: HashSet<String>,
    elem_vars: HashMap<String, Elem>,
    scalars: HashSet<String>,
    branches: Vec<BranchFrame>,
    narrows: Vec<NarrowFrame>,
}

impl State {
    pub(super) fn var_state(&self, name: &str) -> VarState {
        (
            self.tracker.type_of(name),
            self.return_vars.get(name).cloned(),
            self.relation_vars.get(name).cloned(),
            self.elem_vars.get(name).cloned(),
        )
    }

    pub(super) fn set_var(&mut self, name: &str, (ty, returned, related, element): VarState) {
        match element {
            Some(element) => self.elem_vars.insert(name.to_owned(), element),
            None => self.elem_vars.remove(name),
        };
        match ty {
            Some(ty) => self.tracker.set(name, ty),
            None => self.tracker.remove(name),
        }
        match returned {
            Some(chain) => self.return_vars.insert(name.to_owned(), chain),
            None => self.return_vars.remove(name),
        };
        match related {
            Some(chain) => self.relation_vars.insert(name.to_owned(), chain),
            None => self.relation_vars.remove(name),
        };
    }
}

impl Collector<'_, '_> {
    /// `$x = <érték>`: a változó új állapota (a jobb oldal hívásai még a régit látják).
    pub(super) fn assign_var(&self, s: &mut State, n: &Assignment<'_>) {
        if !n.operator.is_assign() {
            return;
        }
        let name = match strip(n.lhs) {
            Expression::Variable(Variable::Direct(v)) => lossy(v.name),
            // `$this->prop = …`: a property szűkítése itt véget ér
            Expression::Access(Access::Property(_)) => {
                if let Some(key) = self.subject(n.lhs)
                    && let Some(original) = s.unnarrow(&key)
                {
                    s.set_var(&key, original);
                }
                return;
            }
            Expression::Array(_) | Expression::LegacyArray(_) | Expression::List(_) => {
                s.restore_narrows();
                return;
            }
            _ => return,
        };
        // a `null` nem új típus (`$u = null; if (..) { $u = new User; }`)
        if matches!(strip(n.rhs), Expression::Literal(Literal::Null(_))) {
            s.assigned.remove(&name);
            return;
        }
        let current = s.var_state(&name);
        // a szűkítést az értékadás lezárja; az elágazás a szűkítés előtti állapothoz hasonlít
        let before = s.unnarrow(&name).unwrap_or_else(|| current.clone());
        let fresh = !s.assigned.contains(&name);
        let mut next = if self.self_chain_keeps(n.rhs, &name) {
            current
        } else {
            self.value_state(s, n, &name)
        };
        next.3 = self.assigned_element(s, n, &name);
        for frame in &mut s.branches {
            frame
                .entry(name.clone())
                .or_insert_with(|| Branch {
                    before: before.clone(),
                    fresh,
                    values: Vec::new(),
                })
                .values
                .push(next.clone());
        }
        s.set_var(&name, next);
        s.scalars.remove(&name);
        s.assigned.insert(name);
    }

    fn value_state(&self, s: &State, n: &Assignment<'_>, name: &str) -> VarState {
        // az értékből kikövetkeztetett típus erősebb a `@var`-nál
        let ty = self
            .typed_expr(s, n.rhs)
            .or_else(|| self.arms_type(s, n.rhs))
            .or_else(|| self.var_doc_type(s, n.span().start.offset, name));
        if ty.is_some() {
            return (ty, None, None, None);
        }
        // `$s = Factory::make()`: a projekt deklarált visszatérése erősebb a `make` / `create` táblánál
        if let Some(chain) = self.declarable_chain(s, n.rhs) {
            return (None, Some(chain), None, None);
        }
        // `$m = $this->effects->mailer`: a property (reláció vagy deklarált típusú) késleltetett lánc-típusa
        if let Some(chain) = self.relation_chain(s, n.rhs, '.') {
            return if self.new_source(s, n.rhs) {
                (None, Some(chain), None, None)
            } else {
                (None, None, Some(chain), None)
            };
        }
        // `$x = $svc->make()`, `$x = helper()`: a visszatérési típust az index oldja fel
        let returned = matches!(strip(n.rhs), Expression::Call(_))
            .then(|| self.chain_ref(s, n.rhs))
            .flatten();
        (None, returned, None, None)
    }

    /// A lánc függvényhívásból vagy visszatérési láncot hordozó változóból indul-e: az ilyen lánc a `Call::from`-ba
    /// kerül (csak a visszatérési típusok feloldója olvassa), a fogadó (`on`) alakja nem változik.
    pub(super) fn new_source(&self, s: &State, e: &Expression<'_>) -> bool {
        if self.is_auth_user(s, e) {
            return false;
        }
        match strip(e) {
            Expression::Variable(Variable::Direct(v)) => s.return_vars.contains_key(&lossy(v.name)),
            Expression::Call(Call::Function(_)) => true,
            Expression::Call(Call::Method(c)) => {
                self.set_receiver_type(s, c.object).is_none() && self.new_source(s, c.object)
            }
            Expression::Access(Access::Property(p)) => self.new_source(s, p.object),
            _ => false,
        }
    }

    pub(super) fn enter_branch(&self, s: &mut State) {
        s.branches.push(HashMap::new());
    }

    /// Elágazás / ciklus után a változó csak akkor marad típusos, ha minden benne kapott érték egyezik, és egyezik a
    /// blokk előttivel is (vagy előtte nem volt értéke).
    pub(super) fn leave_branch(&self, s: &mut State) {
        for (name, branch) in s.branches.pop().unwrap_or_default() {
            let Some(first) = branch.values.first() else {
                continue;
            };
            // a típus és a láncok egyeztetése; az elem külön, hogy egy eltérő elem ne törölje az egyező típust
            let known = |value: &VarState| (value.0.clone(), value.1.clone(), value.2.clone());
            let agree = branch
                .values
                .iter()
                .all(|value| known(value) == known(first))
                && (branch.fresh || known(&branch.before) == known(first));
            let mut next = if agree {
                first.clone()
            } else {
                VarState::default()
            };
            let same_element = branch.values.iter().all(|value| value.3 == first.3)
                && (branch.fresh || branch.before.3 == first.3);
            next.3 = first.3.clone().filter(|_| same_element);
            s.set_var(&name, next);
        }
    }

    /// Closure / nyíl-függvény belépése: `keep` = a `use (..)` változói (a closure mást nem lát); nyíl-függvénynél
    /// `None` (mindent lát). A kilépés a külső állapotot adja vissza.
    pub(super) fn enter_scope(&self, s: &mut State, keep: Option<&[String]>) {
        s.scopes.push(ScopeSave {
            tracker: s.tracker.clone(),
            return_vars: s.return_vars.clone(),
            relation_vars: s.relation_vars.clone(),
            assigned: s.assigned.clone(),
            elem_vars: s.elem_vars.clone(),
            scalars: s.scalars.clone(),
            branches: std::mem::take(&mut s.branches),
            narrows: std::mem::take(&mut s.narrows),
        });
        let Some(keep) = keep else {
            return;
        };
        let used = |name: &str| keep.iter().any(|k| k.trim_start_matches('&') == name);
        s.tracker.retain_locals(used);
        s.return_vars.retain(|name, _| used(name));
        s.relation_vars.retain(|name, _| used(name));
        s.elem_vars.retain(|name, _| used(name));
        s.assigned.retain(|name| used(name));
    }

    pub(super) fn leave_scope(&self, s: &mut State) {
        if let Some(save) = s.scopes.pop() {
            s.tracker = save.tracker;
            s.return_vars = save.return_vars;
            s.relation_vars = save.relation_vars;
            s.assigned = save.assigned;
            s.elem_vars = save.elem_vars;
            s.scalars = save.scalars;
            s.branches = save.branches;
            s.narrows = save.narrows;
        }
    }

    /// Metódus / függvény belépése: üres változó-állapot, a paramétereknek van értékük.
    pub(super) fn reset_vars(&self, s: &mut State, params: &FunctionLikeParameterList<'_>) {
        s.return_vars.clear();
        s.scalars.clear();
        s.elem_vars.clear();
        s.branches.clear();
        s.assigned.clear();
        s.assigned
            .extend(params.parameters.iter().map(|p| lossy(p.variable.name)));
    }
}
