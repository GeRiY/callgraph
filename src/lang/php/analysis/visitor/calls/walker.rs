use super::{
    closures::Shape,
    docs::ClassDocs,
    helpers::Collector,
    state::{FnFrame, State},
};
use mago_span::HasSpan;
use mago_syntax::cst::*;
use mago_syntax::walker::Walker;

impl<'a, 'arena> Walker<'a, 'arena, State> for Collector<'_, '_> {
    fn walk_in_class(&self, n: &Class<'arena>, s: &mut State) {
        s.container = Some(super::lossy(n.name.value));
        s.tracker.clear_properties();
        self.collect_properties(&n.members, s);
        s.resolver.enter_container(
            s.container.as_deref().unwrap_or(""),
            n.extends
                .as_ref()
                .map(|x| {
                    x.types
                        .iter()
                        .map(|t| s.resolver.resolve_class(&self.parsed.text(t.span())))
                        .collect()
                })
                .unwrap_or_default(),
        );
        self.enter_class_docs(s, &n.members, n.span().start.offset);
    }
    fn walk_out_class(&self, _: &Class<'arena>, s: &mut State) {
        s.container = None;
        s.docs = ClassDocs::default();
        s.resolver.leave_container()
    }
    fn walk_in_interface(&self, n: &Interface<'arena>, s: &mut State) {
        s.container = Some(super::lossy(n.name.value));
        s.tracker.clear_properties();
        self.collect_properties(&n.members, s);
        s.resolver
            .enter_container(s.container.as_deref().unwrap_or(""), vec![]);
        self.enter_class_docs(s, &n.members, n.span().start.offset);
    }
    fn walk_out_interface(&self, _: &Interface<'arena>, s: &mut State) {
        s.container = None;
        s.docs = ClassDocs::default();
        s.resolver.leave_container()
    }
    fn walk_in_trait(&self, n: &Trait<'arena>, s: &mut State) {
        s.container = Some(super::lossy(n.name.value));
        s.tracker.clear_properties();
        self.collect_properties(&n.members, s);
        s.resolver
            .enter_container(s.container.as_deref().unwrap_or(""), vec![]);
        self.enter_class_docs(s, &n.members, n.span().start.offset);
    }
    fn walk_out_trait(&self, _: &Trait<'arena>, s: &mut State) {
        s.container = None;
        s.docs = ClassDocs::default();
        s.resolver.leave_container()
    }
    fn walk_in_enum(&self, n: &Enum<'arena>, s: &mut State) {
        s.container = Some(super::lossy(n.name.value));
        s.tracker.clear_properties();
        self.collect_properties(&n.members, s);
        s.resolver
            .enter_container(s.container.as_deref().unwrap_or(""), vec![]);
        self.enter_class_docs(s, &n.members, n.span().start.offset);
    }
    fn walk_out_enum(&self, _: &Enum<'arena>, s: &mut State) {
        s.container = None;
        s.docs = ClassDocs::default();
        s.resolver.leave_container()
    }
    fn walk_in_anonymous_class(&self, n: &AnonymousClass<'arena>, s: &mut State) {
        s.anon.enter(n, &mut s.container, &s.caller);
        // a referencia itt a property-típusokat a névtelen osztályéra cseréli, és kilépéskor nem állítja vissza
        s.tracker.clear_properties();
        s.docs = ClassDocs::default();
        self.collect_properties(&n.members, s);
    }
    fn walk_out_anonymous_class(&self, _: &AnonymousClass<'arena>, s: &mut State) {
        s.anon.leave(&mut s.container);
        // a referencia a névtelen osztály után nem ismer aktuális osztályt: a `self` innen közönséges névként oldódik fel
        s.resolver.leave_container();
    }
    fn walk_in_partial_argument_list(&self, n: &PartialArgumentList<'arena>, s: &mut State) {
        s.anon
            .args_in(n.span().start.offset, &mut s.container, &mut s.caller);
    }
    fn walk_out_partial_argument_list(&self, n: &PartialArgumentList<'arena>, s: &mut State) {
        s.anon
            .args_out(n.span().start.offset, &mut s.container, &mut s.caller);
    }
    fn walk_in_method(&self, n: &Method<'arena>, s: &mut State) {
        let mut name = super::lossy(n.name.value);
        if s.closure_depth > 0 {
            name.push_str(&format!(".<closure>{}", s.closure_depth));
        }
        s.caller = Some(name);
        s.tracker.clear_locals();
        s.callables.clear();
        s.query_vars.clear();
        s.relation_vars.clear();
        self.reset_vars(s, &n.parameter_list);
        self.register_callable_params(s, &n.parameter_list);
        s.tracker
            .set("__caller", s.caller.clone().unwrap_or_default());
        self.type_params(s, &n.parameter_list, Some(n.span().start.offset));
        self.scope_param(s, n);
    }
    fn walk_in_assignment(&self, n: &Assignment<'arena>, s: &mut State) {
        self.register_local_closure(s, n);
        self.note_query_var(s, n);
    }
    fn walk_out_assignment(&self, n: &Assignment<'arena>, s: &mut State) {
        // a jobb oldal bejárása után: a benne hívott `$x->m()` még a régi `$x`-et látja
        self.assign_var(s, n);
    }
    fn walk_in_if(&self, n: &If<'arena>, s: &mut State) {
        self.enter_branch(s);
        self.note_narrowing(s, n);
    }
    fn walk_out_if(&self, _: &If<'arena>, s: &mut State) {
        self.leave_branch(s);
    }
    fn walk_in_switch(&self, _: &Switch<'arena>, s: &mut State) {
        self.enter_branch(s);
    }
    fn walk_out_switch(&self, _: &Switch<'arena>, s: &mut State) {
        self.leave_branch(s);
    }
    fn walk_in_try(&self, _: &Try<'arena>, s: &mut State) {
        self.enter_branch(s);
    }
    fn walk_out_try(&self, _: &Try<'arena>, s: &mut State) {
        self.leave_branch(s);
    }
    fn walk_in_block(&self, n: &Block<'arena>, s: &mut State) {
        self.enter_block(s, n);
    }
    fn walk_out_block(&self, _: &Block<'arena>, s: &mut State) {
        self.leave_block(s);
    }
    fn walk_in_match(&self, n: &Match<'arena>, s: &mut State) {
        self.note_match_narrowing(s, n);
    }
    fn walk_in_expression(&self, n: &Expression<'arena>, s: &mut State) {
        self.enter_expression(s, n);
    }
    fn walk_out_expression(&self, n: &Expression<'arena>, s: &mut State) {
        self.leave_expression(s, n);
    }
    fn walk_in_statement(&self, n: &Statement<'arena>, s: &mut State) {
        self.enter_statement(s, n);
    }
    fn walk_out_statement(&self, n: &Statement<'arena>, s: &mut State) {
        self.leave_statement(s, n);
    }
    fn walk_in_foreach(&self, n: &Foreach<'arena>, s: &mut State) {
        self.enter_branch(s);
        // a ciklusváltozó értékadás: a szűkítés itt véget ér
        let targets = match &n.target {
            ForeachTarget::Value(t) => vec![t.value],
            ForeachTarget::KeyValue(t) => vec![t.key, t.value],
        };
        for target in targets {
            if let Some(name) = self.subject(target)
                && let Some(original) = s.unnarrow(&name)
            {
                s.set_var(&name, original);
            }
        }
        self.foreach_var_types(s, n);
        self.foreach_relation_var(s, n);
        self.enter_foreach(s, n);
    }
    fn walk_out_foreach(&self, n: &Foreach<'arena>, s: &mut State) {
        self.close_loops(s, n.span());
        self.leave_branch(s);
    }
    fn walk_in_while(&self, n: &While<'arena>, s: &mut State) {
        self.enter_branch(s);
        self.enter_plain_loop(s, n.span(), n.body.span(), "while");
    }
    fn walk_out_while(&self, n: &While<'arena>, s: &mut State) {
        self.close_loops(s, n.span());
        self.leave_branch(s);
    }
    fn walk_in_do_while(&self, n: &DoWhile<'arena>, s: &mut State) {
        self.enter_branch(s);
        self.enter_plain_loop(s, n.span(), n.statement.span(), "do");
    }
    fn walk_out_do_while(&self, n: &DoWhile<'arena>, s: &mut State) {
        self.close_loops(s, n.span());
        self.leave_branch(s);
    }
    fn walk_in_for(&self, n: &For<'arena>, s: &mut State) {
        self.enter_branch(s);
        self.enter_plain_loop(s, n.span(), n.body.span(), "for");
    }
    fn walk_out_for(&self, n: &For<'arena>, s: &mut State) {
        self.close_loops(s, n.span());
        self.leave_branch(s);
    }
    fn walk_out_method(&self, _: &Method<'arena>, s: &mut State) {
        s.caller = None
    }
    fn walk_in_function(&self, n: &Function<'arena>, s: &mut State) {
        // a függvény saját hatókör: a hívó a függvény neve, a külső (top-level) típusok kilépéskor visszajönnek
        s.fn_frames.push(FnFrame {
            caller: s.caller.take(),
            tracker: s.tracker.clone(),
            callables: std::mem::take(&mut s.callables),
        });
        s.caller = Some(super::lossy(n.name.value));
        s.tracker.clear_locals();
        s.query_vars.clear();
        s.relation_vars.clear();
        self.reset_vars(s, &n.parameter_list);
        self.register_callable_params(s, &n.parameter_list);
        self.type_params(s, &n.parameter_list, Some(n.span().start.offset));
    }
    fn walk_out_function(&self, _: &Function<'arena>, s: &mut State) {
        if let Some(frame) = s.fn_frames.pop() {
            s.caller = frame.caller;
            s.tracker = frame.tracker;
            s.callables = frame.callables;
            s.relation_vars.clear();
            s.elem_vars.clear();
            s.return_vars.clear();
        }
    }
    fn walk_in_closure(&self, n: &Closure<'arena>, s: &mut State) {
        let shape = Shape {
            arrow: false,
            is_static: n.r#static.is_some(),
            params: &n.parameter_list,
            ret: &n.return_type_hint,
            uses: Self::closure_uses(n),
        };
        self.enter_closure_node(s, n, shape);
        self.register_callable_params(s, &n.parameter_list);
        self.enter_scope(s, Some(&Self::closure_uses(n)));
        self.shadow_params(s, &n.parameter_list);
        self.enter_callback_element(s, n.span().start.offset, &n.parameter_list);
        self.enter_builder_param(s, n.span().start.offset, &n.parameter_list);
        s.closure_depth += 1;
    }
    fn walk_out_closure(&self, _: &Closure<'arena>, s: &mut State) {
        s.closure_depth = s.closure_depth.saturating_sub(1);
        self.unshadow_params(s);
        self.leave_scope(s);
        self.leave_closure_node(s);
    }
    fn walk_in_arrow_function(&self, n: &ArrowFunction<'arena>, s: &mut State) {
        let shape = Shape {
            arrow: true,
            is_static: n.r#static.is_some(),
            params: &n.parameter_list,
            ret: &n.return_type_hint,
            uses: Vec::new(),
        };
        self.enter_closure_node(s, n, shape);
        self.register_callable_params(s, &n.parameter_list);
        self.enter_scope(s, None);
        self.shadow_params(s, &n.parameter_list);
        self.enter_callback_element(s, n.span().start.offset, &n.parameter_list);
        self.enter_builder_param(s, n.span().start.offset, &n.parameter_list);
        s.closure_depth += 1;
    }
    fn walk_out_arrow_function(&self, _: &ArrowFunction<'arena>, s: &mut State) {
        s.closure_depth = s.closure_depth.saturating_sub(1);
        self.unshadow_params(s);
        self.leave_scope(s);
        self.leave_closure_node(s);
    }
    fn walk_in_function_call(&self, n: &FunctionCall<'arena>, s: &mut State) {
        if let Expression::Identifier(i) = super::strip(n.function) {
            let name: String = super::lossy(i.value()).trim_start_matches('\\').into();
            let x = self.push(s, n, "func_call", name.clone());
            self.note_closure_args(s, &name, true, &n.argument_list);
            s.calls[x].args = self.args(&n.argument_list);
            // `call_user_func($x)`, `app($var)`… — a hívás marad, mellé a dinamikus jelölés
            self.dynamic_named_function(s, n, &name);
        } else {
            // `$fn(...)`, `$handlers['k'](...)`: változó / kifejezés a hívott
            self.dynamic_callee(s, n);
        }
        // `array_map(fn ($x) => …, $items)`: a callback törzse ciklus
        self.enter_function_callback(s, n);
    }
    fn walk_out_function_call(&self, n: &FunctionCall<'arena>, s: &mut State) {
        self.close_loops(s, n.span());
    }
    fn walk_out_method_call(&self, n: &MethodCall<'arena>, s: &mut State) {
        self.close_loops(s, n.span());
    }
    fn walk_in_method_call(&self, n: &MethodCall<'arena>, s: &mut State) {
        // ciklus-tények: a ciklusváltozón át elért reláció, az előtöltés, és a kollekció-callback kerete
        if let ClassLikeMemberSelector::Identifier(m) = &n.method {
            self.lazy_property(s, n.object, Some(super::lossy(m.value).as_str()));
        }
        self.lazy_method(s, n);
        self.note_load(s, n);
        if let ClassLikeMemberSelector::Identifier(m) = &n.method {
            let x = self.push(s, n, "method_call", super::lossy(m.value));
            self.note_closure_args(s, &super::lossy(m.value), false, &n.argument_list);
            self.note_builder_closures(
                s,
                Some(n.object),
                None,
                &super::lossy(m.value),
                &n.argument_list,
            );
            // több soros láncnál (`X::make()\n->to()\n->send()`) a hívás sora a `->név(` sora, nem a lánc eleje
            s.calls[x].line = self.parsed.lines_of(&n.method).0;
            s.calls[x].on = Some(match super::strip(n.object) {
                Expression::Variable(Variable::Direct(v)) if v.name == b"$this" => "this".into(),
                Expression::Variable(Variable::Direct(v)) => super::lossy(v.name),
                Expression::Access(Access::Property(p)) => {
                    match (super::strip(p.object), &p.property) {
                        (
                            Expression::Variable(Variable::Direct(v)),
                            ClassLikeMemberSelector::Identifier(i),
                        ) if v.name == b"$this" => format!("this->{}", super::lossy(i.value)),
                        _ => "<expr>".into(),
                    }
                }
                _ => "<expr>".into(),
            });
            let name = super::lossy(m.value);
            // a `flows` fogadó-típusa: a metódusnév helyével (nem ütközik tulajdonság-hozzáféréssel)
            self.note_property_receiver(s, n.method.span().start.offset, n.object);
            // `Builder`-hintelt változón a nem beépített név (scope) a láncból oldódik fel, nem a hintből
            if let Some(ty) = self
                .set_receiver_type(s, n.object)
                .filter(|_| !self.hinted_builder_scope(s, n.object, &name))
            {
                s.calls[x].resolved = Some(format!("{ty}::{name}"));
            } else if let Some(target) = self.this_method_target(s, n.object, &name) {
                // `@method`-dal deklarált, vagy a `@mixin` osztályra továbbított `$this->m()`
                s.calls[x].resolved = Some(target);
            } else {
                // `X::make()->id()`: a fogadó típusa másik fájl visszatérési típusából derül ki (index-időben)
                self.defer_chain(s, x, n.object);
            }
            s.calls[x].args = self.args(&n.argument_list);
            self.dynamic_container_make(s, n, n.object, m.value, &n.argument_list);
        } else {
            // `$obj->$m()`, `$obj->{$expr}()`: a metódusnév futásidőben dől el
            let text = self.span_text(n.object, &n.method);
            self.push_dynamic(s, n, &text);
        }
        self.enter_method_callback(s, n);
    }
    /// Első osztályú callable (`$this->m(...)`, `$obj->m(...)`): hivatkozás (`handler`), nem hívás — az `impact`, a
    /// hívó-lista és a `--grep` látja, a `(ref)` jelöli; argumentumok nélkül.
    fn walk_in_method_partial_application(
        &self,
        n: &MethodPartialApplication<'arena>,
        s: &mut State,
    ) {
        if let ClassLikeMemberSelector::Identifier(m) = &n.method {
            let x = self.push(s, n, "method_call", super::lossy(m.value));
            s.calls[x].handler = Some(true);
            s.calls[x].on = Some(match super::strip(n.object) {
                Expression::Variable(Variable::Direct(v)) if v.name == b"$this" => "this".into(),
                Expression::Variable(Variable::Direct(v)) => super::lossy(v.name),
                _ => "<expr>".into(),
            });
            if let Some(ty) = self.set_receiver_type(s, n.object) {
                s.calls[x].resolved = Some(format!("{ty}::{}", super::lossy(m.value)));
            }
        } else {
            let text = self.span_text(n.object, &n.method);
            self.push_dynamic(s, n, &text);
        }
    }
    /// `Foo::m(...)`, `self::m(...)`, `static::m(...)`, `parent::m(...)`: statikus metódus-hivatkozás, a feloldás mint a
    /// `static_call`-nál (import / névtér; `self` / `static` / `parent` a saját osztályra).
    fn walk_in_static_method_partial_application(
        &self,
        n: &StaticMethodPartialApplication<'arena>,
        s: &mut State,
    ) {
        let ClassLikeMemberSelector::Identifier(name) = &n.method else {
            let text = self.span_text(n.class, &n.method);
            self.push_dynamic(s, n, &text);
            return;
        };
        if let Some(c) = self.class(n.class) {
            let m = super::lossy(name.value);
            let x = self.push(s, n, "static_call", format!("{}::{m}", shown(&c)));
            s.calls[x].resolved = Some(format!("{}::{m}", s.resolver.resolve_class(&c)));
            s.calls[x].handler = Some(true);
        }
    }
    /// `foo(...)`, `strlen(...)`: függvény-hivatkozás.
    fn walk_in_function_partial_application(
        &self,
        n: &FunctionPartialApplication<'arena>,
        s: &mut State,
    ) {
        if let Expression::Identifier(i) = super::strip(n.function) {
            let name: String = super::lossy(i.value()).trim_start_matches('\\').into();
            let x = self.push(s, n, "func_call", name);
            s.calls[x].handler = Some(true);
        }
    }
    fn walk_in_null_safe_method_call(&self, n: &NullSafeMethodCall<'arena>, s: &mut State) {
        if let ClassLikeMemberSelector::Identifier(m) = &n.method {
            self.note_property_receiver(s, n.method.span().start.offset, n.object);
            let x = self.push(s, n, "nullsafe_method_call", super::lossy(m.value));
            self.note_closure_args(s, &super::lossy(m.value), false, &n.argument_list);
            self.note_builder_closures(
                s,
                Some(n.object),
                None,
                &super::lossy(m.value),
                &n.argument_list,
            );
            s.calls[x].line = self.parsed.lines_of(&n.method).0;
            s.calls[x].on = Some(match super::strip(n.object) {
                Expression::Variable(Variable::Direct(v)) if v.name == b"$this" => "this".into(),
                Expression::Variable(Variable::Direct(v)) => super::lossy(v.name),
                Expression::Access(Access::Property(p)) => {
                    match (super::strip(p.object), &p.property) {
                        (
                            Expression::Variable(Variable::Direct(v)),
                            ClassLikeMemberSelector::Identifier(i),
                        ) if v.name == b"$this" => format!("this->{}", super::lossy(i.value)),
                        _ => "<expr>".into(),
                    }
                }
                _ => "<expr>".into(),
            });
            if let Some(ty) = self.set_receiver_type(s, n.object) {
                s.calls[x].resolved = Some(format!("{ty}::{}", super::lossy(m.value)));
            } else {
                self.defer_chain(s, x, n.object);
            }
            s.calls[x].args = self.args(&n.argument_list)
        } else {
            let text = self.span_text(n.object, &n.method);
            self.push_dynamic(s, n, &text);
        }
    }
    fn walk_in_static_method_call(&self, n: &StaticMethodCall<'arena>, s: &mut State) {
        // `Foo::$m()`, `$class::{$expr}()`: a metódusnév futásidőben dől el — nem `Foo::<dynamic>` hívás-él
        let ClassLikeMemberSelector::Identifier(name) = &n.method else {
            let text = self.span_text(n.class, &n.method);
            self.push_dynamic(s, n, &text);
            return;
        };
        if let Some(c) = self.class(n.class) {
            let m = super::lossy(name.value);
            let x = self.push(s, n, "static_call", format!("{}::{m}", shown(&c)));
            self.note_closure_args(s, &m, false, &n.argument_list);
            let class = s.resolver.resolve_class(&c);
            self.note_builder_closures(s, None, Some(&class), &m, &n.argument_list);
            s.calls[x].resolved = Some(format!("{}::{m}", s.resolver.resolve_class(&c)));
            s.calls[x].args = self.args(&n.argument_list);
            self.invokable_route(s, n, &c, &m);
        }
    }
    fn walk_in_array(&self, n: &Array<'arena>, s: &mut State) {
        self.callable_pair(s, n, n.elements.iter());
    }
    fn walk_in_legacy_array(&self, n: &LegacyArray<'arena>, s: &mut State) {
        self.callable_pair(s, n, n.elements.iter());
    }
    fn walk_in_instantiation(&self, n: &Instantiation<'arena>, s: &mut State) {
        if let Some(c) = self.class(n.class) {
            let x = self.push(s, n, "new", shown(&c).to_string());
            s.calls[x].resolved = Some(s.resolver.resolve_class(&c))
        } else {
            // `new $class(...)`, `new $obj->prop(...)`: az osztály futásidőben dől el
            self.dynamic_new(s, n);
        }
    }
    fn walk_in_class_constant_access(&self, n: &ClassConstantAccess<'arena>, s: &mut State) {
        if let (Some(c), ClassLikeConstantSelector::Identifier(k)) =
            (self.class(n.class), &n.constant)
        {
            if k.value == b"class" {
                // `X::class`: osztály-hivatkozás (a `self` / `static` / `parent` nem az)
                self.class_ref(s, n, &c, None);
                return;
            }
            let x = self.push(
                s,
                n,
                "const_fetch",
                format!("{}::{}", shown(&c), super::lossy(k.value)),
            );
            s.calls[x].resolved = Some(format!(
                "{}::{}",
                s.resolver.resolve_class(&c),
                super::lossy(k.value)
            ))
        }
    }
    fn walk_in_property_access(&self, n: &PropertyAccess<'arena>, s: &mut State) {
        self.note_property_receiver(s, n.span().start.offset, n.object);
        // `$order->customer->name`: a ciklusváltozó relációját olvassák tovább
        if let ClassLikeMemberSelector::Identifier(next) = &n.property {
            self.lazy_property(s, n.object, Some(super::lossy(next.value).as_str()));
        }
    }
    fn walk_in_null_safe_property_access(&self, n: &NullSafePropertyAccess<'arena>, s: &mut State) {
        self.note_property_receiver(s, n.span().start.offset, n.object);
    }
    fn walk_in_static_property_access(&self, n: &StaticPropertyAccess<'arena>, s: &mut State) {
        let (Some(c), Variable::Direct(v)) = (self.class(n.class), &n.property) else {
            return;
        };
        let name = super::lossy(v.name);
        let target = format!("{}::{name}", shown(&c));
        let x = self.push(s, n, "static_property_fetch", target.clone());
        s.calls[x].resolved = Some(format!("{}::{name}", s.resolver.resolve_class(&c)));
        s.calls[x].on = Some(target);
    }
}

/// Az osztálynév a hívás-célban: a vezető `\\` nélkül (a feloldott alak külön: `resolve_class`).
fn shown(class: &str) -> &str {
    class.trim_start_matches('\\')
}
