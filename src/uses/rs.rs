//! A `uses` Rust forrása (syn): egy név érintései egy fájlban `Event`-ekként.
//!
//! `x` (típus / trait / függvény / modul / mező / variáns neve): minden érintés. `Típus.x` / `Típus::x` (mező, variáns,
//! asszociált fv. / konstans): csak az `x`, amelynek a gazdája a `Típus` (`self` / `Self` az `impl` típusa), a többi
//! `x.mező` ismeretlen fogadójú (`?`). Fajták: `def` (deklaráció), `impl`, `new` (struct-literál, tuple-struct /
//! variáns építése), `static` (`Típus::név` kifejezés), `type` (típus-pozíció, `use`, trait-korlát), `call`,
//! `write` (mező-értékadás, struct-literál mező, `&mut`), `read` (mező-olvasás, minta).

use std::collections::HashSet;

use proc_macro2::Ident;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, Member, Path, Type, UseTree};

use super::Kind;
use super::other::{Event, Recv};

struct Walk<'s> {
    name: &'s str,
    /// `Típus.x` kérésnél a típus.
    class: Option<&'s str>,
    /// A környező `impl` / `trait` típusai.
    impls: Vec<String>,
    funcs: Vec<String>,
    in_pat: usize,
    /// A `Típus::x` (vagy `Típus::*`) be van importálva: a puszta `x` is a típus tagja.
    imported: bool,
    handled: HashSet<(usize, usize)>,
    events: Vec<Event>,
}

fn same(ident: &Ident, text: &str) -> bool {
    ident.to_string() == text
}

fn pos(ident: &Ident) -> (usize, usize) {
    let start = ident.span().start();
    (start.line, start.column)
}

/// A típus utolsó útszegmense (`&Foo<T>` → `Foo`).
fn type_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Type::Reference(r) => type_name(&r.elem),
        Type::Paren(p) => type_name(&p.elem),
        Type::Group(g) => type_name(&g.elem),
        _ => None,
    }
}

