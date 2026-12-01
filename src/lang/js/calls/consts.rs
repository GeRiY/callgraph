//! Modul-szintű konstansok olvasása (`const_fetch`, mint a PHP osztály-konstans és a Rust `const`): a fájl saját
//! top-level konstansai (UPPER_SNAKE vagy literál-szerű `const`) és a névvel importált nevek. A hely-árnyékolás
//! (paraméter, helyi deklaráció) a függvényenként összegyűjtött helyi nevekkel dől el.

use std::collections::HashSet;

use oxc_ast::ast::{
    ArrowFunctionExpression, BindingIdentifier, BindingPattern, Declaration, Function,
    FunctionType, Program, Statement, VariableDeclarationKind,
};
use oxc_ast_visit::Visit;
use oxc_syntax::scope::ScopeFlags;

use crate::lang::js::constants::is_constant_decl;
use crate::lang::js::imports::ImportBinding;

/// `UPPER_SNAKE` név (legalább két karakter): a konstans-konvenció, mint a `constants` passzban.
pub(super) fn is_const_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && name.len() > 1
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A fájl top-level konstansai (az `export const` is): az `UPPER_SNAKE` nevű és a literál-szerű értékű `const`
/// (`const config = { timeout: 5 }`) — a közös szabály a `constants` passzal (`is_constant_decl`). A függvény-érték
/// (`const F = () => …`) és a metódusos objektum-literál (`const API = { get() {} }`) nem az: azok hívhatók.
pub(super) fn own_consts(program: &Program<'_>) -> HashSet<String> {
    let mut found = HashSet::new();
    for stmt in &program.body {
        let decl = match stmt {
            Statement::ExportDeclaration(e) => Some(&e.declaration),
            other => other.as_declaration(),
        };
        let Some(Declaration::VariableDeclaration(v)) = decl else {
            continue;
        };
        if v.kind != VariableDeclarationKind::Const {
            continue;
        }
        for d in &v.declarations {
            let BindingPattern::BindingIdentifier(id) = &d.id else {
                continue;
            };
            if is_constant_decl(id.name.as_str(), d.init.as_ref(), true) {
                found.insert(id.name.to_string());
            }
        }
    }
    found
}

/// A névvel importált (`import { LIMIT } from './a'`, `as` átnevezéssel is) helyi név: nem default, nem névtér,
/// nem csomag. A nem `UPPER_SNAKE` név csak akkor olvasás, ha a fájlban sehol nincs hívva (lásd `Walker::run`).
pub(super) fn is_imported_const(b: &ImportBinding) -> bool {
    let imported = b.resolved.rsplit("::").next().unwrap_or_default();
    b.package.is_none() && b.import_value.ends_with(&format!("::{imported}"))
}

/// A függvény helyi nevei: a paraméterek és a törzs minden deklarációja (a beágyazott blokkokban is; a beágyazott
/// függvénybe nem lép be, annak a saját nevei vannak). Szándékosan durva: egy blokkban deklarált név az egész
/// függvényben árnyékol (kevesebb téves találat, a ritka blokk-árnyékolás előtti olvasás kimarad).
#[derive(Default)]
struct Declared(HashSet<String>);

impl<'a> Visit<'a> for Declared {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.0.insert(it.name.to_string());
    }

    fn visit_function(&mut self, it: &Function<'a>, _flags: ScopeFlags) {
        if it.r#type == FunctionType::FunctionDeclaration
            && let Some(id) = &it.id
        {
            self.0.insert(id.name.to_string());
        }
    }

    fn visit_arrow_function_expression(&mut self, _it: &ArrowFunctionExpression<'a>) {}
}

pub(super) fn function_locals(f: &Function<'_>) -> HashSet<String> {
    let mut declared = Declared::default();
    declared.visit_formal_parameters(&f.params);
    if let Some(body) = &f.body {
        declared.visit_function_body(body);
    }
    declared.0
}

pub(super) fn arrow_locals(a: &ArrowFunctionExpression<'_>) -> HashSet<String> {
    let mut declared = Declared::default();
    declared.visit_formal_parameters(&a.params);
    declared.visit_arrow_function_body(&a.body);
    declared.0
}
