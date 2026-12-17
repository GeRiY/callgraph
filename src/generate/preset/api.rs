//! A preset `[api]` ága: Inertia-oldalak helyett a `bootstrap/app.php` `api:` bejegyzése (Laravel 11) és a JS / TS
//! kliens (`resources/js/composables/use<Ms>.ts|js`), a controller / route-ok / kérések a közös útvonalon (`plan`,
//! `php`). A kliens a Vue-generátor composable-emitterén (`ScriptEmitter::composable`) készül, hogy a formázás közös
//! (pontosvessző, aposztróf, TS / JS). Az ellenőrzés a terv szövegeiből számol: a kliens hívásai ↔ a route-tábla, a
//! `<M>Input` mezői ↔ a kérések szabály-kulcsai.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::page::field_type;
use super::plan::{Plan, Planned, ensure_new, read};
use super::spec::{Action, Client, Field, Names, Op, Spec};
use crate::generate::ast::TypeRef;
use crate::generate::edit::{join_lines, split_lines};
use crate::generate::error::GenResult;
use crate::generate::fs::Env;
use crate::generate::vue::model::{Member, TypeField, VParam};
use crate::generate::vue::{ProjectFacts, ScriptEmitter, composable_file};

const BOOTSTRAP: &str = "bootstrap/app.php";
const API_LINE: &str = "api: __DIR__.'/../routes/api.php',";

/// A `plan::build` által már ismert tények az `[api]` ághoz.
pub struct Inputs<'a> {
    /// A generált kérés-osztályok szövege.
    pub request_texts: &'a [(Action, String)],
    /// A route-fájl érvényes `(ige, URI)` párjai (az URI a fájlban áll, az `/api` nélkül).
    pub table: &'a [(String, String)],
    /// A `package.json` függőségei (`axios`?).
    pub npm: &'a BTreeSet<String>,
    pub facts: ProjectFacts,
}

/// A `[api]` fájljai a controller / kérések / route-ok után: `bootstrap/app.php`, a kliens, az ellenőrzések.
pub fn finish(
    env: Env<'_>,
    spec: &Spec,
    names: &Names,
    input: &Inputs<'_>,
    plan: &mut Plan,
) -> GenResult<()> {
    let (file, note) = bootstrap(env)?;
    plan.files.extend(file);
    plan.notes.extend(note);

    let ts = match spec.options.client {
        Some(Client::None) => return Ok(()),
        Some(Client::Ts) => true,
        Some(Client::Js) => false,
        None => input.facts.ts || env.fs.exists(&env.root.join("tsconfig.json")),
    };
    let ops = spec.ops();
    let rel = format!(
        "resources/js/composables/use{}.{}",
        names.pages,
        if ts { "ts" } else { "js" }
    );
    ensure_new(env, &rel)?;
    let payload: Vec<TypeField> = if ops.contains(&Op::Store) || ops.contains(&Op::Update) {
        spec.form_fields().iter().map(input_field).collect()
    } else {
        Vec::new()
    };
    let text = client_file(
        spec,
        names,
        &ops,
        &payload,
        ts,
        input.facts.semi,
        input.npm.contains("axios"),
    );
    plan.checks.extend(checks(names, input, &text, &payload));
    plan.files.push(Planned::new_file(rel, text));
    Ok(())
}