fn path_text(path: &Path) -> String {
    path.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

/// A `use` fa levelei: (teljes út, a levél sora).
fn leaves(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<(Vec<String>, usize)>) {
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            leaves(&p.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(n) => {
            let mut full = prefix.clone();
            if n.ident != "self" {
                full.push(n.ident.to_string());
            }
            out.push((full, n.ident.span().start().line));
        }
        UseTree::Rename(r) => {
            let mut full = prefix.clone();
            if r.ident != "self" {
                full.push(r.ident.to_string());
            }
            out.push((full, r.ident.span().start().line));
        }
        UseTree::Glob(g) => {
            let mut full = prefix.clone();
            full.push("*".to_owned());
            out.push((full, g.star_token.span().start().line));
        }
        UseTree::Group(g) => {
            for item in &g.items {
                leaves(item, prefix, out);
            }
        }
    }
}

impl Walk<'_> {
    fn label(&self, op: &str) -> String {
        let mut label = match (self.impls.last(), self.funcs.last()) {
            (Some(t), Some(f)) => format!("{t}.{f}"),
            (None, Some(f)) => f.clone(),
            (Some(t), None) => t.clone(),
            (None, None) => String::new(),
        };
        if !op.is_empty() {
            if !label.is_empty() {
                label.push(' ');
            }
            label.push_str(op);
        }
        label
    }

    fn push(&mut self, kind: Kind, line: usize, op: &str, recv: Recv) {
        let text = self.label(op);
        self.events.push(Event {
            kind,
            line: line as u32,
            text,
            recv,
        });
    }

    /// Egy deklaráció (a szöveg a kért névre végződik, nincs `label`).
    fn def(&mut self, ident: &Ident, text: String, owner: Option<&str>) {
        self.events.push(Event {
            kind: Kind::Def,
            line: ident.span().start().line as u32,
            text,
            recv: owner.map_or(Recv::Unknown, |o| Recv::Type(o.to_owned())),
        });
    }

    fn is(&self, ident: &Ident) -> bool {
        same(ident, self.name)
    }

    /// A `Self` / név feloldása az `impl` típusára.
    fn owner(&self, path: &Path) -> Option<String> {
        let last = path.segments.last()?.ident.to_string();
        if last == "Self" {
            self.impls.last().cloned()
        } else {
            Some(last)
        }
    }

    /// A tag (mező / variáns) gazdája a kért típus-e (`Típus.x`-nél); típus nélküli kérésnél mindig.
    fn owned(&self, owner: Option<&str>) -> bool {
        match self.class {
            None => true,
            Some(class) => owner == Some(class),
        }
    }

    /// Az út érinti-e a kért nevet: a találat azonosítója és a fogadó típusa.
    fn path_hit(&self, path: &Path) -> Option<(Ident, Recv)> {
        let segs: Vec<&Ident> = path.segments.iter().map(|s| &s.ident).collect();
        for (i, seg) in segs.iter().enumerate() {
            if !self.is(seg) {
                continue;
            }
            let Some(class) = self.class else {
                return Some(((*seg).clone(), Recv::Unknown));
            };
            if i > 0 {
                let prev = segs[i - 1];
                if same(prev, class)
                    || (same(prev, "Self") && self.impls.last().is_some_and(|t| t == class))
                {
                    return Some(((*seg).clone(), Recv::Type(class.to_owned())));
                }
            } else if segs.len() == 1 && self.imported {
                return Some(((*seg).clone(), Recv::Type(class.to_owned())));
            }
        }
        None
    }

    /// `self` fogadó → az `impl` típusa, más → ismeretlen.
    fn recv_of(&self, base: &Expr) -> Recv {
        if let Expr::Path(p) = base
            && p.path.is_ident("self")
            && let Some(t) = self.impls.last()
        {
            return Recv::Type(t.clone());
        }
        Recv::Unknown
    }

    /// `x.név` mező-hozzáférés kifejezés-e a kért névvel: a mező azonosítója.
    fn field_of<'a>(&self, expr: &'a Expr) -> Option<&'a syn::ExprField> {
        match expr {
            Expr::Field(f) => match &f.member {
                Member::Named(id) if self.is(id) => Some(f),
                _ => None,
            },
            _ => None,
        }
    }

    fn write_field(&mut self, expr: &Expr, op: &str) {
        let Some(f) = self.field_of(expr) else {
            return;
        };
        let Member::Named(id) = &f.member else {
            return;
        };
        self.handled.insert(pos(id));
        let recv = self.recv_of(&f.base);
        self.push(Kind::Write, id.span().start().line, op, recv);
    }

    fn method_def(&mut self, ident: &Ident) {
        if !self.is(ident) {
            return;
        }
        let owner = self.impls.last().cloned();
        if !self.owned(owner.as_deref()) {
            return;
        }
        let text = owner
            .as_ref()
            .map_or_else(|| "fn".to_owned(), |o| format!("{o} method"));
        self.def(ident, text, owner.as_deref());
    }

    /// Egy `use` levél és a kért név viszonya.
    fn use_leaf(&mut self, full: &[String], line: usize) {
        let hit = match self.class {
            None => full.iter().any(|s| s == self.name),
            Some(class) => {
                if full.last().is_some_and(|l| l == "*")
                    && full.len() >= 2
                    && full[full.len() - 2] == class
                {
                    self.imported = true;
                }
                let n = full.len();
                let hit = n >= 2 && full[n - 1] == self.name && full[n - 2] == class;
                if hit {
                    self.imported = true;
                }
                hit
            }
        };
        if hit {
            let recv = self
                .class
                .map_or(Recv::Unknown, |c| Recv::Type(c.to_owned()));
            self.events.push(Event {
                kind: Kind::Type,
                line: line as u32,
                text: format!("use {}", full.join("::")),
                recv,
            });
        }
    }
}

