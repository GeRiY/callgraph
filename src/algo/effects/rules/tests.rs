use super::*;

fn php(text: &str, category: &str) -> Option<(Effect, bool)> {
    classify(text, category, Family::Php).map(|v| (v.effect, v.guess))
}

#[test]
fn eloquent_writes_and_reads_need_a_model_receiver() {
    assert_eq!(
        php("App\\Models\\Order::create", "model_use"),
        Some((Effect::DbWrite, false))
    );
    assert_eq!(
        php("App\\Models\\Order::save", "model_use"),
        Some((Effect::DbWrite, false))
    );
    assert_eq!(
        php("App\\Models\\Order::where", "model_use"),
        Some((Effect::DbRead, false))
    );
    // a nem modell-osztály `create`-je nem adatbázis-írás
    assert_eq!(php("App\\Support\\Maker::create", "external_call"), None);
    // `Models` névtér kategória nélkül is modell
    assert_eq!(
        php("App\\Models\\Order::delete", "external_call"),
        Some((Effect::DbWrite, false))
    );
}

#[test]
fn a_write_on_a_relation_or_builder_chain_is_a_db_write() {
    for class in [
        "Illuminate\\Database\\Eloquent\\Relations\\HasMany",
        "Illuminate\\Database\\Eloquent\\Relations\\BelongsToMany",
        "Illuminate\\Database\\Eloquent\\Builder",
    ] {
        for verb in ["create", "save", "sync", "attach", "updateOrCreate"] {
            assert_eq!(
                php(&format!("{class}::{verb}"), "external_call"),
                Some((Effect::DbWrite, false)),
                "{class}::{verb}"
            );
        }
    }
    // a reláción hívott olvasás nem írás; nem relációs vendor-osztály `create`-je sem
    assert_eq!(
        php(
            "Illuminate\\Database\\Eloquent\\Relations\\HasMany::first",
            "external_call"
        ),
        None
    );
    assert_eq!(
        php("Illuminate\\Support\\Collection::create", "external_call"),
        None
    );
}
#[test]
fn facades_and_functions_are_classified() {
    let cases = [
        ("Illuminate\\Support\\Facades\\DB::table", Effect::DbRead),
        ("DB::insert", Effect::DbWrite),
        ("Illuminate\\Support\\Facades\\Mail::to", Effect::Mail),
        ("Notification::send", Effect::Mail),
        ("Illuminate\\Support\\Facades\\Http::post", Effect::Http),
        ("GuzzleHttp\\Client::request", Effect::Http),
        (
            "Illuminate\\Http\\Client\\PendingRequest::post",
            Effect::Http,
        ),
        (
            "Illuminate\\Http\\Client\\PendingRequest::get",
            Effect::Http,
        ),
        (
            "Illuminate\\Support\\Facades\\Cache::remember",
            Effect::Cache,
        ),
        ("Storage::put", Effect::Files),
        ("File::delete", Effect::Files),
        ("Log::info", Effect::Log),
        ("Bus::dispatch", Effect::Queue),
        ("Event::dispatch", Effect::Event),
        ("event", Effect::Event),
        ("dispatch", Effect::Queue),
        ("cache", Effect::Cache),
        ("logger", Effect::Log),
        ("file_put_contents", Effect::Files),
        ("curl_exec", Effect::Http),
        ("App\\Models\\User::notify", Effect::Mail),
    ];
    for (text, effect) in cases {
        assert_eq!(php(text, "external_call"), Some((effect, false)), "{text}");
    }
    // egy önálló, ismeretlen függvény nem hatás
    assert_eq!(php("array_map", "native_php"), None);
    assert_eq!(php("File::exists", "external_call"), None);
}

#[test]
fn dispatch_follows_the_namespace_of_the_class() {
    assert_eq!(
        php("App\\Events\\BookLoaned::dispatch", "external_call"),
        Some((Effect::Event, false))
    );
    assert_eq!(
        php("App\\Jobs\\BuildDigest::dispatch", "external_call"),
        Some((Effect::Queue, false))
    );
    assert_eq!(php("App\\Support\\Thing::dispatch", "external_call"), None);
}

#[test]
fn instantiated_classes_count_by_namespace_only_weakly() {
    let verdict = classify("App\\Mail\\OrderConfirmation", "instantiation", Family::Php).unwrap();
    assert_eq!(verdict.effect, Effect::Mail);
    assert!(verdict.class_only && !verdict.guess);
    let event = classify("App\\Events\\OrderPlaced", "instantiation", Family::Php).unwrap();
    assert_eq!(event.effect, Effect::Event);
    assert_eq!(php("App\\Services\\Thing", "instantiation"), None);
}

