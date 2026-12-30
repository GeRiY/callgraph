use super::*;
use crate::model::{Call, FileGraph};

const CHILD: &str = "{% extends 'base.html.twig' %}
{% import 'macros/forms.html.twig' as forms %}
{% from 'macros/forms.html.twig' import textarea as area %}

{% block title 'Post' %}

{% block content %}
    {{ parent() }}
    {% set heading = post.title|upper %}
    {% for comment in post.comments %}
        {% if comment.visible %}
            {{ forms.input('author', comment.author) }}
        {% else %}
            {{ area('body') }}
        {% endif %}
    {% endfor %}
    {{ include(['partials/missing.html.twig', 'partials/footer.html.twig']) }}
    {% embed '@Admin/card.html.twig' %}{% endembed %}
    <p>{{ 'label.save'|trans }}</p>
{% endblock %}
";

fn child() -> FileGraph {
    build::build("templates/blog/show.html.twig", CHILD)
}

fn find<'g>(graph: &'g FileGraph, target: &str) -> &'g Call {
    graph
        .calls
        .iter()
        .find(|c| c.target == target)
        .unwrap_or_else(|| panic!("no call {target}: {:?}", graph.calls))
}

#[test]
fn the_child_template_has_its_parent_blocks_and_variables() {
    let graph = child();
    let view = &graph.containers[0];
    assert_eq!(view.name, "blog/show.html.twig");
    assert_eq!(view.extends, Some(vec!["base.html.twig".into()]));
    let methods: Vec<(&str, u32, Option<u32>)> = graph
        .methods
        .iter()
        .map(|m| (m.name.as_str(), m.line, m.end_line))
        .collect();
    assert_eq!(
        methods,
        [
            ("template", 1, Some(20)),
            ("title", 5, Some(5)),
            ("content", 7, Some(20)),
        ]
    );
    let props: Vec<(&str, Option<&str>)> = graph
        .properties
        .iter()
        .map(|p| (p.name.as_str(), p.type_hint.as_deref()))
        .collect();
    assert_eq!(props, [("post", None), ("heading", Some("set"))]);
}

#[test]
fn references_and_macro_calls_are_resolved() {
    let graph = child();
    assert_eq!(
        find(&graph, "base.html.twig").resolved.as_deref(),
        Some("templates/base.html.twig")
    );
    assert_eq!(
        find(&graph, "forms.input").resolved.as_deref(),
        Some("macros/forms.html.twig::input")
    );
    assert_eq!(
        find(&graph, "area").resolved.as_deref(),
        Some("macros/forms.html.twig::textarea")
    );
    assert_eq!(
        find(&graph, "parent").resolved.as_deref(),
        Some("base.html.twig::content")
    );
    assert_eq!(find(&graph, "@Admin/card.html.twig").resolved, None);
    assert_eq!(find(&graph, "partials/footer.html.twig").kind, "include");
    assert_eq!(find(&graph, "partials/missing.html.twig").line, 17);
    assert_eq!(find(&graph, "|trans").line, 19);
}

#[test]
fn control_flow_and_strings_keep_their_lines() {
    let graph = child();
    let flows: Vec<(&str, u32, Vec<&str>)> = graph
        .control_flow
        .iter()
        .map(|f| {
            (
                f.kind.as_str(),
                f.line,
                f.branches.iter().map(|b| b.label.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        flows,
        [
            ("foreach", 10, vec!["foreach (comment in post.comments)"]),
            ("if", 11, vec!["if (comment.visible)", "else"]),
        ]
    );
    let label = graph.strings.iter().find(|s| s.value == "label.save");
    assert_eq!(label.map(|s| (s.line, s.inline)), Some((19, false)));
}

#[test]
fn macros_are_definitions_with_parameters() {
    let graph = build::build(
        "templates/macros/forms.html.twig",
        "{% macro input(name, value = 'a,b') %}\n<input value=\"{{ value }}\">\n{% endmacro %}\n{% import _self as me %}\n{{ me.input('x') }}\n",
    );
    let input = &graph.methods.iter().find(|m| m.name == "input").unwrap();
    assert_eq!(input.kind.as_deref(), Some(MACRO_KIND));
    assert_eq!(input.params, ["name", "value = 'a,b'"]);
    assert_eq!((input.line, input.end_line), (1, Some(3)));
    assert_eq!(
        find(&graph, "me.input").resolved.as_deref(),
        Some("macros/forms.html.twig::input")
    );
    assert!(graph.properties.is_empty(), "{:?}", graph.properties);
}

#[test]
fn broken_and_empty_templates_do_not_panic() {
    for text in [
        "",
        "{% if a %}",
        "{% endfor %}{% endblock %}",
        "{% block %}{% macro %}{% for %}{% set %}",
        "{{ (",
    ] {
        let graph = build::build("templates/b.twig", text);
        assert_eq!(graph.containers[0].kind, "view");
    }
}

#[test]
fn view_refs_list_the_used_templates() {
    let refs: Vec<(String, &str, u32)> = view_refs("templates/blog/show.html.twig", CHILD)
        .into_iter()
        .map(|r| (r.view, r.how, r.line))
        .collect();
    assert_eq!(refs[0], ("base.html.twig".into(), "extends", 1));
    assert!(refs.contains(&("@Admin/card.html.twig".into(), "embed", 18)));
}

#[test]
fn a_reference_belongs_to_the_block_around_its_position_not_its_line() {
    let graph = build::build(
        "templates/base.html.twig",
        "{% block outer %}\n<body id=\"{% block body_id %}{% endblock %}\" class=\"{{ is_rtl(x) }}\">\n{% endblock %}\n<a {% block y %}{% endblock %} href=\"{{ path('p') }}\">\n",
    );
    let owner = |target: &str| find(&graph, target).caller.as_deref();
    assert_eq!(owner("is_rtl"), Some("outer"));
    assert_eq!(owner("path"), Some("template"));
}
