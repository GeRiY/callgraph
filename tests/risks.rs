//! `show <mappa> --format risks` és a `field` mass-assignable sora: egy Laravel-fixture másolata + egy jogosultság nélküli,
//! tömegesen értékadó controller; a fixtúrát nem módosítjuk.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

fn unique_dir() -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("callgraph-risks-{id}-{}-{n}", std::process::id()))
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

impl Project {
    fn laravel(extra: &[(&str, &str)]) -> Self {
        let root = unique_dir();
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/web/laravel_app"),
            &root,
        );
        for (path, text) in extra {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ROUTES: &str = "<?php

use App\\Http\\Controllers\\InvoiceController;
use Illuminate\\Support\\Facades\\Route;

Route::post('invoices', [InvoiceController::class, 'store'])->middleware('auth');
Route::put('invoices/{invoice}', [InvoiceController::class, 'update'])->middleware('can:update,invoice');
Route::delete('invoices/{invoice}', [InvoiceController::class, 'destroy']);
";

const CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Models\\Invoice;
use Illuminate\\Http\\Request;

class InvoiceController
{
    public function store(Request $request)
    {
        return Invoice::create($request->all());
    }

    public function update(Request $request, Invoice $invoice)
    {
        Invoice::create($request->only(['title']));
        return $invoice;
    }

    public function destroy(Invoice $invoice)
    {
        $this->authorize('delete', $invoice);
        Invoice::create(['title' => 'gone']);
    }
}
";

const MODEL: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class Invoice extends Model
{
}
";

const MIGRATION: &str = "<?php

use Illuminate\\Database\\Migrations\\Migration;
use Illuminate\\Database\\Schema\\Blueprint;
use Illuminate\\Support\\Facades\\Schema;

return new class extends Migration {
    public function up(): void
    {
        Schema::create('invoices', function (Blueprint $table) {
            $table->id();
            $table->string('title');
            $table->boolean('is_admin')->default(false);
            $table->string('role')->nullable();
            $table->timestamps();
        });
    }
};
";

fn invoices() -> Project {
    Project::laravel(&[
        ("routes/api.php", ROUTES),
        ("app/Http/Controllers/InvoiceController.php", CONTROLLER),
        ("app/Models/Invoice.php", MODEL),
        (
            "database/migrations/2024_01_01_000000_create_invoices_table.php",
            MIGRATION,
        ),
    ])
}

#[test]
fn the_risks_view_lists_the_unauthorized_write_and_the_mass_assignment() {
    let out = invoices().run(&["show", ".", "--format", "risks"]);
    assert!(out.starts_with("risks · "), "{out}");
    assert!(
        out.contains("authz: auth/verified middleware counts as authentication only"),
        "{out}"
    );
    assert!(
        out.contains("⚠ authz  POST /api/invoices")
            && out.contains(
                "InvoiceController@store → db write Invoice::create  (no authorization on any path)"
            ),
        "{out}"
    );
    assert!(
        out.contains("⚠ mass-assign  InvoiceController@store L12 Invoice::create($request->all()) — Invoice: no $fillable (cols: is_admin, role)"),
        "{out}"
    );
    // a `can:` middleware-es és a `$this->authorize`-os route nem találat; a `->only([..])` sem
    assert!(!out.contains("PUT /api/invoices"), "{out}");
    assert!(!out.contains("DELETE /api/invoices"), "{out}");
    assert!(!out.contains("only(") && !out.contains("'gone'"), "{out}");
    assert!(!out.contains('\\'), "{out}");
    assert!(out.lines().count() <= 25, "{out}");
}

#[test]
fn the_output_is_stable_across_runs() {
    let project = invoices();
    let first = project.run(&["show", ".", "--format", "risks"]);
    let again = project.run(&["show", ".", "--format", "risks"]);
    assert_eq!(first, again);
}

#[test]
fn a_scope_without_the_controller_has_no_findings_of_it() {
    let out = invoices().run(&["show", "app/Models", "--format", "risks"]);
    assert!(!out.contains("InvoiceController"), "{out}");
}

#[test]
fn field_names_the_unfiltered_write_that_makes_the_column_assignable() {
    let out = invoices().run(&["field", "Invoice.is_admin"]);
    assert!(
        out.contains(
            "mass-assignable: InvoiceController::store L12 Invoice::create($request->all())"
        ),
        "{out}"
    );
}

/// A tárolt (szűkített) gráf a hívás-argumentumokat eldobja: a `$this->user` → szolgáltatás → privát metódus lánc
/// gazdája a forrásból is kiderül. (A kézzel épített egységteszt-gráfok ezt nem fedik le.)
#[test]
fn the_current_user_passed_through_services_is_self_scoped_in_the_stored_graph() {
    let routes = "<?php

use App\\Http\\Controllers\\ProfileController;
use Illuminate\\Support\\Facades\\Route;

Route::put('me', [ProfileController::class, 'update'])->middleware('auth');
Route::post('me/themes', [ProfileController::class, 'theme'])->middleware('auth');
Route::put('users/{user}', [ProfileController::class, 'other'])->middleware('auth');
";
    let controller = "<?php

namespace App\\Http\\Controllers;

use App\\Models\\User;
use App\\Services\\UserService;
use Illuminate\\Contracts\\Auth\\Authenticatable;
use Illuminate\\Http\\Request;

class ProfileController
{
    public function __construct(
        private readonly UserService $userService,
        private readonly Authenticatable $user,
    ) {}

    public function update(Request $request)
    {
        return $this->userService->updateOwnProfile($this->user, $request->toDto());
    }

    public function theme(Request $request)
    {
        return response($this->userService->createTheme(
            $this->user,
            $request->name,
        ));
    }

    public function other(Request $request, User $user)
    {
        return $this->userService->updateOwnProfile($user, $request->toDto());
    }
}
";
    let service = "<?php

namespace App\\Services;

use App\\Models\\User;

class UserService
{
    public function updateOwnProfile(User $user, object $dto): User
    {
        $this->applyUpdate($user, $dto, keepCurrentEmail: false);

        return $user->refresh();
    }

    private function applyUpdate(User $user, object $dto, bool $keepCurrentEmail): void
    {
        $user->update(['name' => $dto->name]);
    }

    public function createTheme(User $owner, string $name): void
    {
        $owner->save();
    }
}
";
    let user = "<?php

    namespace App\\Models;

    use Illuminate\\Database\\Eloquent\\Model;

    class User extends Model
    {
    }
    ";
    let project = Project::laravel(&[
        ("app/Models/User.php", user),
        ("routes/api.php", routes),
        ("app/Http/Controllers/ProfileController.php", controller),
        ("app/Services/UserService.php", service),
    ]);
    let out = project.run(&["show", ".", "--format", "risks", "--full"]);
    assert!(
        out.contains("self  PUT /api/me ProfileController@update"),
        "{out}"
    );
    assert!(
        out.contains("self  POST /api/me/themes ProfileController@theme"),
        "{out}"
    );
    assert!(out.contains("authz  PUT /api/users/{user}"), "{out}");
}