#[test]
fn unknown_receiver_write_verbs_are_guesses() {
    assert_eq!(
        php("?::save", "external_call"),
        Some((Effect::DbWrite, true))
    );
    assert_eq!(
        php("?::delete", "external_call"),
        Some((Effect::DbWrite, true))
    );
    assert_eq!(
        php("?::dispatch", "external_call"),
        Some((Effect::Queue, true))
    );
    assert_eq!(
        php("?::notify", "external_call"),
        Some((Effect::Mail, true))
    );
    assert_eq!(php("?::get", "external_call"), None);
    // a nem PHP-nyelvekben az ismeretlen fogadó nem ad hatást
    assert_eq!(classify("?::save", "external_call", Family::Other), None);
}

#[test]
fn js_rules_cover_http_emit_storage_and_navigation() {
    let js = |text: &str, category: &str| {
        classify(text, category, Family::Js).map(|verdict| verdict.effect)
    };
    assert_eq!(js("fetch", "native_js"), Some(Effect::Http));
    assert_eq!(js("axios.post", "external_call"), Some(Effect::Http));
    assert_eq!(js("api.get", "http_call"), Some(Effect::Http));
    assert_eq!(js("$emit", "vue_emit"), Some(Effect::Emit));
    assert_eq!(
        js("localStorage.setItem", "native_js"),
        Some(Effect::Storage)
    );
    assert_eq!(js("router.push", "external_call"), Some(Effect::Navigate));
    assert_eq!(js("items.map", "native_js"), None);
}

#[test]
fn http_response_methods_are_not_effects_and_the_db_chain_helpers_work() {
    assert_eq!(
        php(
            "Illuminate\\Support\\Facades\\Http::failed",
            "external_call"
        ),
        None
    );
    assert_eq!(php("Http::json", "external_call"), None);
    // a kérés-építő beállító metódusai és a válasz metódusai nem hatás
    assert_eq!(
        php(
            "Illuminate\\Http\\Client\\PendingRequest::timeout",
            "external_call"
        ),
        None
    );
    assert_eq!(
        php(
            "Illuminate\\Http\\Client\\PendingRequest::json",
            "external_call"
        ),
        None
    );
    assert_eq!(
        php("Http::post", "external_call"),
        Some((Effect::Http, false))
    );
    assert_eq!(
        php("Http::pool", "external_call"),
        Some((Effect::Http, false))
    );
    assert!(is_db_table("Illuminate\\Support\\Facades\\DB::table"));
    assert!(!is_db_table("DB::select"));
    assert_eq!(
        db_chain_write("?::insertGetId").as_deref(),
        Some("insertgetid")
    );
    assert_eq!(db_chain_write("?::get"), None);
    assert_eq!(db_chain_write("DB::insert"), None);
}

#[test]
fn families_follow_the_extension_and_labels_drop_namespaces() {
    assert_eq!(family_of("app/X.php"), Family::Php);
    assert_eq!(family_of("a/b.vue"), Family::Js);
    assert_eq!(family_of("src/x.rs"), Family::Rust);
    assert_eq!(family_of("tools/x.PY"), Family::Python);
    assert_eq!(family_of("cmd/main.go"), Family::Go);
    assert_eq!(family_of("App/View.swift"), Family::Other);
    // a szabály nélküli nyelv kiterjesztése a „nincs szabály” sorhoz (Windows-úttal is)
    assert_eq!(
        unruled_extension("C:\\p\\App\\View.SWIFT").as_deref(),
        Some(".swift")
    );
    assert_eq!(unruled_extension("src/x.rs"), None);
    assert_eq!(unruled_extension("Makefile"), None);
    assert_eq!(unruled_extension("dir.v2/.hidden"), None);
    assert_eq!(
        display("Illuminate\\Support\\Facades\\Mail::to"),
        "Mail::to"
    );
    assert_eq!(display("App\\Mail\\OrderConfirmation"), "OrderConfirmation");
    assert_eq!(display("event"), "event()");
    assert_eq!(display("?::save"), "?::save");
    assert_eq!(display("axios.post"), "axios.post");
}

