//! Generics-lite: docblock-tagek, sablon-behelyettesítés és kollekció-elemek.

use crate::index::{ReturnTable, TypeHierarchy};
use crate::lang::php::PhpBackend;
use crate::lang::php::analysis::docblock::{
    binding_tags, iterable_element, return_name, template_tags,
};
use crate::model::FileGraph;

const SONG: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass Song extends Model {\n  public function title() {}\n}\n";
const PLAYLIST: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass Playlist extends Model {\n  public function title() {}\n}\n";
const REPOSITORY: &str = "<?php\nnamespace App\\Repositories;\n\nuse App\\Models\\Playlist;\nuse Illuminate\\Database\\Eloquent\\Model;\nuse Illuminate\\Support\\Collection;\n\n/**\n * @template T of Model\n */\nabstract class Repository {\n  /** @return T */\n  public function getOne(): Model {}\n  /** @return T|null */\n  public function findOne(): ?Model {}\n  /** @return Collection<array-key, T> */\n  public function getMany(): Collection {}\n  /** @return T */\n  public function other(): Playlist {}\n  /**\n   * @template M of Model\n   * @param class-string<M> $class\n   * @return M\n   */\n  public function make(string $class): Model {}\n}\n";
const SONGS: &str = "<?php\nnamespace App\\Repositories;\n\nuse App\\Models\\Song;\n\n/** @extends Repository<Song> */\nclass SongRepository extends Repository {}\n";
const DEEP: &str = "<?php\nnamespace App\\Repositories;\n\nuse App\\Models\\Song;\n\n/**\n * @template U\n * @extends Repository<U>\n */\nabstract class Middle extends Repository {}\n\n/** @phpstan-extends Middle<Song> */\nclass Deep extends Middle {}\n\nclass Plain extends Repository {}\n";