impl<'ast> Visit<'ast> for Walk<'_> {
    fn visit_item_use(&mut self, n: &'ast syn::ItemUse) {
        let mut out = Vec::new();
        leaves(&n.tree, &mut Vec::new(), &mut out);
        for (full, line) in out {
            self.use_leaf(&full, line);
        }
    }

    fn visit_item_struct(&mut self, n: &'ast syn::ItemStruct) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, format!("struct {}", n.ident), None);
        }
        let owner = n.ident.to_string();
        if let syn::Fields::Named(fields) = &n.fields {
            for f in &fields.named {
                if let Some(id) = &f.ident
                    && self.is(id)
                    && self.owned(Some(owner.as_str()))
                {
                    self.def(id, format!("{owner} field"), Some(owner.as_str()));
                }
            }
        }
        visit::visit_item_struct(self, n);
    }

    fn visit_item_enum(&mut self, n: &'ast syn::ItemEnum) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, format!("enum {}", n.ident), None);
        }
        let owner = n.ident.to_string();
        for v in &n.variants {
            if self.is(&v.ident) && self.owned(Some(owner.as_str())) {
                self.def(&v.ident, format!("{owner} variant"), Some(owner.as_str()));
            }
        }
        visit::visit_item_enum(self, n);
    }

    fn visit_item_trait(&mut self, n: &'ast syn::ItemTrait) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, format!("trait {}", n.ident), None);
        }
        self.impls.push(n.ident.to_string());
        visit::visit_item_trait(self, n);
        self.impls.pop();
    }

    fn visit_item_type(&mut self, n: &'ast syn::ItemType) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, format!("type {}", n.ident), None);
        }
        visit::visit_item_type(self, n);
    }

    fn visit_item_const(&mut self, n: &'ast syn::ItemConst) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, "const".to_owned(), None);
        }
        visit::visit_item_const(self, n);
    }

    fn visit_item_static(&mut self, n: &'ast syn::ItemStatic) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, "static".to_owned(), None);
        }
        visit::visit_item_static(self, n);
    }

    fn visit_item_mod(&mut self, n: &'ast syn::ItemMod) {
        if self.class.is_none() && self.is(&n.ident) {
            self.def(&n.ident, format!("mod {}", n.ident), None);
        }
        visit::visit_item_mod(self, n);
    }

    fn visit_item_fn(&mut self, n: &'ast syn::ItemFn) {
        if self.class.is_none() && self.is(&n.sig.ident) {
            self.def(&n.sig.ident, "fn".to_owned(), None);
        }
        self.funcs.push(n.sig.ident.to_string());
        visit::visit_item_fn(self, n);
        self.funcs.pop();
    }

    fn visit_impl_item_fn(&mut self, n: &'ast syn::ImplItemFn) {
        self.method_def(&n.sig.ident);
        self.funcs.push(n.sig.ident.to_string());
        visit::visit_impl_item_fn(self, n);
        self.funcs.pop();
    }

    fn visit_trait_item_fn(&mut self, n: &'ast syn::TraitItemFn) {
        self.method_def(&n.sig.ident);
        self.funcs.push(n.sig.ident.to_string());
        visit::visit_trait_item_fn(self, n);
        self.funcs.pop();
    }

    fn visit_impl_item_const(&mut self, n: &'ast syn::ImplItemConst) {
        let owner = self.impls.last().cloned();
        if self.is(&n.ident) && self.owned(owner.as_deref()) {
            self.def(&n.ident, "const".to_owned(), owner.as_deref());
        }
        visit::visit_impl_item_const(self, n);
    }

    fn visit_item_impl(&mut self, n: &'ast syn::ItemImpl) {
        let ty = type_name(&n.self_ty).unwrap_or_default();
        if self.class.is_none() {
            if ty == self.name
                && let Type::Path(p) = &*n.self_ty
                && let Some((id, _)) = self.path_hit(&p.path)
            {
                self.handled.insert(pos(&id));
                let text = match &n.trait_ {
                    Some((_, tp, _)) => format!("impl {} for {ty}", path_text(tp)),
                    None => format!("impl {ty}"),
                };
                self.events.push(Event {
                    kind: Kind::Impl,
                    line: id.span().start().line as u32,
                    text,
                    recv: Recv::Type(ty.clone()),
                });
            }
            if let Some((_, tp, _)) = &n.trait_
                && let Some((id, _)) = self.path_hit(tp)
            {
                self.handled.insert(pos(&id));
                self.events.push(Event {
                    kind: Kind::Impl,
                    line: id.span().start().line as u32,
                    text: format!("impl {} for {ty}", path_text(tp)),
                    recv: Recv::Type(ty.clone()),
                });
            }
        }
        self.impls.push(ty);
        visit::visit_item_impl(self, n);
        self.impls.pop();
    }

    fn visit_type_path(&mut self, n: &'ast syn::TypePath) {
        if let Some((id, recv)) = self.path_hit(&n.path)
            && self.handled.insert(pos(&id))
        {
            self.push(Kind::Type, id.span().start().line, "", recv);
        }
        visit::visit_type_path(self, n);
    }

    fn visit_trait_bound(&mut self, n: &'ast syn::TraitBound) {
        if let Some((id, recv)) = self.path_hit(&n.path)
            && self.handled.insert(pos(&id))
        {
            self.push(Kind::Type, id.span().start().line, "bound", recv);
        }
        visit::visit_trait_bound(self, n);
    }

    fn visit_pat(&mut self, n: &'ast syn::Pat) {
        self.in_pat += 1;
        visit::visit_pat(self, n);
        self.in_pat -= 1;
    }

    fn visit_pat_struct(&mut self, n: &'ast syn::PatStruct) {
        let owner = self.owner(&n.path);
        if let Some((id, recv)) = self.path_hit(&n.path)
            && self.handled.insert(pos(&id))
        {
            let kind = if self.class.is_some() {
                Kind::Read
            } else {
                Kind::Type
            };
            self.push(kind, id.span().start().line, "pattern", recv);
        }
        for f in &n.fields {
            if let Member::Named(id) = &f.member
                && self.is(id)
                && self.owned(owner.as_deref())
            {
                self.handled.insert(pos(id));
                let recv = owner.clone().map_or(Recv::Unknown, Recv::Type);
                self.push(Kind::Read, id.span().start().line, "pattern", recv);
            }
        }
        visit::visit_pat_struct(self, n);
    }

    fn visit_pat_tuple_struct(&mut self, n: &'ast syn::PatTupleStruct) {
        if let Some((id, recv)) = self.path_hit(&n.path)
            && self.handled.insert(pos(&id))
        {
            let kind = if self.class.is_some() {
                Kind::Read
            } else {
                Kind::Type
            };
            self.push(kind, id.span().start().line, "pattern", recv);
        }
        visit::visit_pat_tuple_struct(self, n);
    }

    fn visit_expr_struct(&mut self, n: &'ast syn::ExprStruct) {
        let owner = self.owner(&n.path);
        if let Some((id, recv)) = self.path_hit(&n.path)
            && self.handled.insert(pos(&id))
        {
            self.push(Kind::New, id.span().start().line, &path_text(&n.path), recv);
        }
        for f in &n.fields {
            if let Member::Named(id) = &f.member
                && self.is(id)
                && self.owned(owner.as_deref())
            {
                self.handled.insert(pos(id));
                let recv = owner.clone().map_or(Recv::Unknown, Recv::Type);
                let op = format!("{} {{ {} }}", owner.as_deref().unwrap_or(""), self.name);
                self.push(Kind::Write, id.span().start().line, &op, recv);
            }
        }
        visit::visit_expr_struct(self, n);
    }

    fn visit_expr_call(&mut self, n: &'ast syn::ExprCall) {
        if let Expr::Path(p) = &*n.func
            && let Some((id, recv)) = self.path_hit(&p.path)
            && self.handled.insert(pos(&id))
            && let Some(last) = p.path.segments.last()
        {
            let upper = last.ident.to_string().starts_with(char::is_uppercase);
            let kind = if !same(&last.ident, self.name) {
                Kind::Static
            } else if upper {
                Kind::New
            } else {
                Kind::Call
            };
            self.push(kind, id.span().start().line, &path_text(&p.path), recv);
        }
        visit::visit_expr_call(self, n);
    }

    fn visit_expr_path(&mut self, n: &'ast syn::ExprPath) {
        if let Some((id, recv)) = self.path_hit(&n.path) {
            let single_local = n.path.segments.len() == 1
                && self.class.is_none()
                && !self.name.starts_with(char::is_uppercase);
            if !single_local && self.handled.insert(pos(&id)) {
                let kind = match (self.in_pat > 0, self.class.is_some()) {
                    (true, true) => Kind::Read,
                    (true, false) => Kind::Type,
                    _ => Kind::Static,
                };
                self.push(kind, id.span().start().line, &path_text(&n.path), recv);
            }
        }
        visit::visit_expr_path(self, n);
    }

    fn visit_expr_field(&mut self, n: &'ast syn::ExprField) {
        if let Member::Named(id) = &n.member
            && self.is(id)
            && self.handled.insert(pos(id))
        {
            let recv = self.recv_of(&n.base);
            self.push(Kind::Read, id.span().start().line, "", recv);
        }
        visit::visit_expr_field(self, n);
    }

    fn visit_expr_assign(&mut self, n: &'ast syn::ExprAssign) {
        self.write_field(&n.left, "=");
        visit::visit_expr_assign(self, n);
    }

    fn visit_expr_binary(&mut self, n: &'ast syn::ExprBinary) {
        if matches!(
            n.op,
            BinOp::AddAssign(_)
                | BinOp::SubAssign(_)
                | BinOp::MulAssign(_)
                | BinOp::DivAssign(_)
                | BinOp::RemAssign(_)
                | BinOp::BitXorAssign(_)
                | BinOp::BitAndAssign(_)
                | BinOp::BitOrAssign(_)
                | BinOp::ShlAssign(_)
                | BinOp::ShrAssign(_)
        ) {
            self.write_field(&n.left, "op=");
        }
        visit::visit_expr_binary(self, n);
    }

    fn visit_expr_reference(&mut self, n: &'ast syn::ExprReference) {
        if n.mutability.is_some() {
            self.write_field(&n.expr, "&mut");
        }
        visit::visit_expr_reference(self, n);
    }

    fn visit_expr_method_call(&mut self, n: &'ast syn::ExprMethodCall) {
        if self.is(&n.method) {
            let recv = self.recv_of(&n.receiver);
            self.push(
                Kind::Call,
                n.method.span().start().line,
                &format!(".{}()", self.name),
                recv,
            );
        }
        visit::visit_expr_method_call(self, n);
    }

    fn visit_macro(&mut self, n: &'ast syn::Macro) {
        // `println!` / `format!` / `vec!` / `assert!` jellegű makrók argumentumai kifejezések
        let parsed = syn::parse::Parser::parse2(
            Punctuated::<Expr, syn::Token![,]>::parse_terminated,
            n.tokens.clone(),
        );
        if let Ok(exprs) = parsed {
            for expr in &exprs {
                Visit::visit_expr(self, expr);
            }
        }
    }
}

