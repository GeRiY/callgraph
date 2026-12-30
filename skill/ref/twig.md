# callgraph — Twig

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md) (the core: start there).

## Twig (`*.twig`)

One `view` per file, named by the path under `templates/` / `views/`; `{% extends %}` is its parent. "Methods" are
`block x` and `macro name(args)` with line ranges, plus the top-level `template` part. `extends`, `include`, `embed`,
`use`, `import`, `from` and `source()` point to the template file (`view_use`); functions and filters (`path`, `|trans`)
are `framework_use`. Macros are callable definitions: `bash $CG callers 'input$'` or
`bash $CG callers templates/macros/forms.html.twig::input`. A child lists what it overrides; a parent has a `used by:` line.

```text
FILE  templates/blog/post_show.html.twig
overrides base.html.twig: body_id, main, sidebar
view blog/post_show.html.twig extends base.html.twig  L1-86
  block main  L5-66
    framework_use controller, is_granted, path, render, |trans
    view_use templates/blog/_post_tags.html.twig
```
