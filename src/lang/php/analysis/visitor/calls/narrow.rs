//! Típusszűkítés: `instanceof` / `assert` ágban, a korai kilépés utáni blokk-részben és az inline `@var` alatt a
//! változó típusa a szűkített osztály; a régi állapot a blokk (ág) végén visszaáll, az értékadás a szűkítést lezárja.
//! Itt van a `?:` / `??` / `match` egyező ágú típusa is. Nem egyértelmű feltételnél (`||`, `!`) nincs szűkítés.

use super::{helpers::Collector, state::State, vars::VarState};
use crate::lang::php::analysis::docblock::{class_type, doc_comment_before, var_tags};
use crate::lang::php::printer::{lossy, strip_expr as strip};
use mago_span::HasSpan;
use mago_syntax::cst::*;

/// Egy szűkítési keret: egy blokk, vagy egy `instanceof`-os ág.
#[derive(Clone)]
pub(super) struct NarrowFrame {
    /// A blokk / ág kezdő offsete.
    start: u32,
    /// Kifejezés-keretnél (`match (true)` kar) a kifejezés vég-offsete; blokknál / ág-utasításnál 0.
    end: u32,
    /// Blokk (`{ … }`); `false`: a feltétel ága.
    block: bool,
    /// Blokknál a közvetlen utasításainak kezdő offsetei.
    statements: Vec<u32>,
    /// A szűkítés előtti állapotok.
    saved: Vec<(String, VarState)>,
}

/// (változó kulcsa: `$x` vagy `this->prop`, a szűkített osztály)
pub(super) type Fact = (String, String);

impl State {
    /// A változó szűkítésének lezárása (értékadás): a szűkítés előtti (legkülső) állapot, ha volt szűkítés.
    pub(super) fn unnarrow(&mut self, name: &str) -> Option<VarState> {
        let mut original = None;
        for frame in &mut self.narrows {
            frame.saved.retain(|(saved, state)| {
                if saved != name {
                    return true;
                }
                if original.is_none() {
                    original = Some(state.clone());
                }
                false
            });
        }
        original
    }

    /// Minden szűkítés visszavonása (destrukturáló értékadás: nem tudni, melyik változó kap értéket).
    pub(super) fn restore_narrows(&mut self) {
        let mut names: Vec<String> = self
            .narrows
            .iter()
            .flat_map(|frame| frame.saved.iter().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        for name in names {
            if let Some(state) = self.unnarrow(&name) {
                self.set_var(&name, state);
            }
        }
    }

    fn narrow(&mut self, facts: &[Fact]) {
        for (name, class) in facts {
            let before = self.var_state(name);
            let element = before.3.clone();
            let Some(frame) = self.narrows.last_mut() else {
                return;
            };
            frame.saved.push((name.clone(), before));
            self.set_var(name, (Some(class.clone()), None, None, element));
        }
    }

    fn pop_narrows(&mut self) {
        if let Some(frame) = self.narrows.pop() {
            for (name, state) in frame.saved.into_iter().rev() {
                self.set_var(&name, state);
            }
        }
    }

    /// A legbelső keret olyan blokk-e, amelynek `start` közvetlen utasítása.
    fn in_block(&self, start: u32) -> bool {
        self.narrows
            .last()
            .is_some_and(|frame| frame.block && frame.statements.contains(&start))
    }
}

/// Két, ugyanarra a változóra eltérő tény kiüti egymást (egyik sem biztos).
fn consistent(facts: Vec<Fact>) -> Vec<Fact> {
    facts
        .iter()
        .filter(|(name, class)| facts.iter().all(|(n, c)| n != name || c == class))
        .cloned()
        .collect()
}

/// Feltétlen kilépés-e az utasítás (`return` / `throw` / `continue` / `break`, vagy erre végződő blokk).
fn exits(statement: &Statement<'_>) -> bool {
    match statement {
        Statement::Return(_) | Statement::Continue(_) | Statement::Break(_) => true,
        Statement::Expression(e) => matches!(strip(e.expression), Expression::Throw(_)),
        Statement::Block(b) => b.statements.iter().last().is_some_and(exits),
        _ => false,
    }
}

impl Collector<'_, '_> {
    /// `$x` / `$this->prop` kulcsa.
    pub(super) fn subject(&self, e: &Expression<'_>) -> Option<String> {
        match strip(e) {
            Expression::Variable(Variable::Direct(v)) if v.name != b"$this" => Some(lossy(v.name)),
            Expression::Access(Access::Property(p)) => {
                let Expression::Variable(Variable::Direct(v)) = strip(p.object) else {
                    return None;
                };
                let ClassLikeMemberSelector::Identifier(i) = &p.property else {
                    return None;
                };
                (v.name == b"$this").then(|| format!("this->{}", lossy(i.value)))
            }
            _ => None,
        }
    }

