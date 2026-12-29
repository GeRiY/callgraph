//! A késleltetett lánc beépített Eloquent / factory lépései (2. fázis): a lánc viszi a gyökér-modellt. A projekt
//! azonos nevű metódusa mindig erősebb a táblánál; ha valami nem bizonyított, nincs típus (a téves biztos él rosszabb,
//! mint a `?`). A tábla nevei: `lang::php::eloquent`.

use crate::index::hierarchy::{TypeHierarchy, normalize};
use crate::lang::php::eloquent::{
    FETCHERS, FactoryLink, SELF_ON_MODEL, TYPE_CHANGING, builder_link, factory_link,
};

use super::ReturnTable;

/// A `Builder`-t bővítő saját építő-osztály őse.
const BUILDER_BASE: &str = "illuminate::database::eloquent::builder";
/// Az Eloquent-modellek vendor őse (bármelyik).
pub(super) const MODEL_BASES: [&str; 4] = [
    "illuminate::database::eloquent::model",
    "illuminate::foundation::auth::user",
    "illuminate::database::eloquent::relations::pivot",
    "illuminate::database::eloquent::relations::morphpivot",
];

/// Amit a lánc az adott pontig ad.
#[derive(Debug, Clone)]
pub(super) enum At {
    /// Egy osztály példánya (vagy a statikus gyökér osztálya).
    Class(String),
    /// A `model` lekérdezés-építője: `builder` a saját építő-osztály, `old` a reláció-metódus deklarált típusa (csak
    /// közvetlenül a reláció-hívás után, a tábla előtti viselkedés megtartásához).
    Query {
        model: String,
        builder: Option<String>,
        old: Option<String>,
    },
    /// Factory; `true`: több példányra.
    Factory(String, bool),
}

fn query(model: String, builder: Option<String>) -> At {
    At::Query {
        model,
        builder,
        old: None,
    }
}

impl ReturnTable {
    pub(super) fn has_ancestor(hierarchy: &TypeHierarchy, class: &str, bases: &[&str]) -> bool {
        hierarchy
            .ancestors(&normalize(class))
            .iter()
            .any(|(ancestor, _)| bases.contains(&ancestor.as_str()))
    }

    /// A `class` (vagy őse / trait-je) deklarált `method` metódusának eredeti neve.
    pub(super) fn declared(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        method: &str,
    ) -> Option<&str> {
        let ty = normalize(class);
        let name = method.to_ascii_lowercase();
        self.declared
            .get(&(ty.clone(), name.clone()))
            .or_else(|| {
                hierarchy
                    .ancestors(&ty)
                    .into_iter()
                    .find_map(|(ancestor, _)| self.declared.get(&(ancestor, name.clone())))
            })
            .map(String::as_str)
    }

    /// A modell saját építő-osztálya (`#[UseEloquentBuilder]`, `query()` / `newEloquentBuilder()` visszatérése), ha az
    /// Eloquent `Builder`-t bővíti.
    fn custom_builder(&self, hierarchy: &TypeHierarchy, model: &str) -> Option<String> {
        if self.builders.is_empty() {
            return None;
        }
        let ty = normalize(model);
        let owners =
            std::iter::once(ty.clone()).chain(hierarchy.ancestors(&ty).into_iter().map(|(a, _)| a));
        owners
            .filter_map(|owner| self.builders.get(&owner))
            .find_map(|(_, list)| {
                list.iter()
                    .find(|b| Self::has_ancestor(hierarchy, b, &[BUILDER_BASE]))
                    .cloned()
            })
    }

    /// Az építő-osztály egyetlen modellje.
    fn builder_model(&self, hierarchy: &TypeHierarchy, class: &str) -> Option<String> {
        if self.builders.is_empty() || !Self::has_ancestor(hierarchy, class, &[BUILDER_BASE]) {
            return None;
        }
        let ty = normalize(class);
        let mut models = self
            .builders
            .values()
            .filter(|(_, list)| list.iter().any(|b| normalize(b) == ty))
            .map(|(model, _)| model);
        let first = models.next()?;
        models.next().is_none().then(|| first.clone())
    }

