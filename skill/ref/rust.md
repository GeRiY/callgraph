# callgraph — Rust

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md) (the core: start there).

## Rust

Container = the file module (`module`), `struct` / `enum` / `trait` / inline `mod`; the methods of `impl` blocks go
to the type (`implements` = the traits). Categories: `internal_helper` (own), `module_use` (another module of the crate, `resolved`
= `module::fn` / `Type::fn`), `native_rust` (std), `framework_use` (axum, actix-web, tokio, serde…), `package_use`
(another crate), `macro_use` (macro; its body is not expanded), `external_call` (unknown receiver).

```bash
bash $CG --project myapp src/api/users.rs                            # outline: struct/impl/trait, fns with line ranges
bash $CG --project myapp src --grep 'Repo::find'                      # who calls it (crate-internal: Type::fn / module::fn)
bash $CG --project myapp src --const MAX_ITEMS                        # const / static (also Type::CONST): definition + uses
bash $CG --project myapp src/api/users.rs --format api               # pub items, incl. the pub fn of impl blocks
```

A method called on a value (`x.load()`) shows as `Type::load` when the type of `x` is clear (parameter, `let x =
Type::new()`, `self`, own struct field), otherwise as `?::load`; a `Type::load` search lists those too, as uncertain.

`--format unused` on a Rust tree (no PHP): private / `pub(crate)` fns and methods with no caller. Skipped: `pub` items (API; trait-impl methods too), `main`, tests, `#[no_mangle]` / `extern` / other attributes, names used as a value or in a macro argument; no dead-branch analysis.

`--uses X` / MCP `search kind=uses` work for Rust: a type / trait / fn / module name (`def`, `impl`, `new` = struct literal, `static` = `Type::x`, `type` = type position / `use` / bound, `call`), `Enum::Variant` (construction `static`/`new`, pattern `read`), and `Struct.field` (`write` = assignment, `+=`, `&mut`, struct-literal init; `read` = access, pattern; `?` = receiver not provably the struct).