    /// Amit a feltétel igaz volta bizonyít: `$x instanceof Foo`, `&&`-kal összekapcsolva.
    fn facts(&self, s: &State, e: &Expression<'_>) -> Vec<Fact> {
        let Expression::Binary(b) = strip(e) else {
            return Vec::new();
        };
        match b.operator {
            BinaryOperator::And(_) | BinaryOperator::LowAnd(_) => {
                let mut found = self.facts(s, b.lhs);
                found.extend(self.facts(s, b.rhs));
                found
            }
            BinaryOperator::Instanceof(_) => {
                let class = match strip(b.rhs) {
                    Expression::Identifier(i) => Some(s.resolver.resolve_class(&lossy(i.value()))),
                    Expression::Self_(_) | Expression::Static(_) if s.container.is_some() => {
                        Some(s.resolver.resolve_class("self"))
                    }
                    _ => None,
                };
                self.subject(b.lhs).zip(class).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    /// Amit a feltétel hamis volta bizonyít: `!<tény>`, illetve ezek `||`-lánca.
    fn negated_facts(&self, s: &State, e: &Expression<'_>) -> Vec<Fact> {
        match strip(e) {
            Expression::UnaryPrefix(u) if u.operator.is_not() => self.facts(s, u.operand),
            Expression::Binary(b)
                if matches!(b.operator, BinaryOperator::Or(_) | BinaryOperator::LowOr(_)) =>
            {
                let mut found = self.negated_facts(s, b.lhs);
                found.extend(self.negated_facts(s, b.rhs));
                found
            }
            _ => Vec::new(),
        }
    }

    /// Az `if` / `elseif` ágainak tényei, az ág-utasítás belépéséig.
    pub(super) fn note_narrowing(&self, s: &mut State, n: &If<'_>) {
        let IfBody::Statement(body) = &n.body else {
            return;
        };
        let then = consistent(self.facts(s, n.condition));
        if !then.is_empty() {
            s.pending_narrows
                .insert(body.statement.span().start.offset, then);
        }
        for clause in body.else_if_clauses.iter() {
            let facts = consistent(self.facts(s, clause.condition));
            if !facts.is_empty() {
                s.pending_narrows
                    .insert(clause.statement.span().start.offset, facts);
            }
        }
    }

    /// `match (true)` karjainak tényei a kar eredmény-kifejezésének belépéséig; a `,`-vel felsorolt feltételek
    /// közül csak a mindegyikben egyező tény marad, a `default` nem szűkít.
    pub(super) fn note_match_narrowing(&self, s: &mut State, n: &Match<'_>) {
        if !matches!(strip(n.expression), Expression::Literal(Literal::True(_))) {
            return;
        }
        for arm in n.arms.iter() {
            let MatchArm::Expression(arm) = arm else {
                continue;
            };
            let mut conditions = arm
                .conditions
                .iter()
                .map(|condition| consistent(self.facts(s, condition)));
            let Some(first) = conditions.next() else {
                continue;
            };
            let common = conditions.fold(first, |mut kept, next| {
                kept.retain(|fact| next.contains(fact));
                kept
            });
            if !common.is_empty() {
                let span = arm.expression.span();
                s.pending_arm_narrows
                    .insert((span.start.offset, span.end.offset), common);
            }
        }
    }

    pub(super) fn enter_expression(&self, s: &mut State, n: &Expression<'_>) {
        if s.pending_arm_narrows.is_empty() {
            return;
        }
        let span = n.span();
        let key = (span.start.offset, span.end.offset);
        if let Some(facts) = s.pending_arm_narrows.remove(&key) {
            s.narrows.push(NarrowFrame {
                start: key.0,
                end: key.1,
                block: false,
                statements: Vec::new(),
                saved: Vec::new(),
            });
            s.narrow(&facts);
        }
    }

    pub(super) fn leave_expression(&self, s: &mut State, n: &Expression<'_>) {
        if s.narrows.last().is_none_or(|frame| frame.end == 0) {
            return;
        }
        let span = n.span();
        if s.narrows
            .last()
            .is_some_and(|frame| (frame.start, frame.end) == (span.start.offset, span.end.offset))
        {
            s.pop_narrows();
        }
    }
    pub(super) fn enter_block(&self, s: &mut State, n: &Block<'_>) {
        s.narrows.push(NarrowFrame {
            start: n.span().start.offset,
            block: true,
            end: 0,
            statements: n.statements.iter().map(|x| x.span().start.offset).collect(),
            saved: Vec::new(),
        });
    }

    pub(super) fn leave_block(&self, s: &mut State) {
        if s.narrows.last().is_some_and(|frame| frame.block) {
            s.pop_narrows();
        }
    }

    pub(super) fn enter_statement(&self, s: &mut State, n: &Statement<'_>) {
        let start = n.span().start.offset;
        if s.in_block(start) {
            let facts = self.doc_facts(s, n, start);
            s.narrow(&facts);
        }
        if let Some(facts) = s.pending_narrows.remove(&start) {
            s.narrows.push(NarrowFrame {
                start,
                block: false,
                end: 0,
                statements: Vec::new(),
                saved: Vec::new(),
            });
            s.narrow(&facts);
        }
    }

    pub(super) fn leave_statement(&self, s: &mut State, n: &Statement<'_>) {
        let start = n.span().start.offset;
        let ends_branch = s
            .narrows
            .last()
            .is_some_and(|frame| !frame.block && frame.end == 0 && frame.start == start);
        if ends_branch {
            s.pop_narrows();
        }
        if s.in_block(start) {
            let facts = consistent(self.rest_facts(s, n));
            s.narrow(&facts);
        }
    }

    /// Az utasítás utáni blokk-részre érvényes tények: korai kilépés, `assert`, `throw_unless` és társai.
    fn rest_facts(&self, s: &State, n: &Statement<'_>) -> Vec<Fact> {
        match n {
            Statement::If(n) => {
                let IfBody::Statement(body) = &n.body else {
                    return Vec::new();
                };
                if body.else_clause.is_some()
                    || body.else_if_clauses.iter().next().is_some()
                    || !exits(body.statement)
                {
                    return Vec::new();
                }
                self.negated_facts(s, n.condition)
            }
            Statement::Expression(e) => {
                let Expression::Call(Call::Function(call)) = strip(e.expression) else {
                    return Vec::new();
                };
                let Expression::Identifier(i) = strip(call.function) else {
                    return Vec::new();
                };
                let Some(first) = call.argument_list.arguments.iter().next() else {
                    return Vec::new();
                };
                let condition = match first {
                    Argument::Positional(x) => x.value,
                    Argument::Named(x) => x.value,
                };
                let name = lossy(i.value())
                    .trim_start_matches('\\')
                    .to_ascii_lowercase();
                match name.as_str() {
                    "assert" | "throw_unless" | "abort_unless" => self.facts(s, condition),
                    "throw_if" | "abort_if" => self.negated_facts(s, condition),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// `/** @var Foo $x */` egy utasítás fölött. Az `$x = …` értékadást az értékadás-ág kezeli (ott a kikövetkeztetett
    /// típus erősebb), a `foreach` céljait a `foreach` saját típusozása.
    fn doc_facts(&self, s: &State, n: &Statement<'_>, start: u32) -> Vec<Fact> {
        let skip = match n {
            Statement::Foreach(_) => return Vec::new(),
            Statement::Expression(e) => match strip(e.expression) {
                Expression::Assignment(a) => self.subject(a.lhs),
                _ => None,
            },
            _ => None,
        };
        let Some(raw) = doc_comment_before(self.parsed, start) else {
            return Vec::new();
        };
        let facts = var_tags(&raw)
            .into_iter()
            .filter_map(|(ty, var)| {
                let var = var?;
                if skip.as_deref() == Some(var.as_str()) {
                    return None;
                }
                let class = class_type(&ty)?;
                Some((var, s.resolver.resolve_class(&class)))
            })
            .collect();
        consistent(facts)
    }

    /// `$c ? A::make() : A::find(1)`, `$a ?? $b`, `match`: típus csak akkor, ha minden (nem `null` / `throw`) ág
    /// ugyanazt az egy ismert osztályt adja.
    pub(super) fn arms_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        let arms: Vec<&Expression<'_>> = match strip(e) {
            Expression::Conditional(c) => vec![c.then.unwrap_or(c.condition), c.r#else],
            Expression::Binary(b) if matches!(b.operator, BinaryOperator::NullCoalesce(_)) => {
                vec![b.lhs, b.rhs]
            }
            Expression::Match(m) => m
                .arms
                .iter()
                .map(|arm| match arm {
                    MatchArm::Default(d) => d.expression,
                    MatchArm::Expression(x) => x.expression,
                })
                .collect(),
            _ => return None,
        };
        let mut found: Option<String> = None;
        for arm in arms {
            if matches!(
                strip(arm),
                Expression::Literal(Literal::Null(_)) | Expression::Throw(_)
            ) {
                continue;
            }
            let ty = self.arm_type(s, arm)?;
            if found.as_ref().is_some_and(|known| *known != ty) {
                return None;
            }
            found = Some(ty);
        }
        found
    }

    fn arm_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        self.typed_expr(s, e)
            .or_else(|| match strip(e) {
                Expression::Variable(_) | Expression::Access(Access::Property(_)) => {
                    self.set_receiver_type(s, e)
                }
                _ => None,
            })
            .or_else(|| self.arms_type(s, e))
    }
}