/// A `bootstrap/app.php` `->withRouting(`-hívásába az `api:` bejegyzés (Laravel 11): kikommentezett sor visszaállítása,
/// különben új sor a `web:` után. Ha már van, vagy nincs `bootstrap/app.php` (Laravel ≤ 10), nem ír fájlt.
fn bootstrap(env: Env<'_>) -> GenResult<(Option<Planned>, Option<String>)> {
    if !env.fs.exists(&env.root.join(BOOTSTRAP)) {
        return Ok((
            None,
            Some(
                crate::t!(
                    "note: no bootstrap/app.php (Laravel ≤ 10) — register routes/api.php in RouteServiceProvider",
                    "megjegyzés: nincs bootstrap/app.php (Laravel ≤ 10) — a routes/api.php-t a RouteServiceProvider-ben kösd be"
                )
                .to_owned(),
            ),
        ));
    }
    let text = read(env, BOOTSTRAP)?;
    let (mut lines, eol) = split_lines(&text);
    let call = "->withRouting(";
    let Some(open) = lines.iter().position(|l| l.contains(call)) else {
        return Ok((
            None,
            Some(
                crate::t!(
                    "note: no ->withRouting( in bootstrap/app.php — add `api: __DIR__.'/../routes/api.php'` by hand",
                    "megjegyzés: nincs ->withRouting( a bootstrap/app.php-ban — az `api: __DIR__.'/../routes/api.php'`-t add hozzá kézzel"
                )
                .to_owned(),
            ),
        ));
    };
    let shown: Vec<String> = if lines[open].trim_end().ends_with('(') {
        let end = lines[open + 1..]
            .iter()
            .position(|l| l.trim_start().starts_with(')'))
            .map_or(lines.len(), |i| open + 1 + i);
        let (mut active, mut commented, mut web) = (false, None, None);
        for (i, line) in lines.iter().enumerate().take(end).skip(open + 1) {
            let t = line.trim_start();
            if t.starts_with("api:") {
                active = true;
            } else if t
                .strip_prefix("//")
                .is_some_and(|r| r.trim_start().starts_with("api:"))
            {
                commented.get_or_insert(i);
            } else if t.starts_with("web:") {
                web = Some(i);
            }
        }
        if active {
            return Ok((None, None));
        }
        if let Some(i) = commented {
            let old = lines[i].clone();
            let indent = &old[..old.len() - old.trim_start().len()];
            let rest = old.trim_start().trim_start_matches("//").trim_start();
            lines[i] = format!("{indent}{rest}");
            vec![lines[i].clone()]
        } else {
            let indent = lines
                .get(open + 1)
                .filter(|l| !l.trim().is_empty())
                .map_or_else(
                    || {
                        format!(
                            "{}    ",
                            &lines[open][..lines[open].len() - lines[open].trim_start().len()]
                        )
                    },
                    |l| l[..l.len() - l.trim_start().len()].to_owned(),
                );
            let new = format!("{indent}{API_LINE}");
            lines.insert(web.map_or(open + 1, |i| i + 1), new.clone());
            vec![new]
        }
    } else {
        if lines[open].contains("api:") {
            return Ok((None, None));
        }
        let at = lines[open].find(call).unwrap_or(0) + call.len();
        lines[open].insert_str(at, &format!("{API_LINE} "));
        vec![lines[open].clone()]
    };
    Ok((
        Some(Planned {
            rel: BOOTSTRAP.to_owned(),
            text: join_lines(&lines, eol),
            shown,
            summary: crate::tf!(
                "{}: api routes enabled (routes/api.php)",
                "{}: az api route-ok bekapcsolva (routes/api.php)",
                BOOTSTRAP
            ),
        }),
        None,
    ))
}

/// Az `<M>Input` egy mezője: a típus, `?`, ha nem kötelező (a `null` helyett: a payloadból egyszerűen kimarad).
fn input_field(field: &Field) -> TypeField {
    let ty = match field_type(field) {
        TypeRef::Opt(inner) => *inner,
        other => other,
    };
    TypeField {
        name: field.name.clone(),
        optional: field.optional,
        ty,
    }
}

fn param(name: &str, ty: TypeRef) -> VParam {
    VParam {
        name: name.to_owned(),
        ty: Some(ty),
        default: None,
        optional: false,
        rest: false,
    }
}

fn function(name: &str, params: Vec<VParam>, ret: TypeRef, body: &str, end: &str) -> Member {
    Member::Func {
        name: name.to_owned(),
        params,
        ret: Some(ret),
        body: Some(body.replace('~', end)),
        is_async: true,
    }
}