    /// A lánc következő szeme; `None`: innen nincs típus.
    pub(super) fn advance(&self, hierarchy: &TypeHierarchy, at: At, link: &str) -> Option<At> {
        let (name, marked) = match link.strip_suffix(crate::lang::php::eloquent::MANY_MARK) {
            Some(name) => (name, true),
            None => (link, false),
        };
        if super::relation_link(name) {
            let At::Class(class) = at else {
                return None;
            };
            return self.step(hierarchy, &class, name).map(At::Class);
        }
        match at {
            At::Class(class) => match self.builder_model(hierarchy, &class) {
                Some(model) => self.on_query(hierarchy, model, Some(class), name, marked),
                None => self.on_class(hierarchy, class, name, marked),
            },
            At::Query { model, builder, .. } => {
                self.on_query(hierarchy, model, builder, name, marked)
            }
            At::Factory(model, counted) => Some(match factory_link(&name.to_ascii_lowercase()) {
                FactoryLink::Count => At::Factory(model, true),
                FactoryLink::Create if !counted => At::Class(model),
                FactoryLink::CreateOne => At::Class(model),
                FactoryLink::State => At::Factory(model, counted),
                FactoryLink::Create | FactoryLink::Many => return None,
            }),
        }
    }

    fn on_class(
        &self,
        hierarchy: &TypeHierarchy,
        class: String,
        name: &str,
        marked: bool,
    ) -> Option<At> {
        let old = |table: &Self| table.step(hierarchy, &class, name);
        // a reláció-metódus a célmodell lekérdezése (a több célmodellű marad a deklarált típusnál)
        if let Some((related, true)) = self.relation_call(hierarchy, &class, name) {
            return Some(At::Query {
                builder: self.custom_builder(hierarchy, &related),
                old: old(self),
                model: related,
            });
        }
        if self.declared(hierarchy, &class, name).is_some()
            || !Self::has_ancestor(hierarchy, &class, &MODEL_BASES)
        {
            return old(self).map(At::Class);
        }
        let lower = name.to_ascii_lowercase();
        if lower == "factory" {
            return Some(At::Factory(class, marked));
        }
        if marked || TYPE_CHANGING.contains(&lower.as_str()) {
            return None;
        }
        let scoped = self
            .declared(hierarchy, &class, &format!("scope{name}"))
            .is_some();
        if scoped || builder_link(&lower) {
            let builder = self.custom_builder(hierarchy, &class);
            return Some(query(class, builder));
        }
        if FETCHERS.contains(&lower.as_str()) || SELF_ON_MODEL.contains(&lower.as_str()) {
            return Some(At::Class(class));
        }
        old(self).map(At::Class)
    }

    /// Építőn csak a saját építő metódusai, a modell scope-jai és a tábla láncszemei adnak típust.
    fn on_query(
        &self,
        hierarchy: &TypeHierarchy,
        model: String,
        builder: Option<String>,
        name: &str,
        marked: bool,
    ) -> Option<At> {
        if let Some(own) = &builder
            && self.declared(hierarchy, own, name).is_some()
        {
            let next = self.step(hierarchy, own, name)?;
            return Some(if normalize(&next) == normalize(own) {
                query(model, builder)
            } else {
                At::Class(next)
            });
        }
        let lower = name.to_ascii_lowercase();
        let scoped = self
            .declared(hierarchy, &model, &format!("scope{name}"))
            .is_some();
        if scoped || (!marked && builder_link(&lower)) {
            return Some(query(model, builder));
        }
        (!marked && FETCHERS.contains(&lower.as_str())).then_some(At::Class(model))
    }

