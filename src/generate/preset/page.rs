//! A preset Inertia / Vue oldalai (`Create`, `Edit`, `Index`, `Show`): a `vue::model::Program` (script-tagok és
//! template-elemek) a Vue-generátor SFC-útján épül fel — `ScriptEmitter`, template-emitter, `SfcBuilder` —, a
//! projekt stílusában (TS / JS, pontosvessző, behúzás), a projekt meglévő komponenseivel (`InputLabel`, `TextInput`,
//! `InputError`, `PrimaryButton`, az `AuthenticatedLayout`), és sima HTML-lel, ahol nincs ilyen komponens.
//! Az ellenőrzést (oxc / tag-egyensúly) a hívó végzi.

use std::cell::RefCell;
use std::collections::BTreeSet;

use super::spec::{Field, FieldType, Names, Op, humanize, humanize_model};
use crate::generate::ast::TypeRef;
use crate::generate::error::GenResult;
use crate::generate::vue::model::{
    Attr, Element, FormField, Import, Kind as ProgramKind, Member, Program, Prop, Script,
    TypeField, VParam,
};
use crate::generate::vue::types::object_ts;
use crate::generate::vue::{CodeStyle, ProjectFacts, VueGenerator};

const INPUT_CLASS: &str = "mt-1 block w-full rounded-md border-gray-300 shadow-sm focus:border-indigo-500 focus:ring-indigo-500";
const BUTTON_CLASS: &str =
    "rounded-md bg-gray-800 px-4 py-2 text-xs font-semibold uppercase tracking-widest text-white";

/// Az oldal fajtája.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Create,
    Edit,
    Index,
    Show,
}

impl Kind {
    /// A fájlnév (`Create` → `Create.vue`).
    pub fn file_stem(self) -> &'static str {
        match self {
            Self::Create => "Create",
            Self::Edit => "Edit",
            Self::Index => "Index",
            Self::Show => "Show",
        }
    }
}

/// Egy űrlap-komponens a projektből.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comp {
    pub name: String,
    /// Az import-út (`@/Components/TextInput.vue`).
    pub path: String,
    /// Az a prop, amelyen a szöveget / a hibát kapja (címke: `value` / `label`, `None` = slot; hiba: `message`).
    pub prop: Option<String>,
    /// Burkoló (`field`): van-e `id` propja (a mező azonosítóját kapja).
    pub id: bool,
}

/// A projektben talált komponensek: `(név, import-út)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parts {
    pub layout: Option<(String, String)>,
    /// Címke + hiba + slot burkoló: ha van, ez váltja a külön címkét és hibát (`prop`: a hiba prop-ja).
    pub field: Option<Comp>,
    pub label: Option<Comp>,
    pub input: Option<Comp>,
    pub textarea: Option<Comp>,
    pub checkbox: Option<Comp>,
    pub error: Option<Comp>,
    pub button: Option<Comp>,
    /// Fordít-e a projekt (`$t()`): a feliratok kulcsként íródnak, a kulcsokat a hívó jegyzetben sorolja fel.
    pub i18n: bool,
    /// Van-e Ziggy (`tightenco/ziggy` / `ziggy-js`): `route('név')`; különben sima URL-ek (`'/fees'`).
    pub ziggy: bool,
    /// Inertia + React projekt: `.tsx` / `.jsx` oldalak (`useForm` az `@inertiajs/react`-ból), JSX.
    pub react: bool,
    /// React: a fordító hook `(név, forrás)`, pl. `("useTranslation", "react-i18next")`; a `t` függvényt adja.
    pub i18n_hook: Option<(String, String)>,
    /// React: a névvel (`import { TextInput }`) exportált komponensek nevei (a többi `default` import).
    pub named: BTreeSet<String>,
    /// React: a layout `header` propot fogad (a cím ide kerül, mint a Vue `#header` slot).
    pub layout_header: bool,
}

