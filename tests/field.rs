//! `callgraph field <Modell>.<mező>`: egy Laravel modell-mező érintési pontjai. Kitalált mintaprojekt (a tesztben
//! írva): migráció, modell (fillable / hidden / casts / accessor), FormRequest, API Resource, factory, seeder, Vue
//! oldal (`useForm` + `v-model`) és TS típus — minden érintési pontra egy állítás, plusz a `missing:` ellenőrzőlista,
//! a nem Laravel-projekt, az ismeretlen modell és a hibás cél.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

const COMPOSER: &str = r#"{
    "name": "fixture/field-app",
    "require": {
        "php": "^8.2",
        "laravel/framework": "^12.0"
    },
    "autoload": {"psr-4": {"App\\": "app/"}}
}
"#;

const MIGRATION: &str = r"<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration {
    public function up(): void
    {
        Schema::create('clients', function (Blueprint $table) {
            $table->id();
            $table->string('name');
            $table->string('phone', 50)->nullable();
            $table->timestamps();
        });
        Schema::create('signups', function (Blueprint $table) {
            $table->string('phone');
        });
    }
};
";

const MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Casts\Attribute;
use Illuminate\Database\Eloquent\Model;

class Client extends Model
{
    protected $fillable = ['name', 'phone', 'born_on'];

    protected $hidden = ['secret'];

    protected function casts(): array
    {
        return [
            'phone' => 'string',
            'born_on' => 'date',
        ];
    }

    protected function phone(): Attribute
    {
        return Attribute::make(get: fn ($value) => trim((string) $value));
    }
}
";

const REQUEST: &str = r"<?php

namespace App\Http\Requests;

use Illuminate\Foundation\Http\FormRequest;

class StoreClientRequest extends FormRequest
{
    public function rules(): array
    {
        return [
            'name' => ['required', 'string'],
            'phone' => ['nullable', 'string', 'max:50'],
        ];
    }
}
";

/// Más modell kérése ugyanazzal a mezőnévvel: nem a `Client` érintési pontja.
const OTHER_REQUEST: &str = r"<?php

namespace App\Http\Requests;

use Illuminate\Foundation\Http\FormRequest;

class SignupRequest extends FormRequest
{
    public function rules(): array
    {
        return [
            'phone' => ['required', 'string'],
        ];
    }
}
";

const RESOURCE: &str = r"<?php

namespace App\Http\Resources;

use Illuminate\Http\Resources\Json\JsonResource;

class ClientResource extends JsonResource
{
    public function toArray($request): array
    {
        return [
            'id' => $this->id,
            'phone' => $this->phone,
        ];
    }
}
";

const FACTORY: &str = r"<?php

namespace Database\Factories;

use Illuminate\Database\Eloquent\Factories\Factory;

class ClientFactory extends Factory
{
    public function definition(): array
    {
        return [
            'name' => fake()->name(),
            'phone' => fake()->phoneNumber(),
        ];
    }
}
";

const SEEDER: &str = r"<?php

use App\Models\Client;

class DatabaseSeeder
{
    public function run(): void
    {
        Client::create(['name' => 'A', 'phone' => '1']);
    }
}
";

const TS_TYPE: &str = "export interface Client {
    id: number;
    name: string;
    phone: string | null;
}
";

const PAGE: &str = r#"<script setup lang="ts">
import { useForm } from '@inertiajs/vue3';
import type { Client } from '@/types/client';

const props = defineProps<{ client: Client }>();

const form = useForm({
    name: props.client.name,
    phone: props.client.phone ?? '',
});
</script>

<template>
    <form @submit.prevent="form.put('/clients/' + props.client.id)">
        <input id="phone" v-model="form.phone" />
        <p v-if="form.errors.phone">{{ form.errors.phone }}</p>
    </form>
</template>
"#;

/// Más modell űrlapja ugyanazzal a mezőnévvel: nem hivatkozik a `Client`-re, kimarad.
const OTHER_PAGE: &str = r#"<script setup lang="ts">
import { useForm } from '@inertiajs/vue3';

const form = useForm({ phone: '' });
</script>

<template>
    <input v-model="form.phone" />
</template>
"#;

/// A `Photo` modellnek nincs `title` mezője; a hosszabb nevű `PhotoAlbum`-nak van.
const PHOTO_MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Photo extends Model
{
    protected $fillable = ['path'];
}
";

const ALBUM_MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class PhotoAlbum extends Model
{
    protected $fillable = ['title'];
}
";

const ALBUM_REQUEST: &str = r"<?php

namespace App\Http\Requests;

use Illuminate\Foundation\Http\FormRequest;