/// A közös `request(...)` segéd (a `loading` / `errors` kezelése, 422 → `errors`, `null`): axios-szal vagy `fetch`-csel.
fn request_helper(ts: bool, axios: bool, end: &str) -> String {
    let (params, ret, catch) = if ts {
        (
            "method: 'GET' | 'POST' | 'PUT' | 'DELETE', url: string, payload?: unknown",
            ": Promise<any>",
            "catch (e: any)",
        )
    } else {
        ("method, url, payload", "", "catch (e)")
    };
    let mut t = format!("async function request({params}){ret} {{\n");
    t.push_str("  loading.value = true~\n  errors.value = {}~\n  try {\n");
    if axios {
        t.push_str("    const response = await axios({ method, url, data: payload })~\n");
        t.push_str("    return response.data === '' ? true : response.data~\n");
        t.push_str(&format!("  }} {catch} {{\n"));
        t.push_str("    if (e.response?.status === 422) {\n");
        t.push_str(
            "      errors.value = e.response.data?.errors ?? {}~\n      return null~\n    }\n",
        );
        t.push_str("    throw e~\n");
    } else {
        t.push_str("    const response = await fetch(url, {\n      method,\n      headers: {\n");
        t.push_str(
            "        'Accept': 'application/json',\n        'Content-Type': 'application/json',\n",
        );
        t.push_str("        'X-Requested-With': 'XMLHttpRequest',\n      },\n");
        t.push_str(
            "      body: payload === undefined ? undefined : JSON.stringify(payload),\n    })~\n",
        );
        t.push_str("    if (response.status === 422) {\n");
        t.push_str("      errors.value = (await response.json()).errors ?? {}~\n      return null~\n    }\n");
        t.push_str(
            "    if (!response.ok) {\n      throw new Error(`HTTP ${response.status}`)~\n    }\n",
        );
        t.push_str("    return response.status === 204 ? true : await response.json()~\n");
    }
    t.push_str("  } finally {\n    loading.value = false~\n  }\n}");
    t.replace('~', end)
}

/// A teljes composable-fájl.
fn client_file(
    spec: &Spec,
    names: &Names,
    ops: &[Op],
    payload: &[TypeField],
    ts: bool,
    semi: bool,
    axios: bool,
) -> String {
    let end = if semi { ";" } else { "" };
    let m = names.model.as_str();
    let named = |n: &str| TypeRef::Named(n.to_owned());
    let input = format!("{m}Input");

    let mut entity = vec![TypeField {
        name: "id".to_owned(),
        optional: false,
        ty: TypeRef::Int,
    }];
    entity.extend(
        spec.display_fields(Action::Index)
            .iter()
            .map(|f| TypeField {
                name: f.name.clone(),
                optional: false,
                ty: field_type(f),
            }),
    );
    for stamp in ["created_at", "updated_at"] {
        entity.push(TypeField {
            name: stamp.to_owned(),
            optional: true,
            ty: TypeRef::Str,
        });
    }
    let mut members = vec![Member::Type {
        name: m.to_owned(),
        fields: entity,
    }];
    if !payload.is_empty() {
        members.push(Member::Type {
            name: input.clone(),
            fields: payload.to_vec(),
        });
    }
    let reference = |name: &str, ty: TypeRef, init: &str| Member::Ref {
        name: name.to_owned(),
        ty: Some(ty),
        init: Some(init.to_owned()),
    };
    members.push(reference("items", TypeRef::List(Box::new(named(m))), "[]"));
    members.push(reference("item", TypeRef::Opt(Box::new(named(m))), "null"));
    members.push(reference("loading", TypeRef::Bool, "false"));
    members.push(reference(
        "errors",
        TypeRef::Map(
            Box::new(TypeRef::Str),
            Box::new(TypeRef::List(Box::new(TypeRef::Str))),
        ),
        "{}",
    ));
    members.push(Member::Raw(request_helper(ts, axios, end)));

    let list = names.full_uri(Op::Index);
    let one = |verb: &str, op: Op| {
        let uri = names.full_uri(op);
        let url = uri.replace(&format!("{{{}}}", names.var), "${id}");
        format!("request('{verb}', `{url}`")
    };
    let model_opt = TypeRef::Opt(Box::new(named(m)));
    if ops.contains(&Op::Index) {
        members.push(function(
            "load",
            Vec::new(),
            TypeRef::Opt(Box::new(TypeRef::List(Box::new(named(m))))),
            &format!(
                "const data = await request('GET', '{list}')~\nif (data === null) return null~\nitems.value = data.data ?? data~\nreturn items.value~"
            ),
            end,
        ));
    }
    if ops.contains(&Op::Show) {
        members.push(function(
            "get",
            vec![param("id", TypeRef::Int)],
            model_opt.clone(),
            &format!(
                "const data = await {})~\nitem.value = data~\nreturn data~",
                one("GET", Op::Show)
            ),
            end,
        ));
    }
    if ops.contains(&Op::Store) {
        members.push(function(
            "create",
            vec![param("payload", named(&input))],
            model_opt.clone(),
            &format!("return await request('POST', '{list}', payload)~"),
            end,
        ));
    }
    if ops.contains(&Op::Update) {
        members.push(function(
            "update",
            vec![param("id", TypeRef::Int), param("payload", named(&input))],
            model_opt,
            &format!("return await {}, payload)~", one("PUT", Op::Update)),
            end,
        ));
    }
    if ops.contains(&Op::Destroy) {
        members.push(function(
            "remove",
            vec![param("id", TypeRef::Int)],
            TypeRef::Bool,
            &format!("return (await {})) !== null~", one("DELETE", Op::Destroy)),
            end,
        ));
    }

    let mut imports = vec![format!("import {{ ref }} from 'vue'{end}")];
    if axios {
        imports.push(format!("import axios from 'axios'{end}"));
    }
    let emitter = ScriptEmitter { ts, semi };
    composable_file(
        &imports,
        &emitter.composable(&format!("use{}", names.pages), &members),
    )
}

