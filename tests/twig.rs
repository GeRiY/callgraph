//! Twig-sablonok egy kis Symfony-szerű projekten (`templates/`: layout, gyerek, makrók, partial) és egy natív PHP
//! sablon (`.phtml`): outline, `overrides` / `used by:` sorok, a makró hívói, a literálok keresése és a `locate`.
//! Gráffal és gráf nélkül is.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("callgraph-twig-{id}-{}-{n}", std::process::id()));
        for (path, body) in FILES {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn add(&self, files: &[(&str, &str)]) {
        for (path, body) in files {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
    }

    fn run(&self, args: &[&str], graph: bool) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_callgraph"));
        command
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_STATS", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH");
        if !graph {
            command.env("CALLGRAPH_NO_GRAPH", "1");
        }
        let out = command.output().expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BASE: &str = "<!DOCTYPE html>
<html>
<head><title>{% block title %}Shop{% endblock %}</title></head>
<body>
    <nav><a href=\"{{ path('app_home') }}\">Home page link</a></nav>
    {% block content %}{% endblock %}
    {% include 'partials/footer.html.twig' %}
</body>
</html>
";

const CHILD: &str = "{% extends 'base.html.twig' %}
{% import 'macros/forms.html.twig' as forms %}
{% from 'macros/forms.html.twig' import textarea as area %}

{% block title 'Post' %}

{% block content %}
    {{ parent() }}
    {% for comment in post.comments %}
        {{ forms.input('author', comment.author) }}
        {{ area('body') }}
    {% endfor %}
    <p>{{ 'label.save'|trans }}</p>
{% endblock %}
";

const FORMS: &str = "{% macro input(name, value = '') %}
<input name=\"{{ name }}\" value=\"{{ value }}\">
{% endmacro %}
{% macro textarea(name) %}<textarea name=\"{{ name }}\"></textarea>{% endmacro %}
";

const FOOTER: &str = "<footer>{{ year }} All rights reserved</footer>\n";

const HELPERS: &str = "<?php\nfunction format_price($item)\n{\n    return $item;\n}\n";

const LIST: &str = "<h1><?= $this->title ?></h1>
<?php foreach ($items as $item): ?>
  <li class=\"row\">Price of the item: <?= format_price($item) ?></li>
<?php endforeach; ?>
<?php $this->partial('views/row.phtml') ?>
";

/// Háromszintű lánc (a középső sablon nem definiálja a blokkot), hiányzó blokk és körkörös `extends`.
const CHAIN: &[(&str, &str)] = &[
    (
        "templates/admin/mid.html.twig",
        "{% extends 'base.html.twig' %}\n",
    ),
    (
        "templates/admin/edit.html.twig",
        "{% extends 'admin/mid.html.twig' %}\n{% block content %}\n{{ parent() }}\n{{ block('missing') }}\n{% endblock %}\n",
    ),
    (
        "templates/loop_a.html.twig",
        "{% extends 'loop_b.html.twig' %}\n{% block x %}{{ parent() }}{% endblock %}\n",
    ),
    (
        "templates/loop_b.html.twig",
        "{% extends 'loop_a.html.twig' %}\n",
    ),
];
const FILES: &[(&str, &str)] = &[
    ("composer.json", "{\"name\": \"acme/shop\"}\n"),
    ("templates/base.html.twig", BASE),
    ("templates/blog/show.html.twig", CHILD),
    ("templates/macros/forms.html.twig", FORMS),
    ("templates/partials/footer.html.twig", FOOTER),
    ("src/helpers.php", HELPERS),
    ("views/list.phtml", LIST),
];

#[test]
fn the_child_outline_has_parent_blocks_and_overrides() {
    let project = Project::new();
    for graph in [true, false] {
        let out = project.run(&["show", "templates/blog/show.html.twig"], graph);
        for want in [
            "view blog/show.html.twig extends base.html.twig",
            "block title  L5-5",
            "block content  L7-14",
            "overrides base.html.twig: title, content",
            "macros/forms.html.twig::input",
            "templates/base.html.twig",
        ] {
            assert!(out.contains(want), "{graph} {want}: {out}");
        }
    }
    let forms = project.run(&["show", "templates/macros/forms.html.twig"], true);
    assert!(
        forms.contains("macro input(name, value = '')  L1-3"),
        "{forms}"
    );
    let footer = project.run(&["show", "templates/partials/footer.html.twig"], true);
    assert!(footer.contains("base.html.twig L7 include"), "{footer}");
}

#[test]
fn callers_of_a_macro_and_of_a_template() {
    let project = Project::new();
    let out = project.run(
        &["callers", "templates/macros/forms.html.twig::input"],
        true,
    );
    assert!(out.contains("templates/blog/show.html.twig"), "{out}");
    let used = project.run(
        &["show", ".", "--uses", "templates/partials/footer.html.twig"],
        true,
    );
    assert!(used.contains("templates/base.html.twig"), "{used}");
}

#[test]
fn literals_are_searchable_and_located() {
    let project = Project::new();
    let strings = project.run(&["show", ".", "--strings", "label.save"], true);
    assert!(strings.contains("blog/show.html.twig"), "{strings}");
    let located = project.run(&["locate", "app_home"], true);
    assert!(located.contains("templates/base.html.twig"), "{located}");
}

#[test]
fn phtml_is_parsed_as_mixed_php() {
    let project = Project::new();
    for graph in [true, false] {
        let out = project.run(&["show", "views/list.phtml"], graph);
        assert!(out.contains("format_price"), "{graph}: {out}");
        assert!(!out.contains("syntax error"), "{graph}: {out}");
    }
    let callers = project.run(&["callers", "src/helpers.php::format_price"], true);
    assert!(callers.contains("views/list.phtml"), "{callers}");
    let strings = project.run(&["show", ".", "--strings", "Price of the item"], true);
    assert!(strings.contains("views/list.phtml"), "{strings}");
}

#[test]
fn parent_and_block_point_at_the_defining_ancestor_only() {
    let project = Project::new();
    project.add(CHAIN);
    for graph in [true, false] {
        let out = project.run(&["show", "templates/admin/edit.html.twig"], graph);
        assert!(out.contains("base.html.twig::content"), "{graph}: {out}");
        assert!(!out.contains("admin/mid.html.twig::"), "{graph}: {out}");
        assert!(!out.contains("::missing"), "{graph}: {out}");
        let cycle = project.run(&["show", "templates/loop_a.html.twig"], graph);
        assert!(!cycle.contains("::x"), "{graph}: {cycle}");
    }
    let callers = project.run(&["callers", "templates/base.html.twig::content"], true);
    assert!(
        callers.contains("templates/admin/edit.html.twig"),
        "{callers}"
    );
}

#[test]
fn callers_and_uses_of_a_template_list_its_references() {
    let project = Project::new();
    project.add(CHAIN);
    let callers = project.run(&["callers", "templates/base.html.twig::template"], true);
    for want in [
        "templates/admin/mid.html.twig:1 (extends)",
        "templates/blog/show.html.twig:1 (extends)",
    ] {
        assert!(callers.contains(want), "{want}: {callers}");
    }
    let partial = project.run(
        &["callers", "templates/partials/footer.html.twig::template"],
        true,
    );
    assert!(
        partial.contains("templates/base.html.twig:7 (include) │ {% include"),
        "{partial}"
    );
    for args in [
        &["uses", "templates/partials/footer.html.twig"][..],
        &["show", ".", "--uses", "partials/footer.html.twig"][..],
    ] {
        let out = project.run(args, true);
        assert!(
            out.contains("templates/base.html.twig:7"),
            "{args:?}: {out}"
        );
    }
    let none = project.run(&["show", ".", "--uses", "nothing.html.twig"], true);
    assert_eq!(none, "no use of nothing.html.twig\n");
}