#[test]
fn python_rules_cover_files_http_db_exec_and_log() {
    let py =
        |text: &str| classify(text, "external_call", Family::Python).map(|v| (v.effect, v.guess));
    // a modul nevével hívott cél biztos
    for (text, effect) in [
        ("open", Effect::Files),
        ("os.remove", Effect::Files),
        ("shutil.rmtree", Effect::Files),
        ("requests.post", Effect::Http),
        ("httpx.get", Effect::Http),
        ("urllib.request.urlopen", Effect::Http),
        ("subprocess.run", Effect::Exec),
        ("subprocess.Popen", Effect::Exec),
        ("os.system", Effect::Exec),
        ("logging.info", Effect::Log),
        ("Order.objects.create", Effect::DbWrite),
        ("Order.objects.filter", Effect::DbRead),
    ] {
        assert_eq!(py(text), Some((effect, false)), "{text}");
    }
    // csak a változó neve jelez: bizonytalan
    for (text, effect) in [
        ("session.commit", Effect::DbWrite),
        ("self.session.add", Effect::DbWrite),
        ("cursor.execute", Effect::DbWrite),
        ("session.query", Effect::DbRead),
        ("logger.warning", Effect::Log),
        ("self.logger.info", Effect::Log),
        ("p.write_bytes", Effect::Files),
        (".write_text", Effect::Files),
        ("order.save", Effect::DbWrite),
    ] {
        assert_eq!(py(text), Some((effect, true)), "{text}");
    }
    // nem hatás: kiírás, a kliens építése, tetszőleges objektum metódusa, a saját `save`
    for text in [
        "print",
        "httpx.Client",
        "builder.finish",
        "exporter.write",
        "json.dump",
        "self.save",
        "os.getenv",
        "Order.objects.none",
    ] {
        assert_eq!(py(text), None, "{text}");
    }
}

#[test]
fn rust_rules_cover_files_http_db_exec_and_log() {
    let rs = |text: &str| classify(text, "native_rust", Family::Rust).map(|v| (v.effect, v.guess));
    for (text, effect) in [
        ("std::fs::write", Effect::Files),
        ("std::fs::read_to_string", Effect::Files),
        ("fs::rename", Effect::Files),
        ("tokio::fs::remove_file", Effect::Files),
        ("std::fs::File::create", Effect::Files),
        ("std::fs::OpenOptions::new", Effect::Files),
        ("std::process::Command::new", Effect::Exec),
        ("tokio::process::Command::new", Effect::Exec),
        ("reqwest::get", Effect::Http),
        ("reqwest::Client::post", Effect::Http),
        ("reqwest::blocking::get", Effect::Http),
        ("diesel::insert_into", Effect::DbWrite),
        ("log::info!", Effect::Log),
        ("tracing::warn!", Effect::Log),
        ("error!", Effect::Log),
    ] {
        assert_eq!(rs(text), Some((effect, false)), "{text}");
    }
    // fel nem oldott import, vagy az SQL szövegétől függő hatás: bizonytalan
    for (text, effect) in [
        ("File::create", Effect::Files),
        ("Command::new", Effect::Exec),
        ("sqlx::query", Effect::DbWrite),
        ("sqlx::query_as", Effect::DbWrite),
        ("sqlx::query!", Effect::DbWrite),
    ] {
        assert_eq!(rs(text), Some((effect, true)), "{text}");
    }
    for text in [
        "clap::Command::new",
        "reqwest::Client::new",
        "?::status",
        "?::execute",
        "write_all",
        "println!",
        "format!",
        "store::save",
        "std::fs::metadata",
    ] {
        assert_eq!(rs(text), None, "{text}");
    }
    // a címke az út utolsó két tagja
    assert_eq!(label_of("std::fs::write", Family::Rust), "fs::write");
    assert_eq!(
        label_of("std::process::Command::new", Family::Rust),
        "Command::new"
    );
    assert_eq!(label_of("log::info!", Family::Rust), "log::info!");
    assert_eq!(label_of("os.WriteFile", Family::Go), "os.WriteFile");
    assert_eq!(label_of("open", Family::Python), "open()");
}

#[test]
fn go_rules_cover_files_http_db_exec_and_log() {
    let go = |text: &str| classify(text, "native_go", Family::Go).map(|v| (v.effect, v.guess));
    for (text, effect) in [
        ("os.WriteFile", Effect::Files),
        ("os.Create", Effect::Files),
        ("os.MkdirAll", Effect::Files),
        ("ioutil.WriteFile", Effect::Files),
        ("http.Get", Effect::Http),
        ("http.NewRequest", Effect::Http),
        ("exec.Command", Effect::Exec),
        ("log.Printf", Effect::Log),
        ("slog.Info", Effect::Log),
    ] {
        assert_eq!(go(text), Some((effect, false)), "{text}");
    }
    for (text, effect) in [
        ("s.db.Exec", Effect::DbWrite),
        ("tx.Exec", Effect::DbWrite),
        ("db.Query", Effect::DbRead),
        ("db.QueryRow", Effect::DbRead),
        ("client.Do", Effect::Http),
        ("http.DefaultClient.Do", Effect::Http),
        ("io.WriteString", Effect::Files),
        ("logger.Infof", Effect::Log),
    ] {
        assert_eq!(go(text), Some((effect, true)), "{text}");
    }
    // nem hatás: kiszolgáló-regisztráció, környezet, kiírás, a kérés URL-jének `Query()`-je
    for text in [
        "http.HandleFunc",
        "os.Getenv",
        "fmt.Println",
        "r.URL.Query",
        "cmd.Run",
        "sql.Open",
        "main",
    ] {
        assert_eq!(go(text), None, "{text}");
    }
}