/// `{contact}` / `${id}` → `{}`: a paraméter-nevek nem számítanak az URL-összevetésnél.
fn normalize(uri: &str) -> String {
    static PARAM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\$?\{[^}]*\}").expect("valid regex"));
    PARAM.replace_all(uri, "{}").into_owned()
}

/// A kérés szabály-kulcsai (a `rules()` törzsében a `'név' =>` sorok).
fn rule_keys(text: &str) -> BTreeSet<String> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*'(\w+)'\s*=>").expect("valid regex"));
    let body = text
        .split_once("function rules")
        .map_or("", |(_, rest)| rest);
    let body = body
        .split_once("function attributes")
        .map_or(body, |(a, _)| a);
    KEY.captures_iter(body).map(|c| c[1].to_owned()).collect()
}

/// `✓ client ↔ routes (N calls)` és `✓ payload ↔ rules (N fields)`, vagy a talált hibák.
fn checks(names: &Names, input: &Inputs<'_>, client: &str, payload: &[TypeField]) -> Vec<String> {
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"request\('(GET|POST|PUT|DELETE)',\s*['`]([^'`]+)['`]"#).expect("valid regex")
    });
    let mut out = Vec::new();
    let calls: Vec<(String, String)> = CALL
        .captures_iter(client)
        .map(|c| (c[1].to_owned(), normalize(&c[2])))
        .collect();
    let lost: Vec<String> = calls
        .iter()
        .filter(|(verb, uri)| {
            !input.table.iter().any(|(v, u)| {
                normalize(&format!("{}{u}", names.api_prefix)) == *uri
                    && (v == "ANY" || v.split('|').any(|x| x.eq_ignore_ascii_case(verb)))
            })
        })
        .map(|(verb, uri)| format!("{verb} {uri}"))
        .collect();
    if lost.is_empty() {
        out.push(crate::tf!(
            "✓ client ↔ routes ({} calls)",
            "✓ client ↔ routes ({} hívás)",
            calls.len()
        ));
    } else {
        out.push(crate::tf!(
            "✗ client calls without a route: {}",
            "✗ route nélküli kliens-hívások: {}",
            lost.join(", ")
        ));
    }
    if !payload.is_empty() {
        let keys: BTreeSet<String> = input
            .request_texts
            .iter()
            .flat_map(|(_, text)| rule_keys(text))
            .collect();
        let fields: BTreeSet<String> = payload.iter().map(|f| f.name.clone()).collect();
        let unvalidated: Vec<&str> = fields.difference(&keys).map(String::as_str).collect();
        let unsent: Vec<&str> = keys.difference(&fields).map(String::as_str).collect();
        if unvalidated.is_empty() && unsent.is_empty() {
            out.push(crate::tf!(
                "✓ payload ↔ rules ({} fields)",
                "✓ payload ↔ rules ({} mező)",
                fields.len()
            ));
        }
        if !unvalidated.is_empty() {
            out.push(crate::tf!(
                "✗ payload fields without a rule: {}",
                "✗ szabály nélküli payload-mezők: {}",
                unvalidated.join(", ")
            ));
        }
        if !unsent.is_empty() {
            out.push(crate::tf!(
                "✗ rules without a payload field: {}",
                "✗ payload-mező nélküli szabályok: {}",
                unsent.join(", ")
            ));
        }
    }
    out
}
