# callgraph — PHP / Laravel / Inertia

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md) (the core: start there).

## PHP / Laravel

PHP receiver types come from `new Foo()`, `Foo::create()`, typed parameters / properties and the Laravel container:
`$x = app(Foo::class)` (also `resolve()`, `app()->make()`, `$this->app->make()`, `App::make()`) and the chained
`app(Foo::class)->bar()` resolve to `Foo::bar`; a string id (`app('foo')`) does not.
Docblock types are a weaker source (native types win; only one unambiguous class, `?Foo` / `Foo|null` count): `@var Foo $x`
(or without a name) above an assignment, `@var Foo $x` or `@var Collection<Foo> $xs` above a `foreach`, `@param Foo $x`
for an untyped parameter, `@return Foo` of an own `$this->m()`, `@property Foo $p` (`$this->p->m()`, and `$x->p->m()` when `$x`'s
class is in the same file), `@method Foo m()` (`$this->m()` resolves to the class) and `@mixin Foo` on a class: a
`$this->m()` it does not define itself resolves to `Foo::m` (Laravel API resources), except `JsonResource`'s own helpers.
Who writes a property (`$x->status = …`, also `.=`, `??=`, `[]=`, `++`, `unset`): `bash $CG field Order.status` — declaration,
writes and reads per method in any PHP project (`--strings` only finds string literals, `--grep` only calls).
`Foo::class`, `[Foo::class, 'm']` (resolves to `Foo::m`) and `Route::get($uri, Foo::class)` (`Foo::__invoke`) are
reference edges marked `(ref)`: `--grep Foo` and `locate Foo` also find the routes / config / bindings that name it.
First-class callables (`Foo::m(...)`, `self::m(...)`, `$o->m(...)`, `f(...)`) are reference edges too: callers / `--grep` list the site with `(ref)`, `impact` reaches tests through it (text `(ref)`, JSON `"via": "reference"`, absent for real calls).

**Framework views** (`--format …`): `routes`, `middleware`, `validation`, `jobs`, `events`, `providers`,
`magic`, `di`, `views`. Run them on a directory (e.g. `bash $CG --project myapp routes --format routes`). Laravel +
Inertia, on the project root: `ziggy` (unknown route names), `forms` (useForm ↔ validation rules), `models`
(tables and columns from the migrations), `inertia` (pages, render sites, props; `! props not declared: x` when a
render site passes a prop the page's `defineProps` lacks, `! never passed: x` when the page declares a required prop
that no render site and no `HandleInertiaRequests::share` key provides). In any project, on a folder or a
file: `i18n` (translation keys missing per locale, unused keys, `$t('a.b')` / `__('x')` calls whose key does not
exist; `lang/en.json::board.title` shows where one key is used) and `classes` (stylesheet classes and the templates
using them, plus classes nothing uses). Lang files and stylesheets also get the summary line in their outline.

Laravel wiring (no call exists in the code, the framework makes it): `Shelf::query()->stocked()` resolves to
`Shelf::scopeStocked` (`--grep 'Shelf::scopeStocked'` lists the callers); an event's dispatch site is a caller of its
listener (`handle(Event $e)` in a `Listeners` namespace, `Event::listen(E::class, L::class)`, the `$listen` array), a
job's `X::dispatch` of `X::handle`, `->notify(new N)` of `N::toMail`, and `Model::observe(O::class)` / `#[ObservedBy]`
of the observer's `created` / `updated` … methods. `--format events` shows the pairs (`wired  Event  dispatch: …  →
listener: …`), `jobs` the `queued` classes and their dispatchers.
`--format routes` on a Laravel project is the full route table (one source for `ziggy`, `inertia`, `forms`): verb, full
URI, handler, `name=`, `[middleware]`, `file:line`; a controller group's string actions (`->controller(X::class)->group(..)`
→ `'index'`), prefix, name and middleware are inherited through nesting, and routes generated from a literal config
array (`foreach (config('catalogue.pages') as $name => $page) Route::get($page['uri'], $page['action'])->name($name)`) are
expanded (a `component` key marks the Inertia page as rendered). A `config/*.php` or `lang/*/*.php` file (`return [ … ]`)
outlines as key paths (`pages.home.uri = '/'`).
PHP attributes (`#[Test]`, `#[Dataset('x', limit: 3)]`): the text outline prefixes class and method lines (`  #[Test] cancellation()`, cut at ~60 chars);
`--format json` adds `attributes: [{name, fqn, args: [{name?, value}], line}]` to classes, methods and properties, and
`paramAttributes: [{param, attributes}]` to methods (args are verbatim source, `fqn` resolved through `use` / namespace). `impact --json`
puts `attributes` on a changed symbol and on each test; a `#[Test]` method in a test file is a runnable test whatever its name.
Closures and arrow functions are graph nodes: `<Enclosing>.{closure@<line>}` (`BookingResources::register.{closure@14}`; file level `{closure@3}`; a second one on the same line `{closure@14:2}`; JSON/impact `id` = `<file>#<fqn>`). The outline lists them under the enclosing method (`{closure@14} factory(AppointmentService::class) (AppointmentRepository $repository): AppointmentService  L14-15`, one-line arrow functions collapse to `N short closures`); `--format json` has a `closures` array (`enclosing`, `params`, `returnType`, `uses`, `static`, `arrow`, `label`, `role`). Their calls belong to the closure, the enclosing method has a `(ref)` edge to it. In test files `test()` / `it()` closures are Pest tests (`test('cancellation')`; `describe()` = container, `beforeEach()` = helper), so `impact` names the single test. `method_body` and `modify` take `{closure@14}`, `Class::method.{closure@14}` or `method.{closure@14}`; edits are line-based (the closure's lines).