#[test]
fn unresolved_object_methods_are_not_followed_only_in_python_and_go() {
    assert!(unfollowed_method(
        "builder.finish",
        "external_call",
        Family::Python
    ));
    assert!(unfollowed_method("cmd.Run", "external_call", Family::Go));
    // beépített / szabványkönyvtári hívás, pont nélküli név, más nyelv: nem
    assert!(!unfollowed_method(
        "exporter.write",
        "native_python",
        Family::Python
    ));
    assert!(!unfollowed_method(
        "helper",
        "external_call",
        Family::Python
    ));
    assert!(!unfollowed_method("api.get", "external_call", Family::Js));
    assert!(!unfollowed_method("?::arg", "external_call", Family::Rust));
}

#[test]
fn vendor_classes_relation_terminals_and_client_verbs() {
    assert_eq!(
        vendor_class("Acme\\Sdk\\Client::table", Family::Php),
        Some("Acme\\Sdk\\Client")
    );
    assert_eq!(
        vendor_class("\\Acme\\Sdk\\Client::table", Family::Php),
        Some("Acme\\Sdk\\Client")
    );
    // a keretrendszer magja, a névtér nélküli osztály, az ismeretlen fogadó, a `new X` és a függvény nem az
    for text in [
        "Illuminate\\Http\\Request::input",
        "DateTime::format",
        "?::query",
        "Acme\\Sdk\\Client",
        "strlen",
    ] {
        assert_eq!(vendor_class(text, Family::Php), None, "{text}");
    }
    assert_eq!(vendor_class("Acme\\Sdk\\Client::table", Family::Js), None);
    assert!(relation_terminal("?::count"));
    assert!(relation_terminal(
        "Illuminate\\Database\\Eloquent\\Relations\\HasMany::doesntExist"
    ));
    assert!(!relation_terminal("?::where"));
    // kliens-nevű vendor-osztály kérés-igéje: http, találgatásként
    assert_eq!(
        php("Acme\\Sdk\\BillingApi::post", "external_call"),
        Some((Effect::Http, true))
    );
    assert_eq!(
        php("Acme\\Sdk\\HttpGateway::send", "external_call"),
        Some((Effect::Http, true))
    );
    // nem kérés-ige, vagy nem kliens-nevű osztály: nincs besorolás
    assert_eq!(
        php("Acme\\Sdk\\BillingApi::describe", "external_call"),
        None
    );
    assert_eq!(php("Acme\\Sdk\\Ledger::post", "external_call"), None);
    // a Guzzle-kliens szabálya biztos marad
    assert_eq!(
        php("GuzzleHttp\\Client::get", "external_call"),
        Some((Effect::Http, false))
    );
}

#[test]
fn the_orm_base_methods_are_db_effects() {
    // `parent::save(..)` egy modell felülírásában: a keretrendszer ősére oldódik fel
    assert_eq!(
        php(
            "Illuminate\\Database\\Eloquent\\Model::save",
            "framework_use"
        ),
        Some((Effect::DbWrite, false))
    );
    assert_eq!(
        php(
            "\\Illuminate\\Database\\Eloquent\\Model::forceDelete",
            "framework_use"
        ),
        Some((Effect::DbWrite, false))
    );
    assert_eq!(
        php(
            "Illuminate\\Foundation\\Auth\\User::delete",
            "framework_use"
        ),
        Some((Effect::DbWrite, false))
    );
    assert_eq!(
        php(
            "Illuminate\\Database\\Eloquent\\Model::refresh",
            "framework_use"
        ),
        Some((Effect::DbRead, false))
    );
    // az ős más metódusa és más keretrendszer-osztály nem hatás
    assert_eq!(
        php(
            "Illuminate\\Database\\Eloquent\\Model::toArray",
            "framework_use"
        ),
        None
    );
    assert_eq!(
        php("Illuminate\\Support\\Collection::push", "framework_use"),
        None
    );
    assert!(orm_base_write(
        "Illuminate\\Database\\Eloquent\\Model::save",
        "save"
    ));
    assert!(!orm_base_write(
        "Illuminate\\Database\\Eloquent\\Model::save",
        "delete"
    ));
    assert!(!orm_base_write("?::save", "save"));
    assert!(orm_write_name("forceDelete"));
    assert!(!orm_write_name("find"));
}