class PhotoAlbumRequest extends FormRequest
{
    public function rules(): array
    {
        return [
            'title' => ['required', 'string'],
        ];
    }
}
";

const ALBUM_RESOURCE: &str = r"<?php

namespace App\Http\Resources;

use Illuminate\Http\Resources\Json\JsonResource;

class ManagePhotoAlbumListResource extends JsonResource
{
    public function toArray($request): array
    {
        return [
            'title' => $this->title,
        ];
    }
}
";

const ALBUM_FACTORY: &str = r"<?php

namespace Database\Factories;

use Illuminate\Database\Eloquent\Factories\Factory;

class PhotoAlbumFactory extends Factory
{
    public function definition(): array
    {
        return [
            'title' => fake()->sentence(),
        ];
    }
}
";

const ALBUM_TYPE: &str = "export type ManagePhotoAlbumListItem = {
    title: string;
};
";

/// Az album űrlapja: a `Photo` nevét csak a `PhotoAlbum` részeként tartalmazza, és az album route-jára küld.
const ALBUM_PAGE: &str = r#"<script setup lang="ts">
import { useForm } from '@inertiajs/vue3';
import type { ManagePhotoAlbumListItem } from '@/types/gallery';

const form = useForm({
    title: '',
});
const save = () => form.post('/photo-albums');
</script>

<template>
    <input v-model="form.title" />
</template>
"#;

/// A `Client` típusa az `Address`-ből örökli a `born_on` mezőt (másik fájlból).
const TS_TYPE_EXTENDS: &str = "import type { Address } from './address';

export interface Client extends Address {
    id: number;
    name: string;
    phone: string | null;
}
";

const TS_ADDRESS: &str = "/** Fields shared by Client and Site. */
export interface Address {
    born_on: string | null;
}
";

/// Más modell listája: a `status` csak szöveg szerint egyezik, a `client` szó miatt mégis átnézett fájl.
const ORDERS_PAGE: &str = r#"<script setup lang="ts">
const props = defineProps<{ rows: Array<{ status: string; client: string }> }>();
</script>

<template>
    <td v-for="row in props.rows" :key="row.client">{{ row.status }}</td>
</template>
"#;

/// Ideiglenes mintaprojekt (a cache a másolatba kerül, a repóba soha).
struct Fixture(PathBuf);