/// A törzs `title` hívásainak célja a lánc-feloldás után (`-`: feloldatlan).
fn linked(body: &str) -> Vec<String> {
    let caller = format!(
        "<?php\nnamespace App\\Http;\n\nuse App\\Models\\Song;\nuse App\\Models\\Playlist;\nuse App\\Repositories\\SongRepository;\nuse App\\Repositories\\Deep;\nuse App\\Repositories\\Plain;\n\nclass C {{ function f(SongRepository $repo, Deep $deep, Plain $plain, int $id) {{\n{body}\n}} }}\n"
    );
    let graphs: Vec<(&str, FileGraph)> = [
        ("caller.php", caller.as_str()),
        ("song.php", SONG),
        ("playlist.php", PLAYLIST),
        ("repository.php", REPOSITORY),
        ("songs.php", SONGS),
        ("deep.php", DEEP),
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
        .filter(|c| c.target == "title")
        .map(|c| {
            c.resolved
                .clone()
                .or_else(|| returns.chain_target(&hierarchy, c))
                .unwrap_or_else(|| "-".to_string())
        })
        .collect()
}

fn assert_target(bodies: &[&str], expected: &str) {
    for body in bodies {
        assert_eq!(linked(body), vec![expected.to_string()], "{body}");
    }
}

const SONG_TITLE: &str = "App\\Models\\Song::title";
const PLAYLIST_TITLE: &str = "App\\Models\\Playlist::title";

#[test]
fn the_generic_tags_are_read_in_every_spelling() {
    let raw = "/**\n * @template TKey of array-key\n * @template-covariant T of Model\n * @extends Base<T>\n * @implements Contract<int, Song>\n * @use HasFactory<SongFactory>\n * @phpstan-extends Other<A<B, C>>\n * @psalm-implements Third<Song>\n * @template-extends Fourth<Song>\n */";
    assert_eq!(template_tags(raw), ["TKey", "T"]);
    let heads: Vec<String> = binding_tags(raw)
        .into_iter()
        .map(|(head, _)| head)
        .collect();
    assert_eq!(
        heads,
        ["Base", "Contract", "HasFactory", "Other", "Third", "Fourth"]
    );
    assert_eq!(binding_tags(raw)[1].1, ["int", "Song"]);
    assert_eq!(return_name("/** @return T|null */").as_deref(), Some("T"));
    assert_eq!(return_name("/** @return ?T */").as_deref(), Some("T"));
}

#[test]
fn only_iterable_types_have_an_element() {
    for ty in [
        "Song[]",
        "array<Song>",
        "array<int, Song>",
        "list<Song>|null",
        "iterable<Song>",
        "Collection<int, Song>",
        "EloquentCollection<array-key, Song>",
        "LazyCollection<int, Song>",
        "LengthAwarePaginator<Song>",
    ] {
        assert_eq!(iterable_element(ty).as_deref(), Some("Song"), "{ty}");
    }
    for ty in [
        "HasMany<Song, Playlist>",
        "class-string<Song>",
        "Builder<Song>",
        "Collection<int, Song|Playlist>",
        "Song[]|Playlist",
        "Collection",
        "int[]",
    ] {
        assert_eq!(iterable_element(ty), None, "{ty}");
    }
}

#[test]
fn a_class_template_is_bound_by_extends() {
    assert_target(
        &[
            "$repo->getOne($id)->title();",
            "$song = $repo->findOne(); $song->title();",
            "$deep->getOne()->title();",
        ],
        SONG_TITLE,
    );
}

#[test]
fn an_unbound_template_keeps_the_native_type() {
    assert_target(
        &["$plain->getOne()->title();"],
        "Illuminate\\Database\\Eloquent\\Model::title",
    );
}

#[test]
fn a_docblock_may_only_narrow_the_native_type() {
    assert_target(&["$repo->other()->title();"], PLAYLIST_TITLE);
}

#[test]
fn a_class_string_argument_binds_the_method_template() {
    assert_target(&["$repo->make(Playlist::class)->title();"], PLAYLIST_TITLE);
}

#[test]
fn a_collection_element_reaches_foreach_callbacks_and_first() {
    assert_target(
        &[
            "foreach ($repo->getMany() as $s) { $s->title(); }",
            "foreach ($repo->getMany() as $k => $s) { $s->title(); }",
            "$repo->getMany()->each(fn ($s) => $s->title());",
            "$repo->getMany()->map(function ($s) { $s->title(); });",
            "$repo->getMany()->first()->title();",
            "$songs = $repo->getMany(); $songs->first()->title();",
            "$songs = $repo->getMany()->filter(); foreach ($songs as $s) { $s->title(); }",
            "collect($repo->getMany())->each(fn ($s) => $s->title());",
            "Song::all()->each(fn ($s) => $s->title());",
        ],
        SONG_TITLE,
    );
    assert_target(
        &[
            "/** @var \\Illuminate\\Support\\Collection<int, Playlist> $l */\n$l = load(); foreach ($l as $p) { $p->title(); }",
            "/** @var Playlist[] $l */\n$l = load(); $l->first()->title();",
            "$repo->getMany()->each(fn (Playlist $s) => $s->title());",
        ],
        PLAYLIST_TITLE,
    );
}

#[test]
fn a_changed_or_mixed_collection_stays_unresolved() {
    for body in [
        "$repo->getMany()->map(fn ($x) => 1)->first()->title();",
        "$repo->getMany()->pluck('a')->each(fn ($s) => $s->title());",
        "foreach (Song::query()->pluck('id') as $s) { $s->title(); }",
        "$x = $repo->getMany(); if ($id) { $x = load(); } foreach ($x as $s) { $s->title(); }",
        "$repo->getMany()->tap(fn ($s) => $s->title());",
    ] {
        assert_eq!(linked(body), vec!["-".to_string()], "{body}");
    }
}

/// A tagek csak az interfészen állnak, az osztály `@inheritDoc`-ot ír (koel `Contracts\Repository`).
const CONTRACT: &str = "<?php\nnamespace App\\Contracts;\n\nuse Illuminate\\Database\\Eloquent\\Model;\nuse Illuminate\\Support\\Collection;\n\n/** @template T of Model */\ninterface Store {\n  /** @return T */\n  public function fetch(): Model;\n  /** @return Collection<array-key, T> */\n  public function fetchAll(): Collection;\n}\n";
const STORE: &str = "<?php\nnamespace App\\Repositories;\n\nuse App\\Contracts\\Store as StoreContract;\nuse App\\Models\\Song;\nuse App\\Models\\Playlist;\nuse Illuminate\\Database\\Eloquent\\Model;\nuse Illuminate\\Support\\Collection;\n\n/**\n * @template T of Model\n * @implements StoreContract<T>\n */\nabstract class Base implements StoreContract {\n  /** @inheritDoc */\n  public function fetch(): Model {}\n  /** @inheritDoc */\n  public function fetchAll(): Collection {}\n}\n\n/** @extends Base<Song> */\nclass SongStore extends Base {}\n\n/** @extends Base<Song> */\nclass OtherStore extends Base {\n  /** @return Playlist */\n  public function fetch(): Model {}\n}\n";

#[test]
fn inherit_doc_methods_take_the_generic_tags_of_the_interface() {
    let run = |body: &str| {
        let caller = format!(
            "<?php\nnamespace App\\Http;\n\nuse App\\Repositories\\SongStore;\nuse App\\Repositories\\OtherStore;\n\nclass C {{ function f(SongStore $songs, OtherStore $other) {{\n{body}\n}} }}\n"
        );
        let graphs: Vec<(&str, FileGraph)> = [
            ("caller.php", caller.as_str()),
            ("song.php", SONG),
            ("playlist.php", PLAYLIST),
            ("contract.php", CONTRACT),
            ("store.php", STORE),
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
            .filter(|c| c.target == "title")
            .filter_map(|c| returns.chain_target(&hierarchy, c))
            .collect::<Vec<_>>()
    };
    assert_eq!(run("$songs->fetch()->title();"), [SONG_TITLE]);
    assert_eq!(
        run("foreach ($songs->fetchAll() as $s) { $s->title(); }"),
        [SONG_TITLE]
    );
    // a saját `@return` dönt, nem az örökölt sablon
    assert_eq!(
        run("$other->fetch()->title();"),
        ["Illuminate\\Database\\Eloquent\\Model::title"]
    );
}