/// Egy oldal bemenete.
pub struct Page<'a> {
    pub kind: Kind,
    pub names: &'a Names,
    pub fields: &'a [Field],
    pub facts: ProjectFacts,
    pub parts: &'a Parts,
    /// A tudott route-nevek (a linkekhez: csak létező route-ra linkelünk).
    pub routes: &'a BTreeSet<String>,
    /// A használt fordítási kulcsok (teljes alakban, `fees.save`): a `render` közben gyűlnek.
    pub used: RefCell<BTreeSet<String>>,
}

fn is_textlike(ty: FieldType) -> bool {
    matches!(
        ty,
        FieldType::Str | FieldType::Email | FieldType::Date | FieldType::DateTime
    )
}

/// A mező `useForm` alapértéke (JS-kifejezés): a `bool` `false`, a szám `null` (TS-ben típus-állítással), a többi `''`.
fn default_value(field: &Field, ts: bool) -> String {
    match field.ty {
        FieldType::Bool => "false".to_owned(),
        FieldType::Int | FieldType::Float => {
            if ts {
                "null as number | null".to_owned()
            } else {
                "null".to_owned()
            }
        }
        _ => "''".to_owned(),
    }
}

/// A mező nyelvfüggetlen típusa (az opcionális `opt<…>`): a TS-típust a közös `vue::types::ts_type` adja.
pub(super) fn field_type(field: &Field) -> TypeRef {
    let base = match field.ty {
        FieldType::Int => TypeRef::Int,
        FieldType::Float => TypeRef::Float,
        FieldType::Bool => TypeRef::Bool,
        _ => TypeRef::Str,
    };
    if field.optional {
        TypeRef::Opt(Box::new(base))
    } else {
        base
    }
}

/// Template-elem építő: `el("div").attr("class", "x").text("…")`.
trait Build: Sized {
    fn attr(self, name: &str, value: impl Into<String>) -> Self;
    fn flag(self, name: &str) -> Self;
    fn text(self, text: impl Into<String>) -> Self;
    fn kid(self, child: Element) -> Self;
    fn kids(self, children: Vec<Element>) -> Self;
}

fn el(tag: &str) -> Element {
    Element {
        tag: tag.to_owned(),
        id: None,
        classes: Vec::new(),
        attrs: Vec::new(),
        text: None,
        children: Vec::new(),
    }
}

impl Build for Element {
    fn attr(mut self, name: &str, value: impl Into<String>) -> Self {
        self.attrs.push(Attr {
            name: name.to_owned(),
            value: Some(value.into()),
        });
        self
    }

    fn flag(mut self, name: &str) -> Self {
        self.attrs.push(Attr {
            name: name.to_owned(),
            value: None,
        });
        self
    }

    fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    fn kid(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    fn kids(mut self, children: Vec<Element>) -> Self {
        self.children.extend(children);
        self
    }
}

impl Page<'_> {
    fn semi(&self) -> &'static str {
        if self.facts.semi { ";" } else { "" }
    }

    /// A fordító függvény neve a kifejezésben: Vue `$t`, React `t`.
    fn tr(&self) -> &'static str {
        if self.parts.react { "t" } else { "$t" }
    }

    /// Az Inertia csomag: `@inertiajs/vue3` / `@inertiajs/react`.
    fn inertia_source(&self) -> &'static str {
        if self.parts.react {
            "@inertiajs/react"
        } else {
            "@inertiajs/vue3"
        }
    }

    /// A bejövő prop elérése a script-ben: Vue `props.fee`, React `fee` (destrukturált).
    fn prop_path(&self, var: &str) -> String {
        if self.parts.react {
            var.to_owned()
        } else {
            format!("props.{var}")
        }
    }

    /// A mező kétirányú kötése: Vue `v-model`, React `value` + `onChange` (kontrollált elem).
    fn model(&self, element: Element, field: &Field) -> Element {
        let name = &field.name;
        if !self.parts.react {
            return element.attr("v-model", format!("form.{name}"));
        }
        let (read, write) = match field.ty {
            FieldType::Bool => (format!("form.data.{name}"), "e.target.checked".to_owned()),
            FieldType::Int | FieldType::Float => (
                format!("form.data.{name} ?? ''"),
                "e.target.value === '' ? null : Number(e.target.value)".to_owned(),
            ),
            _ => (format!("form.data.{name}"), "e.target.value".to_owned()),
        };
        let bound = if field.ty == FieldType::Bool {
            "checked"
        } else {
            "value"
        };
        element
            .attr(&format!(":{bound}"), read)
            .attr("@change", format!("(e) => form.setData('{name}', {write})"))
    }

    /// A fordítási kulcs teljes alakja (`fees.save`); a használtak közé kerül.
    fn key(&self, key: &str) -> String {
        let full = format!("{}.{key}", self.names.vars);
        self.used.borrow_mut().insert(full.clone());
        full
    }

    /// Elem-szöveg: fordításkor `{{ $t('kulcs') }}`, különben a felirat.
    fn text_of(&self, key: &str, literal: impl Into<String>) -> String {
        if self.parts.i18n {
            format!("{{{{ {}('{}') }}}}", self.tr(), self.key(key))
        } else {
            literal.into()
        }
    }

    /// Attribútum: fordításkor `:név="$t('kulcs')"`, különben `név="felirat"`.
    fn bind(&self, element: Element, name: &str, key: &str, literal: impl Into<String>) -> Element {
        if self.parts.i18n {
            element.attr(
                &format!(":{name}"),
                format!("{}('{}')", self.tr(), self.key(key)),
            )
        } else {
            element.attr(name, literal)
        }
    }

    /// Az oldal-cím kulcsa.
    fn title_key(&self) -> &'static str {
        match self.kind {
            Kind::Create => "create_title",
            Kind::Edit => "edit_title",
            Kind::Index => "index_title",
            Kind::Show => "show_title",
        }
    }

    fn title(&self) -> String {
        let model = humanize_model(&self.names.model);
        match self.kind {
            Kind::Create => format!("Create {model}"),
            Kind::Edit => format!("Edit {model}"),
            Kind::Index => humanize_model(&self.names.pages),
            Kind::Show => model,
        }
    }

    fn known(&self, op: Op) -> Option<String> {
        let name = self.names.route_name(op);
        self.routes.contains(&name).then_some(name)
    }

    /// A művelet címe JS-kifejezésként: Ziggy-vel `route('fees.edit', id)`, nélküle `` `/fees/${id}/edit` ``.
    fn href(&self, op: Op, id: Option<&str>) -> String {
        let name = self.names.route_name(op);
        if self.parts.ziggy {
            return match id {
                Some(id) => format!("route('{name}', {id})"),
                None => format!("route('{name}')"),
            };
        }
        let uri = self.names.route_uri(op);
        match id {
            Some(id) => {
                let param = format!("{{{}}}", self.names.var);
                format!("`{}`", uri.replace(&param, &format!("${{{id}}}")))
            }
            None => format!("'{uri}'"),
        }
    }

    fn is_form(&self) -> bool {
        matches!(self.kind, Kind::Create | Kind::Edit)
    }

    // ---- script -----------------------------------------------------------------------------------------------

    /// A használt komponensek `(név, út)` párjai, névsorban.
    fn components(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        if let Some(layout) = &self.parts.layout {
            out.push(layout.clone());
        }
        if self.is_form() {
            let any = |ty: FieldType| self.fields.iter().any(|f| f.ty == ty);
            let non_bool = self.fields.iter().any(|f| f.ty != FieldType::Bool);
            let wrapped = self.parts.field.is_some();
            let pairs = [
                (&self.parts.field, non_bool),
                (&self.parts.error, !wrapped || any(FieldType::Bool)),
                (&self.parts.label, non_bool && !wrapped),
                (&self.parts.textarea, any(FieldType::Text)),
                (&self.parts.checkbox, any(FieldType::Bool)),
                (&self.parts.button, true),
                (
                    &self.parts.input,
                    self.fields.iter().any(|f| is_textlike(f.ty)),
                ),
            ];
            for (comp, used) in pairs {
                if let (Some(comp), true) = (comp, used) {
                    out.push((comp.name.clone(), comp.path.clone()));
                }
            }
        }
        out.sort();
        out
    }

    /// Az Inertia névvel importált tagjai: `Head`, a form-oldalon a `useForm` (a `form` tag igényli, az emitter
    /// adja hozzá), az index-oldalon a `Link` és a `router`.
    fn inertia_names(&self) -> Vec<String> {
        let mut names = vec!["Head"];
        if self.kind == Kind::Index {
            if self.row_links() {
                names.push("Link");
            }
            if self.known(Op::Destroy).is_some() {
                names.push("router");
            }
        }
        names.into_iter().map(str::to_owned).collect()
    }

    /// Kell-e a `Link` az index-oldalon (új / szerkesztés / megnézés link).
    fn row_links(&self) -> bool {
        self.known(Op::Create).is_some()
            || self.known(Op::Edit).is_some()
            || self.known(Op::Show).is_some()
    }

    fn script(&self) -> Script {
        let mut members = match self.kind {
            Kind::Create => vec![
                self.form_member(None),
                self.submit_member("post", Op::Store, None),
            ],
            Kind::Edit => {
                let id = format!("{}.id", self.prop_path(&self.names.var));
                vec![
                    self.props_member(),
                    self.form_member(Some(self.names.var.as_str())),
                    self.submit_member("put", Op::Update, Some(id.as_str())),
                ]
            }
            Kind::Index => {
                let mut members = vec![self.props_member()];
                if self.known(Op::Destroy).is_some() {
                    members.push(self.destroy_member());
                }
                members
            }
            Kind::Show => vec![self.props_member()],
        };
        if self.parts.react
            && let Some((hook, _)) = &self.parts.i18n_hook
        {
            let line = format!("const {{ t }} = {hook}(){}", self.semi());
            members.insert(0, Member::Raw(line));
        }
        let mut imports: Vec<Import> = self
            .components()
            .into_iter()
            .map(|(name, source)| {
                if self.parts.named.contains(&name) {
                    Import {
                        source,
                        default: None,
                        named: vec![name],
                    }
                } else {
                    Import {
                        source,
                        default: Some(name),
                        named: Vec::new(),
                    }
                }
            })
            .collect();
        imports.push(Import {
            source: self.inertia_source().to_owned(),
            default: None,
            named: self.inertia_names(),
        });
        if self.parts.react {
            if let Some((hook, source)) = &self.parts.i18n_hook {
                imports.push(Import {
                    source: source.clone(),
                    default: None,
                    named: vec![hook.clone()],
                });
            }
            if self.is_form() && self.facts.ts {
                imports.push(Import {
                    source: "react".to_owned(),
                    default: None,
                    named: vec!["type FormEvent".to_owned()],
                });
            }
        }
        Script {
            members,
            imports,
            guess: Vec::new(),
        }
    }

    /// `const form = useForm({ … })`; `prop`: az Edit-nél a prop neve, ahonnan az értékek jönnek.
    fn form_member(&self, prop: Option<&str>) -> Member {
        let fields = self
            .fields
            .iter()
            .map(|field| FormField {
                name: field.name.clone(),
                ty: None,
                default: Some(match prop {
                    Some(var) => format!("{}.{}", self.prop_path(var), field.name),
                    None => default_value(field, self.facts.ts),
                }),
            })
            .collect();
        Member::Form {
            name: "form".to_owned(),
            fields,
        }
    }

    fn func(name: &str, params: Vec<VParam>, body: String) -> Member {
        Member::Func {
            name: name.to_owned(),
            params,
            ret: None,
            body: Some(body),
            is_async: false,
        }
    }

    fn submit_member(&self, verb: &str, op: Op, id: Option<&str>) -> Member {
        let call = format!("form.{verb}({}){}", self.href(op, id), self.semi());
        if !self.parts.react {
            return Self::func("submit", Vec::new(), call);
        }
        // a React `<form onSubmit>` az eseményt kapja: a böngésző alapértelmezett küldését le kell tiltani
        let body = format!("e.preventDefault(){}\n{call}", self.semi());
        let event = VParam {
            name: "e".to_owned(),
            ty: Some(TypeRef::Named("FormEvent".to_owned())),
            default: None,
            optional: false,
            rest: false,
        };
        Self::func("submit", vec![event], body)
    }

    fn destroy_member(&self) -> Member {
        let e = self.semi();
        // fordításkor a megerősítő szöveget a template adja át (a `$t` a script-ben nem érhető el)
        let ask = if self.parts.i18n {
            "message"
        } else {
            "'Delete this item?'"
        };
        let body = format!(
            "if (confirm({ask})) {{\n  router.delete({}){e}\n}}",
            self.href(Op::Destroy, Some("id"))
        );
        let param = |name: &str, ty: TypeRef| VParam {
            name: name.to_owned(),
            ty: Some(ty),
            default: None,
            optional: false,
            rest: false,
        };
        let mut params = vec![param("id", TypeRef::Int)];
        if self.parts.i18n {
            params.push(param("message", TypeRef::Str));
        }
        Self::func("destroy", params, body)
    }

    /// A TS-objektumtípus (`{ id: number; name: string }`): `id` + a mezők, a típusok a közös `ts_type`-pal.
    fn row_type(&self) -> String {
        let mut fields = vec![TypeField {
            name: "id".to_owned(),
            optional: false,
            ty: TypeRef::Int,
        }];
        fields.extend(self.fields.iter().map(|f| TypeField {
            name: f.name.clone(),
            optional: false,
            ty: field_type(f),
        }));
        object_ts(&fields, "; ")
    }

    /// A `defineProps`: Edit / Show: az `item` objektum; Index: a lapozott lista (`{ data: item[] }`).
    fn props_member(&self) -> Member {
        let row = self.row_type();
        let (name, ty) = if matches!(self.kind, Kind::Edit | Kind::Show) {
            (self.names.var.clone(), row)
        } else {
            (self.names.vars.clone(), format!("{{ data: {row}[] }}"))
        };
        Member::Props(vec![Prop {
            name,
            ty: Some(TypeRef::Named(ty)),
            required: true,
            default: None,
        }])
    }

    // ---- template ---------------------------------------------------------------------------------------------

    fn label_el(&self, field: &Field) -> Element {
        let (name, text) = (&field.name, humanize(&field.name));
        let key = format!("fields.{name}");
        match &self.parts.label {
            Some(comp) => {
                let label = el(&comp.name).attr("for", name);
                match &comp.prop {
                    Some(prop) => self.bind(label, prop, &key, text),
                    None => label.text(self.text_of(&key, text)),
                }
            }
            None => el("label")
                .attr("for", name)
                .attr("class", "block text-sm font-medium text-gray-700")
                .text(self.text_of(&key, text)),
        }
    }

    fn error_el(&self, field: &Field) -> Element {
        let name = &field.name;
        if let Some(comp) = &self.parts.error {
            let prop = comp.prop.as_deref().unwrap_or("message");
            el(&comp.name)
                .attr("class", "mt-2")
                .attr(&format!(":{prop}"), format!("form.errors.{name}"))
        } else {
            el("p")
                .attr("v-if", format!("form.errors.{name}"))
                .attr("class", "mt-2 text-sm text-red-600")
                .text(format!("{{{{ form.errors.{name} }}}}"))
        }
    }

    /// Egy mező blokkja: címke, beviteli elem, hibaüzenet.
    fn field_block(&self, field: &Field) -> Element {
        let name = &field.name;
        let required = !(field.optional || field.ty == FieldType::Bool);
        let mark = |element: Element| {
            if required {
                element.flag("required")
            } else {
                element
            }
        };
        let block = el("div");
        if field.ty == FieldType::Bool {
            let check = match &self.parts.checkbox {
                Some(comp) => el(&comp.name).attr("id", name),
                None => el("input").attr("id", name).attr("type", "checkbox").attr(
                    "class",
                    "rounded border-gray-300 text-indigo-600 shadow-sm focus:ring-indigo-500",
                ),
            };
            return block
                .kid(
                    el("label")
                        .attr("class", "flex items-center gap-2 text-sm text-gray-700")
                        .kid(self.model(check, field))
                        .kid(
                            el("span")
                                .text(self.text_of(&format!("fields.{name}"), humanize(name))),
                        ),
                )
                .kid(self.error_el(field));
        }
        let control = match field.ty {
            FieldType::Text => {
                let (tag, class) = match &self.parts.textarea {
                    Some(comp) => (comp.name.as_str(), "mt-1 block w-full"),
                    None => ("textarea", INPUT_CLASS),
                };
                let textarea = el(tag)
                    .attr("id", name)
                    .attr("rows", "4")
                    .attr("class", class);
                self.model(textarea, field)
            }
            FieldType::Int | FieldType::Float => {
                let mut input = el("input").attr("id", name).attr("type", "number");
                if field.ty == FieldType::Float {
                    input = input.attr("step", "any");
                }
                self.model(input.attr("class", INPUT_CLASS), field)
            }
            _ => {
                let kind = match field.ty {
                    FieldType::Email => "email",
                    FieldType::Date => "date",
                    FieldType::DateTime => "datetime-local",
                    _ => "text",
                };
                let (tag, class) = match &self.parts.input {
                    Some(comp) => (comp.name.as_str(), "mt-1 block w-full"),
                    None => ("input", INPUT_CLASS),
                };
                let input = el(tag)
                    .attr("id", name)
                    .attr("type", kind)
                    .attr("class", class);
                self.model(input, field)
            }
        };
        let control = mark(control);
        // burkoló komponens: egy elem viszi a címkét és a hibát, a beviteli elem a slotjába kerül
        if let Some(wrapper) = &self.parts.field {
            let prop = wrapper.prop.as_deref().unwrap_or("error");
            let key = format!("fields.{name}");
            let mut outer = self.bind(el(&wrapper.name), "label", &key, humanize(name));
            if wrapper.id {
                outer = outer.attr("id", name);
            }
            return outer
                .attr(&format!(":{prop}"), format!("form.errors.{name}"))
                .kid(control);
        }
        block
            .kid(self.label_el(field))
            .kid(control)
            .kid(self.error_el(field))
    }

    fn form_body(&self) -> Element {
        let save = self.text_of("save", "Save");
        let submit = if let Some(comp) = &self.parts.button {
            el(&comp.name)
                .attr(":disabled", "form.processing")
                .text(save)
        } else {
            el("button")
                .attr("type", "submit")
                .attr(":disabled", "form.processing")
                .attr("class", format!("{BUTTON_CLASS} disabled:opacity-25"))
                .text(save)
        };
        el("form")
            .attr(
                if self.parts.react {
                    "@submit"
                } else {
                    "@submit.prevent"
                },
                "submit",
            )
            .attr("class", "space-y-6 bg-white p-6 shadow sm:rounded-lg")
            .kids(self.fields.iter().map(|f| self.field_block(f)).collect())
            .kid(
                el("div")
                    .attr("class", "flex items-center gap-4")
                    .kid(submit),
            )
    }

    /// A `{{ item.x }}` cella-kifejezés.
    fn cell(&self, item: &str, field: &Field) -> String {
        if field.ty == FieldType::Bool && self.parts.i18n {
            format!(
                "{{{{ {item}.{} ? {t}('{}') : {t}('{}') }}}}",
                field.name,
                self.key("yes"),
                self.key("no"),
                t = self.tr()
            )
        } else if field.ty == FieldType::Bool {
            format!("{{{{ {item}.{} ? 'Yes' : 'No' }}}}", field.name)
        } else {
            format!("{{{{ {item}.{} }}}}", field.name)
        }
    }

    fn index_body(&self) -> Vec<Element> {
        let mut out = Vec::new();
        if self.known(Op::Create).is_some() {
            out.push(
                el("div").attr("class", "mb-4 flex justify-end").kid(
                    el("Link")
                        .attr(":href", self.href(Op::Create, None))
                        .attr("class", BUTTON_CLASS)
                        .text(
                            self.text_of(
                                "new",
                                format!("New {}", humanize_model(&self.names.model)),
                            ),
                        ),
                ),
            );
        }
        let (edit, show, destroy) = (
            self.known(Op::Edit),
            self.known(Op::Show),
            self.known(Op::Destroy),
        );
        let actions = edit.is_some() || show.is_some() || destroy.is_some();
        let th = "px-4 py-3 text-left text-xs font-medium uppercase text-gray-500";
        let mut head = el("tr").kid(el("th").attr("class", th).text("ID"));
        for field in self.fields {
            head = head.kid(
                el("th")
                    .attr("class", th)
                    .text(self.text_of(&format!("fields.{}", field.name), humanize(&field.name))),
            );
        }
        if actions {
            head = head.kid(el("th").attr("class", "px-4 py-3"));
        }
        let td = "px-4 py-3 text-sm text-gray-900";
        let mut row = el("tr")
            .attr("v-for", format!("item in {}.data", self.names.vars))
            .attr(":key", "item.id")
            .kid(el("td").attr("class", td).text("{{ item.id }}"));
        for field in self.fields {
            row = row.kid(el("td").attr("class", td).text(self.cell("item", field)));
        }
        if actions {
            let link = "ml-3 text-indigo-600 hover:text-indigo-900";
            let mut cell = el("td").attr("class", "px-4 py-3 text-right text-sm");
            if show.is_some() {
                cell = cell.kid(
                    el("Link")
                        .attr(":href", self.href(Op::Show, Some("item.id")))
                        .attr("class", link)
                        .text(self.text_of("show", "Show")),
                );
            }
            if edit.is_some() {
                cell = cell.kid(
                    el("Link")
                        .attr(":href", self.href(Op::Edit, Some("item.id")))
                        .attr("class", link)
                        .text(self.text_of("edit", "Edit")),
                );
            }
            if destroy.is_some() {
                let click = if self.parts.i18n {
                    format!(
                        "destroy(item.id, {}('{}'))",
                        self.tr(),
                        self.key("delete_confirm")
                    )
                } else {
                    "destroy(item.id)".to_owned()
                };
                // JSX: a kezelő függvény (nem a hívás eredménye)
                let click = if self.parts.react {
                    format!("() => {click}")
                } else {
                    click
                };
                cell = cell.kid(
                    el("button")
                        .attr("type", "button")
                        .attr("class", "ml-3 text-red-600 hover:text-red-900")
                        .attr("@click", click)
                        .text(self.text_of("delete", "Delete")),
                );
            }
            row = row.kid(cell);
        }
        out.push(
            el("div")
                .attr("class", "overflow-hidden bg-white shadow sm:rounded-lg")
                .kid(
                    el("table")
                        .attr("class", "min-w-full divide-y divide-gray-200")
                        .kid(el("thead").attr("class", "bg-gray-50").kid(head))
                        .kid(
                            el("tbody")
                                .attr("class", "divide-y divide-gray-200")
                                .kid(row),
                        ),
                ),
        );
        out
    }

    fn show_body(&self) -> Element {
        let var = self.names.var.as_str();
        let mut list = el("dl").attr(
            "class",
            "divide-y divide-gray-200 bg-white px-6 shadow sm:rounded-lg",
        );
        for field in self.fields {
            list =
                list.kid(
                    el("div")
                        .attr("class", "py-4")
                        .kid(
                            el("dt")
                                .attr("class", "text-sm font-medium text-gray-500")
                                .text(self.text_of(
                                    &format!("fields.{}", field.name),
                                    humanize(&field.name),
                                )),
                        )
                        .kid(
                            el("dd")
                                .attr("class", "mt-1 text-sm text-gray-900")
                                .text(self.cell(var, field)),
                        ),
                );
        }
        list
    }

    fn template(&self) -> Vec<Element> {
        let title = self.title();
        let title_key = self.title_key();
        let header_slot = if self.parts.react {
            self.parts.layout.is_some() && self.parts.layout_header
        } else {
            self.parts
                .layout
                .as_ref()
                .is_some_and(|(name, _)| name == "AuthenticatedLayout")
        };
        let mut body = Vec::new();
        if !header_slot {
            body.push(
                el("h1")
                    .attr("class", "mb-4 text-xl font-semibold text-gray-800")
                    .text(self.text_of(title_key, title.clone())),
            );
        }
        match self.kind {
            Kind::Create | Kind::Edit => body.push(self.form_body()),
            Kind::Index => body.extend(self.index_body()),
            Kind::Show => body.push(self.show_body()),
        }
        let page = el("div").attr("class", "py-12").kid(
            el("div")
                .attr("class", "mx-auto max-w-7xl sm:px-6 lg:px-8")
                .kids(body),
        );
        let head = self.bind(el("Head"), "title", title_key, title.clone());
        let Some((name, _)) = &self.parts.layout else {
            return vec![head, page];
        };
        let mut layout = el(name);
        if header_slot && self.parts.react {
            // React: a cím a layout `header` propja (a Vue `#header` slotja helyett), a `Head` a layoutban
            let text = if self.parts.i18n {
                format!("{{{}('{}')}}", self.tr(), self.key(title_key))
            } else {
                title.clone()
            };
            let header = format!(
                "<h2 className=\"text-xl font-semibold leading-tight text-gray-800\">{text}</h2>"
            );
            return vec![layout.attr(":header", header).kid(head).kid(page)];
        }
        if self.parts.react {
            return vec![layout.kid(head).kid(page)];
        }
        if header_slot {
            layout = layout.kid(
                el("template").flag("#header").kid(
                    el("h2")
                        .attr("class", "text-xl font-semibold leading-tight text-gray-800")
                        .text(self.text_of(title_key, title.clone())),
                ),
            );
        }
        vec![head, layout.kid(page)]
    }

    /// A teljes oldal-fájl, záró újsorral: a modell a Vue-generátor SFC-útján (`.vue`) vagy a React-útján (`.tsx` /
    /// `.jsx`), a projekt behúzás-egységében.
    pub fn render(&self, sfc: &VueGenerator<'_>) -> GenResult<String> {
        let style = CodeStyle {
            ts: self.facts.ts,
            semi: self.facts.semi,
        };
        if self.parts.react {
            let program = Program {
                kind: ProgramKind::React,
                name: Some(self.kind.file_stem().to_owned()),
                script: Some(self.script()),
                template: Some(self.template()),
                style: None,
            };
            let name = self.kind.file_stem();
            return sfc
                .react_text(&program, name, style, self.facts.unit, true)
                .map(|(text, _)| text);
        }
        let program = Program {
            kind: ProgramKind::Sfc,
            name: None,
            script: Some(self.script()),
            template: Some(self.template()),
            style: None,
        };
        let text = sfc.sfc_page(&program, style, self.facts.unit);
        // a `const props =` kötés csak ott marad, ahol a script használja (`props.<var>.id`): máshol a
        // `noUnusedLocals` (vue-tsc) „declared but never read” hibát adna
        Ok(if text.contains("props.") {
            text
        } else {
            text.replacen("const props = ", "", 1)
        })
    }
}