impl Fixture {
    /// Egy projekt `(út, szöveg)` párokból.
    fn files(files: &[(&str, &str)]) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("callgraph-field-{id}-{}-{n}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        for (path, text) in files {
            let target = root.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn laravel() -> Self {
        Self::laravel_with(&[])
    }

    /// Az alap Laravel-minta és a további (vagy felülíró) fájlok.
    fn laravel_with(extra: &[(&str, &str)]) -> Self {
        let mut files: Vec<(&str, &str)> = Self::base().to_vec();
        files.extend_from_slice(extra);
        Self::files(&files)
    }

    fn base() -> [(&'static str, &'static str); 11] {
        [
            ("composer.json", COMPOSER),
            (
                "database/migrations/2026_01_01_000000_create_clients_table.php",
                MIGRATION,
            ),
            ("app/Models/Client.php", MODEL),
            ("app/Http/Requests/StoreClientRequest.php", REQUEST),
            ("app/Http/Requests/SignupRequest.php", OTHER_REQUEST),
            ("app/Http/Resources/ClientResource.php", RESOURCE),
            ("database/factories/ClientFactory.php", FACTORY),
            ("database/seeders/DatabaseSeeder.php", SEEDER),
            ("resources/js/types/client.ts", TS_TYPE),
            ("resources/js/pages/Clients/Edit.vue", PAGE),
            ("resources/js/pages/Signup.vue", OTHER_PAGE),
        ]
    }

    fn output(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .output()
            .expect("callgraph runs")
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self.output(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // Windowson `\` az út-elválasztó: az elvárt sorok `/`-rel vannak írva
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn field_lists_every_touchpoint_with_file_and_line() {
    let out = Fixture::laravel().run(&["field", "Client.phone"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "Client.phone · table clients", "{out}");
    for expected in [
        // a migráció oszlopa a modell táblájában, típussal (a `signups` tábla azonos nevű oszlopa nem)
        "migration database/migrations/2026_01_01_000000_create_clients_table.php:13 string(50) nullable",
        // a modell: fillable, cast (típussal), Attribute-accessor
        "model     app/Models/Client.php:10 fillable · :17 casts string · :22 Attribute phone()",
        // a FormRequest szabálya
        "rule      app/Http/Requests/StoreClientRequest.php:13 nullable|string|max:50",
        // az API Resource kulcsa
        "resource  app/Http/Resources/ClientResource.php:13",
        // a factory kulcsa
        "factory   database/factories/ClientFactory.php:13",
        // a más nevű seeder csak szöveg szerint köthető a modellhez
        "seeder    database/seeders/DatabaseSeeder.php:9?",
        // a Vue oldal: useForm kulcs, a modell-prop olvasása, v-model
        "frontend  resources/js/pages/Clients/Edit.vue:9 useForm · :9 props.client.phone · :15 v-model form.phone",
        // a TS típus tulajdonsága
        "frontend  resources/js/types/client.ts:4 type Client",
    ] {
        assert!(lines.contains(&expected), "missing `{expected}` in:\n{out}");
    }
    // más modell azonos nevű mezője nem érintési pont
    assert!(!out.contains("SignupRequest"), "{out}");
    assert!(!out.contains("Signup.vue"), "{out}");
    assert!(!out.contains(":17 string"), "{out}");
    // minden megvan: nincs ellenőrzőlista-sor, és a kimenet rövid
    assert!(!out.contains("missing:"), "{out}");
    assert!(lines.len() <= 15, "{out}");
}

#[test]
fn field_ends_with_the_missing_checklist() {
    let fixture = Fixture::laravel();
    let out = fixture.run(&["field", "Client.born_on"]);
    assert!(
        out.contains("model     app/Models/Client.php:10 fillable · :18 casts date\n"),
        "{out}"
    );
    assert_eq!(
        out.lines().last().unwrap(),
        "missing: migration column (table clients), validation rule, Resource key (app/Http/Resources/ClientResource.php), factory key (database/factories/ClientFactory.php), TS type Client (resources/js/types/client.ts:1)",
        "{out}"
    );
    // a `$hidden`-ben álló, de nem fillable mező: a `$fillable` is a hiánylistán
    let hidden = fixture.run(&["field", "Client::secret"]);
    assert!(
        hidden.contains("model     app/Models/Client.php:12 hidden\n"),
        "{hidden}"
    );
    assert!(
        hidden
            .lines()
            .last()
            .unwrap()
            .starts_with("missing: migration column (table clients), $fillable, validation rule"),
        "{hidden}"
    );
}

#[test]
fn field_reports_an_unknown_field_and_an_unknown_model_in_one_line() {
    let fixture = Fixture::laravel();
    assert_eq!(
        fixture.run(&["field", "Client.nope"]),
        "Client.nope: no touchpoint found (table clients, model app/Models/Client.php)\nfillable: name, phone, born_on\n"
    );
    // nem modell, és PHP-osztályként sincs a projektben
    assert_eq!(
        fixture.run(&["field", "Order.total"]),
        "class Order not found in the project's PHP files\n"
    );
}

#[test]
fn a_field_that_is_not_a_column_is_called_a_computed_attribute_not_a_missing_list() {
    let fixture = Fixture::laravel_with(&[(
        "resources/js/types/client.ts",
        "export interface Client {\n  id: number;\n  visits: number;\n}\n",
    )]);
    let out = fixture.run(&["field", "Client.visits"]);
    assert!(
        out.contains("not a column of clients (computed / selected attribute?)"),
        "{out}"
    );
    assert!(!out.contains("missing:"), "{out}");
}

const PLAIN_ORDER: &str = r#"<?php
namespace Shop;

class Order
{
    private string $status = 'new';

    public function cancel(): void
    {
        $this->status = 'cancelled';
        $this->history[] = $this->status;
    }
}
"#;

const PLAIN_SERVICE: &str = r#"<?php
namespace Shop;

class Checkout
{
    private string $status = 'open';

    public function close(Order $order): void
    {
        $order->status .= ' (closed)';
        $this->status = 'done';
        unset($order->status);
    }
}
"#;

const CLIENT_CONTROLLER: &str = r#"<?php
namespace App\Http\Controllers;

class ClientController
{
    public function update(Client $client): void
    {
        $client->phone = request('phone');
        $client->save();
    }
}
"#;

#[test]
fn field_works_outside_laravel_and_finds_property_writes() {
    let plain = Fixture::files(&[
        ("src/Order.php", PLAIN_ORDER),
        ("src/Checkout.php", PLAIN_SERVICE),
    ]);
    let out = plain.run(&["field", "Order.status"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "Order.status · class src/Order.php:4 · declared :6 private string · writes 3, reads 1",
        "{out}"
    );
    for expected in [
        "write     src/Order.php:10 cancel =",
        // a `$order` neve az osztályra utal: biztos; a Checkout saját `$this->status`-a kimarad
        "write     src/Checkout.php:10 Checkout::close .= · :12 unset",
        "read      src/Order.php:11 cancel",
    ] {
        assert!(lines.contains(&expected), "missing `{expected}` in:\n{out}");
    }
    assert!(!out.contains(":11 Checkout"), "{out}");
    // ismeretlen osztály: egy sor, és ahol a mező deklarálva van
    assert_eq!(
        plain.run(&["field", "Invoice.status"]),
        "class Invoice not found in the project's PHP files\nstatus is declared in: Checkout (src/Checkout.php:6), Order (src/Order.php:6)\n"
    );
}

#[test]
fn field_lists_the_php_writes_of_a_laravel_model_field() {
    let fixture = Fixture::laravel_with(&[(
        "app/Http/Controllers/ClientController.php",
        CLIENT_CONTROLLER,
    )]);
    let out = fixture.run(&["field", "Client.phone"]);
    assert!(
        out.contains(
            "write     app/Http/Controllers/ClientController.php:8 ClientController::update =\n"
        ),
        "{out}"
    );
}

#[test]
fn field_rejects_a_target_without_a_field() {
    let out = Fixture::laravel().output(&["field", "Client"]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("callgraph field <Class>.<field>"), "{err}");
}

#[test]
fn field_does_not_take_a_longer_named_models_files() {
    let fixture = Fixture::laravel_with(&[
        ("app/Models/Photo.php", PHOTO_MODEL),
        ("app/Models/PhotoAlbum.php", ALBUM_MODEL),
        ("app/Http/Requests/PhotoAlbumRequest.php", ALBUM_REQUEST),
        (
            "app/Http/Resources/ManagePhotoAlbumListResource.php",
            ALBUM_RESOURCE,
        ),
        ("database/factories/PhotoAlbumFactory.php", ALBUM_FACTORY),
        ("resources/js/types/gallery.ts", ALBUM_TYPE),
        ("resources/js/pages/Gallery/Edit.vue", ALBUM_PAGE),
    ]);
    // a `Photo`-nak nincs `title` mezője: a `PhotoAlbum…` fájlok és típusok nem az övéi, az album űrlapja csak
    // szöveg-egyezés — egy sor, nem egy lista
    assert_eq!(
        fixture.run(&["field", "Photo.title"]),
        "Photo.title: no touchpoint found (table photos, model app/Models/Photo.php)\nfillable: path\n"
    );
    // a `PhotoAlbum`-nál ugyanezek biztos érintési pontok (az űrlap a `/photo-albums` route miatt)
    let out = fixture.run(&["field", "PhotoAlbum.title"]);
    let lines: Vec<&str> = out.lines().collect();
    for expected in [
        "PhotoAlbum.title · table photo_albums",
        "model     app/Models/PhotoAlbum.php:9 fillable",
        "rule      app/Http/Requests/PhotoAlbumRequest.php:12 required|string",
        "resource  app/Http/Resources/ManagePhotoAlbumListResource.php:12",
        "factory   database/factories/PhotoAlbumFactory.php:12",
        "frontend  resources/js/pages/Gallery/Edit.vue:6 useForm · :12 v-model form.title",
        "frontend  resources/js/types/gallery.ts:2 type ManagePhotoAlbumListItem",
    ] {
        assert!(lines.contains(&expected), "missing `{expected}` in:\n{out}");
    }
}

#[test]
fn field_follows_ts_type_inheritance_across_files() {
    let fixture = Fixture::laravel_with(&[
        ("resources/js/types/client.ts", TS_TYPE_EXTENDS),
        ("resources/js/types/address.ts", TS_ADDRESS),
    ]);
    let out = fixture.run(&["field", "Client.born_on"]);
    // az örökölt típus tulajdonsága a modellé: biztos találat, és a `Client` típus nem hiányos
    assert!(
        out.contains("frontend  resources/js/types/address.ts:3 type Address\n"),
        "{out}"
    );
    assert_eq!(
        out.lines().last().unwrap(),
        "missing: migration column (table clients), validation rule, Resource key (app/Http/Resources/ClientResource.php), factory key (database/factories/ClientFactory.php)",
        "{out}"
    );
}

#[test]
fn field_recognises_unnamed_migration_columns() {
    let fixture = Fixture::laravel();
    // `$table->id()`: megvan az oszlop, és az `id`-hoz nem vár fillable / szabály / factory-kulcs elemet
    let id = fixture.run(&["field", "Client.id"]);
    for expected in [
        "migration database/migrations/2026_01_01_000000_create_clients_table.php:11 id()\n",
        "resource  app/Http/Resources/ClientResource.php:12\n",
        "frontend  resources/js/pages/Clients/Edit.vue:14 props.client.id\n",
        "frontend  resources/js/types/client.ts:2 type Client\n",
    ] {
        assert!(id.contains(expected), "missing `{expected}` in:\n{id}");
    }
    assert!(!id.contains("missing:"), "{id}");
    // `$table->timestamps()`: `created_at` / `updated_at`
    let created = fixture.run(&["field", "Client.created_at"]);
    assert!(
        created.contains(
            "migration database/migrations/2026_01_01_000000_create_clients_table.php:14 timestamps()\n"
        ),
        "{created}"
    );
    assert_eq!(
        created.lines().last().unwrap(),
        "missing: Resource key (app/Http/Resources/ClientResource.php), TS type Client (resources/js/types/client.ts:1)",
        "{created}"
    );
    // a `signups` tábla nem a modellé, a `deleted_at` oszlop pedig nincs: egy sor
    assert!(
        fixture
            .run(&["field", "Client.deleted_at"])
            .starts_with("Client.deleted_at: no touchpoint found (table clients,"),
    );
}

#[test]
fn field_with_only_text_matches_is_reported_as_not_found() {
    let fixture = Fixture::laravel_with(&[("resources/js/pages/Orders/Index.vue", ORDERS_PAGE)]);
    // a `row.status` más modell mezője (`?`): biztos érintési pont nélkül nincs lista és nincs csupa-hiány sor
    assert_eq!(
        fixture.run(&["field", "Client.status"]),
        "Client.status: no touchpoint found (table clients, model app/Models/Client.php)\nfillable: name, phone, born_on\n"
    );
}

const ACCOUNT_MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Account extends Model
{
    public function contacts()
    {
        return $this->hasMany(Contact::class);
    }

    public function users()
    {
        return $this->hasMany(User::class);
    }
}
";

const CONTACT_MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Contact extends Model
{
    protected $fillable = ['first_name', 'organization_id', 'tags'];
}
";

const USER_MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class User extends Model
{
    protected $fillable = ['first_name'];
}
";

const CONTACTS_CONTROLLER: &str = r"<?php

namespace App\Http\Controllers;

use App\Models\Contact;
use Illuminate\Support\Facades\Auth;
use Illuminate\Support\Facades\Request;

class ContactsController
{
    public function store()
    {
        Auth::user()->account->contacts()->create(Request::validate([
            'first_name' => ['required', 'max:50'],
            'organization_id' => ['nullable'],
            'tags.*' => ['string'],
        ]));
    }

    public function update(Contact $contact)
    {
        $data = Request::validate([
            'organization_id' => ['nullable'],
        ]);
        $contact->update($data);
    }
}
";

const USERS_CONTROLLER: &str = r"<?php

namespace App\Http\Controllers;

use Illuminate\Support\Facades\Auth;
use Illuminate\Support\Facades\Request;

class UsersController
{
    public function store()
    {
        Auth::user()->account->users()->create([
            'first_name' => Request::get('first_name'),
        ]);
    }
}
";

#[test]
fn request_facade_validate_flows_through_relation_chains_to_the_right_model() {
    let project = Fixture::files(&[
        ("composer.json", COMPOSER),
        ("app/Models/Account.php", ACCOUNT_MODEL),
        ("app/Models/Contact.php", CONTACT_MODEL),
        ("app/Models/User.php", USER_MODEL),
        (
            "app/Http/Controllers/ContactsController.php",
            CONTACTS_CONTROLLER,
        ),
        ("app/Http/Controllers/UsersController.php", USERS_CONTROLLER),
    ]);
    let out = project.run(&["field", "Contact.first_name"]);
    assert!(
        out.contains("request   ContactsController::store L14 Request::validate()['first_name']"),
        "{out}"
    );
    assert!(out.contains("contacts()->create[first_name]"), "{out}");
    // a `users()` reláció User-t ad: nem a Contact érintési pontja
    assert!(!out.contains("UsersController"), "{out}");
    assert!(!out.contains("validation rule"), "{out}");
    let out = project.run(&["field", "Contact.organization_id"]);
    assert!(out.contains("ContactsController::store L15"), "{out}");
    assert!(out.contains("$contact->update[organization_id]"), "{out}");
    assert!(!out.contains('?'), "{out}");
    let out = project.run(&["field", "Contact.tags"]);
    assert!(out.contains("contacts()->create[tags]"), "{out}");
    let out = project.run(&["field", "User.first_name"]);
    assert!(out.contains("users()->create[first_name]"), "{out}");
    assert!(!out.contains("ContactsController::store L14"), "{out}");
}