    /// Egy builder-closure paraméterének építője: `at` csak akkor marad, ha építő (vagy modell, amely a hívást új
    /// építőre továbbítja); `relation`: a reláció egyetlen célmodelljének építője.
    pub(super) fn closure_builder(
        &self,
        hierarchy: &TypeHierarchy,
        at: At,
        relation: &str,
    ) -> Option<At> {
        let (model, builder) = match at {
            At::Query { model, builder, .. } => (model, builder),
            At::Class(class) => match self.builder_model(hierarchy, &class) {
                Some(model) => (model, Some(class)),
                None if Self::has_ancestor(hierarchy, &class, &MODEL_BASES) => {
                    let builder = self.custom_builder(hierarchy, &class);
                    (class, builder)
                }
                None => return None,
            },
            At::Factory(..) => return None,
        };
        if relation.is_empty() {
            return Some(query(model, builder));
        }
        let (related, unique) = self.relation_call(hierarchy, &model, relation)?;
        let builder = self.custom_builder(hierarchy, &related);
        unique.then(|| query(related, builder))
    }
    /// A lánc végén hívott `target` metódus célja.
    pub(super) fn target(&self, hierarchy: &TypeHierarchy, at: At, target: &str) -> Option<String> {
        let scope = |model: &str| {
            self.declared(hierarchy, model, &format!("scope{target}"))
                .map(|real| format!("{model}::{real}"))
        };
        match at {
            At::Class(class) => {
                if self.declared(hierarchy, &class, target).is_none() {
                    let model = self.builder_model(hierarchy, &class).or_else(|| {
                        Self::has_ancestor(hierarchy, &class, &MODEL_BASES).then(|| class.clone())
                    });
                    if let Some(found) = model.and_then(|model| scope(&model)) {
                        return Some(found);
                    }
                }
                Some(format!("{class}::{target}"))
            }
            At::Query {
                model,
                builder,
                old,
            } => {
                if let Some(own) = &builder
                    && self.declared(hierarchy, own, target).is_some()
                {
                    return Some(format!("{own}::{target}"));
                }
                scope(&model).or_else(|| old.map(|class| format!("{class}::{target}")))
            }
            At::Factory(..) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::index::{ReturnTable, TypeHierarchy};
    use crate::lang::php::PhpBackend;
    use crate::model::FileGraph;

    const SONG: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\nuse Illuminate\\Database\\Eloquent\\Attributes\\UseEloquentBuilder;\nuse App\\Builders\\SongBuilder;\n\n#[UseEloquentBuilder(SongBuilder::class)]\nclass Song extends Model {\n  public function title() {}\n  public function scopeStocked($q) {}\n}\n";
    const PLAYLIST: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass Playlist extends Model {\n  public function songs() { return $this->hasMany(Song::class); }\n  public function name() {}\n}\n";
    const ODD: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass Odd extends Model {\n  public static function first(): Playlist {}\n  public static function sole() {}\n  public function name() {}\n}\n";
    const BUILDER: &str = "<?php\nnamespace App\\Builders;\n\nuse Illuminate\\Database\\Eloquent\\Builder;\n\nclass SongBuilder extends Builder {\n  public function accessible(): static {}\n  public function top(): \\App\\Models\\Playlist {}\n}\n";

    /// A törzs `name` hívásainak célja a lánc-feloldás után (`-`: feloldatlan).
    fn linked(body: &str, name: &str) -> Vec<String> {
        let caller = format!(
            "<?php\nnamespace App\\Http;\n\nuse App\\Models\\Song;\nuse App\\Models\\Playlist;\nuse App\\Models\\Odd;\n\nclass C {{ function f(Playlist $p, int $id, $ids) {{\n{body}\n}} }}\n"
        );
        let graphs: Vec<(&str, FileGraph)> = [
            ("caller.php", caller.as_str()),
            ("song.php", SONG),
            ("playlist.php", PLAYLIST),
            ("odd.php", ODD),
            ("builder.php", BUILDER),
        ]
        .into_iter()
        .map(|(path, src)| {
            let analyzed = PhpBackend::with_defaults().analyze_source(path, src.as_bytes());
            (path, analyzed.graph)
        })
        .collect();
        let records: Vec<(&str, &FileGraph)> = graphs.iter().map(|(p, g)| (*p, g)).collect();
        let returns = ReturnTable::build(&records);
        let hierarchy = TypeHierarchy::from_graphs(records.iter().map(|(_, g)| *g));
        graphs[0]
            .1
            .calls
            .iter()
            .filter(|c| c.target == name)
            .map(|c| {
                c.resolved
                    .clone()
                    .or_else(|| returns.chain_target(&hierarchy, c))
                    .unwrap_or_else(|| "-".to_string())
            })
            .collect()
    }

    fn assert_target(bodies: &[&str], name: &str, expected: &str) {
        for body in bodies {
            assert_eq!(linked(body, name), vec![expected.to_string()], "{body}");
        }
    }

    const TITLE: &str = "App\\Models\\Song::title";

    #[test]
    fn a_query_chain_ends_in_the_model() {
        assert_target(
            &[
                "Song::query()->findOrFail($id)->title();",
                "Song::where('a', 1)->orderBy('a')->firstOrFail()->title();",
                "Song::query()->with('a')->whereIn('a', [1])->latest()->sole()->title();",
                "Song::findOrFail(1)->fresh()->title();",
                "Song::create(['a' => 1])->title();",
                "Song::query()->stocked()->first()->title();",
                "$q = Song::query(); $q->where('a', 1)->first()->title();",
            ],
            "title",
            TITLE,
        );
    }

    #[test]
    fn a_factory_and_a_relation_create_give_the_model() {
        assert_target(
            &[
                "Song::factory()->create()->title();",
                "Song::factory()->published()->makeOne()->title();",
                "Song::factory(3)->createOne()->title();",
                "$p->songs()->create(['a' => 1])->title();",
                "$p->songs()->where('a', 1)->first()->title();",
                "$s = $p->songs()->firstOrCreate([]); $s->title();",
            ],
            "title",
            TITLE,
        );
    }

    #[test]
    fn a_collection_or_an_unsafe_argument_stays_unresolved() {
        for body in [
            "Song::query()->get()->title();",
            "Song::all()->first()->title();",
            "Song::find($ids)->title();",
            "Song::query()->find([1, 2])->title();",
            "$s = Song::find($ids); $s->title();",
            "Song::factory(3)->create()->title();",
            "Song::factory()->count(2)->make()->title();",
            "$p->songs()->get()->title();",
            "Song::query()->unknownThing()->title();",
        ] {
            assert_eq!(linked(body, "title"), vec!["-".to_string()], "{body}");
        }
    }

    #[test]
    fn a_project_method_wins_over_the_table() {
        // deklarált visszatérés: az dönt; visszatérés nélkül nincs típus
        assert_target(
            &["Odd::first()->name();"],
            "name",
            "App\\Models\\Playlist::name",
        );
        assert_target(&["Odd::sole()->name();"], "name", "-");
    }

    #[test]
    fn a_custom_builder_keeps_its_methods_and_the_model() {
        assert_target(
            &["Song::query()->accessible()->findOrFail($id)->title();"],
            "title",
            TITLE,
        );
        assert_target(
            &["Song::where('a', 1)->accessible();"],
            "accessible",
            "App\\Builders\\SongBuilder::accessible",
        );
        assert_target(
            &["Song::where('a', 1)->top()->name();"],
            "name",
            "App\\Models\\Playlist::name",
        );
        assert_target(
            &["Song::where('a', 1)->stocked();"],
            "stocked",
            "App\\Models\\Song::scopeStocked",
        );
        // az építőn a modell metódusa nem hívható
        assert_target(&["Song::where('a', 1)->title();"], "title", "-");
    }

    const FACTORY: &str = "<?php\nnamespace App\\Services;\n\ninterface Storage { public function path(); }\nclass Cloud implements Storage { public function url() {} public function path() {} }\nclass StorageFactory {\n  public static function make(): Storage {}\n}\nclass SelfFactory {\n  public static function make(): static {}\n  public function path() {}\n}\nclass Untyped {\n  public static function make() {}\n  public function path() {}\n}\nclass Plain { public function path() {} }\n";

    /// A `name` hívások célja a `$s = X::make()` típusozás után.
    fn made(body: &str, name: &str) -> Vec<String> {
        let caller = format!(
            "<?php\nnamespace App\\Http;\n\nuse App\\Services\\StorageFactory;\nuse App\\Services\\SelfFactory;\nuse App\\Services\\Untyped;\nuse App\\Services\\Plain;\nuse App\\Services\\Cloud;\n\nclass C {{ function f() {{\n{body}\n}} }}\n"
        );
        let graphs: Vec<(&str, FileGraph)> = [("caller.php", caller.as_str()), ("f.php", FACTORY)]
            .into_iter()
            .map(|(path, src)| {
                let analyzed = PhpBackend::with_defaults().analyze_source(path, src.as_bytes());
                (path, analyzed.graph)
            })
            .collect();
        let records: Vec<(&str, &FileGraph)> = graphs.iter().map(|(p, g)| (*p, g)).collect();
        let returns = ReturnTable::build(&records);
        let hierarchy = TypeHierarchy::from_graphs(records.iter().map(|(_, g)| *g));
        graphs[0]
            .1
            .calls
            .iter()
            .filter(|c| c.target == name)
            .map(|c| {
                c.resolved
                    .clone()
                    .or_else(|| returns.chain_target(&hierarchy, c))
                    .unwrap_or_else(|| "-".to_string())
            })
            .collect()
    }

    #[test]
    fn a_static_factory_gives_its_declared_return_not_itself() {
        for (body, expected) in [
            (
                "$s = StorageFactory::make(); $s->path();",
                "App\\Services\\Storage::path",
            ),
            (
                "StorageFactory::make()->path();",
                "App\\Services\\Storage::path",
            ),
            (
                "$s = SelfFactory::make(); $s->path();",
                "App\\Services\\SelfFactory::path",
            ),
            ("$s = Untyped::make(); $s->path();", "-"),
            (
                "$s = Plain::make(); $s->path();",
                "App\\Services\\Plain::path",
            ),
            (
                "$s = Plain::make()->load(); $s->path();",
                "App\\Services\\Plain::path",
            ),
        ] {
            assert_eq!(made(body, "path"), vec![expected.to_string()], "{body}");
        }
    }

    #[test]
    fn a_factory_made_variable_is_narrowed_in_match_arms() {
        let body = "$s = StorageFactory::make(); match (true) { $s instanceof Cloud => $s->url(), default => $s->path() };";
        assert_eq!(made(body, "url"), vec!["App\\Services\\Cloud::url"]);
        assert_eq!(made(body, "path"), vec!["App\\Services\\Storage::path"]);
    }
}