/// A fájl érintései a névhez (`class`: `Típus.név` kérésnél a típus).
pub(super) fn scan(src: &str, name: &str, class: Option<&str>) -> Vec<Event> {
    let Ok(file) = syn::parse_file(src) else {
        return Vec::new();
    };
    let mut walk = Walk {
        name,
        class,
        impls: Vec::new(),
        funcs: Vec::new(),
        in_pat: 0,
        imported: false,
        handled: HashSet::new(),
        events: Vec::new(),
    };
    walk.visit_file(&file);
    walk.events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str, name: &str, class: Option<&str>) -> Vec<(Kind, u32)> {
        scan(src, name, class)
            .into_iter()
            .map(|e| (e.kind, e.line))
            .collect()
    }

    #[test]
    fn a_type_name_is_found_in_every_position() {
        let src = "use a::Shape;\nstruct Shape { w: u32 }\nimpl Shape {\n    fn new() -> Self { Shape { w: 1 } }\n}\nfn f(s: &Shape) -> Vec<Shape> { Shape::new(); vec![] }\n";
        let found = kinds(src, "Shape", None);
        for (kind, line) in [
            (Kind::Type, 1),
            (Kind::Def, 2),
            (Kind::Impl, 3),
            (Kind::New, 4),
            (Kind::Type, 6),
            (Kind::Static, 6),
        ] {
            assert!(
                found.contains(&(kind, line)),
                "{kind:?} L{line} in {found:?}"
            );
        }
    }

    #[test]
    fn a_field_is_split_into_write_and_read() {
        let src = "struct P { n: u32 }\nfn f(p: &mut P) {\n    p.n = 1;\n    let _ = p.n;\n    let q = P { n: 2 };\n    let P { n, .. } = q;\n}\n";
        let found = kinds(src, "n", Some("P"));
        for (kind, line) in [
            (Kind::Def, 1),
            (Kind::Write, 3),
            (Kind::Read, 4),
            (Kind::Write, 5),
            (Kind::Read, 6),
        ] {
            assert!(
                found.contains(&(kind, line)),
                "{kind:?} L{line} in {found:?}"
            );
        }
    }
}
