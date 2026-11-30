//! A `field` nézet PHP-oldala: a modell-osztály (tábla, `$fillable` / `$guarded` / `$hidden` / casts / accessor), a
//! migrációk oszlopa a modell táblájában, a validációs szabályok (`rule_sources`), az API Resource kulcsai és a
//! factory / seeder kulcsai. Szövegből dolgozik, megjegyzés-mentes forráson (a bájt-helyek és a sorok megmaradnak);
//! ami nem értelmezhető, kimarad — soha nem hiba.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::{Hit, Site, files_under, find_word, line_of, rel_path};
use crate::core::srcscan::{self, Dialect};
use crate::packages::frameworks::laravel::{plural, rule_sources, snake};

/// A modell-fájlt ezekben a mappákban keressük, ha nincs a szokott helyén.
const MODEL_DIRS: [&str; 3] = ["app", "Modules", "src"];
/// Az oszlop-hívás további argumentumaiból (`string('x', 50)`) legfeljebb ennyi karakter.
const MAX_ARGS: usize = 24;

/// A modell-osztály a mező szemszögéből.
pub(super) struct ModelInfo {
    /// A modell fájlja a gyökérhez relatívan.
    pub file: String,
    /// A tábla: a `$table` / `#[Table]` értéke, különben a konvenció (`WorkOrder` → `work_orders`).
    pub table: String,
    /// A mező helyei a modellben (sor szerint).
    pub sites: Vec<Site>,
    /// A `$fillable` / `#[Fillable]` mezőnevei; `None`: a modellnek nincs ilyen listája.
    pub fillable: Option<Vec<String>>,
    /// A mező szerepel-e a fillable listában.
    pub listed: bool,
}

/// A `'mező'` / `"mező"` literál.
fn quoted(field: &str) -> Regex {
    Regex::new(&format!(r#"['"]{}['"]"#, regex::escape(field))).expect("valid regex")
}

/// A `'mező' =>` tömbkulcs.
fn key(field: &str) -> Regex {
    Regex::new(&format!(r#"['"]{}['"]\s*=>"#, regex::escape(field))).expect("valid regex")
}

/// `due_date` → `DueDate` (a Laravel `Str::studly`-je az aláhúzásokra).
pub(super) fn studly(name: &str) -> String {
    name.split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect()
}

/// `due_date` → `dueDate`, `WorkOrder` → `workOrder`.
pub(super) fn camel(name: &str) -> String {
    let studly = studly(name);
    let mut chars = studly.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// A fájl a modellhez tartozik-e: a neve tartalmazza a modell nevét (`StoreClientRequest`), vagy a szövege egész
/// szóként hivatkozik rá (`Client::`, `use App\Models\Client;`).
fn related(model: &str, stem: &str, text: &str) -> bool {
    stem.contains(model) || find_word(text, model, 0).is_some()
}

fn stem_of(path: &Path) -> &str {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
}

/// A modell fájlja és szövege: `app/Models/<Modell>.php`, `app/<Modell>.php`, különben az első ilyen nevű fájl, ami
/// az osztályt deklarálja.
fn model_file(root: &Path, model: &str) -> Option<(PathBuf, String)> {
    let class = Regex::new(&format!(r"\bclass\s+{}\b", regex::escape(model))).ok()?;
    let name = format!("{model}.php");
    let direct = [
        root.join("app/Models").join(&name),
        root.join("app").join(&name),
    ];
    let walked = MODEL_DIRS
        .iter()
        .flat_map(|dir| files_under(&root.join(dir), &["php"]))
        .filter(|path| path.file_name().and_then(|n| n.to_str()) == Some(name.as_str()));
    direct.into_iter().chain(walked).find_map(|path| {
        let text = crate::io::read_source_lossy(&path).ok()?;
        class.is_match(&text).then_some((path, text))
    })
}

/// A cast típusa a kulcs után (`=> 'datetime'`, `=> Status::class`); nem kulcs (nincs `=>`): `None`.
fn cast_type(rest: &str) -> Option<String> {
    static VALUE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*=>\s*([^,\n\]]+)").expect("valid regex"));
    let value = VALUE.captures(rest)?.get(1)?.as_str().trim();
    Some(value.trim_matches(['\'', '"']).to_owned())
}

/// A lista string-literál elemei (a fillable mezőnevei).
fn names(body: &str) -> Vec<String> {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"['"](\w+)['"]"#).expect("valid regex"));
    NAME.captures_iter(body)
        .map(|found| found[1].to_owned())
        .collect()
}

/// A mező accessorai / mutatorai: `getPhoneAttribute()`, `setPhoneAttribute()` és az `Attribute`-ot adó `phone()`.
fn accessors(clean: &str, field: &str) -> Vec<Site> {
    let pattern = format!(
        r"function\s+((?:get|set){}Attribute)\s*\(|function\s+({})\s*\([^)]*\)\s*:\s*[\w\\]*Attribute\b",
        regex::escape(&studly(field)),
        regex::escape(&camel(field))
    );
    let Ok(accessor) = Regex::new(&pattern) else {
        return Vec::new();
    };
    accessor
        .captures_iter(clean)
        .filter_map(|found| {
            let label = match (found.get(1), found.get(2)) {
                (Some(name), _) => format!("{}()", name.as_str()),
                (None, Some(name)) => format!("Attribute {}()", name.as_str()),
                (None, None) => return None,
            };
            Some(Site {
                line: line_of(clean, found.get(0)?.start()),
                label,
                unsure: false,
            })
        })
        .collect()
}

/// A modell (`model`: rövid osztálynév) a mező (`field`) helyeivel; ha a modell-fájl nincs meg, `None`.
pub(super) fn model(root: &Path, model: &str, field: &str) -> Option<ModelInfo> {
    static TABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\$table\s*=\s*['"]([^'"]+)['"]|#\[Table\(\s*(?:name:\s*)?['"]([^'"]+)['"]"#)
            .expect("valid regex")
    });
    // a property-lista (`$fillable = [`), az attribútum (`#[Fillable(`) és a `casts()` metódus törzse: a találat
    // utolsó karaktere mindig a nyitó zárójel
    static LIST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\$(fillable|guarded|hidden|visible|appends|casts)\s*=\s*\[|#\[(Fillable|Guarded|Hidden|Visible|Appends)\s*\(|function\s+(casts)\s*\([^)]*\)[^{;]*\{",
        )
        .expect("valid regex")
    });
    let (path, text) = model_file(root, model)?;
    let clean = srcscan::strip_comments(&text, Dialect::Php);
    let table = TABLE
        .captures(&clean)
        .and_then(|found| found.get(1).or_else(|| found.get(2)))
        .map_or_else(|| plural(&snake(model)), |name| name.as_str().to_owned());
    let quoted = quoted(field);
    let mut sites = Vec::new();
    let mut fillable: Option<Vec<String>> = None;
    let mut listed = false;
    for found in LIST.captures_iter(&clean) {
        let Some(all) = found.get(0) else {
            continue;
        };
        let name = found
            .get(1)
            .or_else(|| found.get(2))
            .or_else(|| found.get(3))
            .map_or("", |name| name.as_str())
            .to_ascii_lowercase();
        let open = all.end() - 1;
        let Some(close) = srcscan::matching(&clean, open, clean.len(), Dialect::Php) else {
            continue;
        };
        let body = &clean[open..close];
        if name == "fillable" {
            fillable.get_or_insert_with(Vec::new).extend(names(body));
        }
        let hit = if name == "casts" {
            // a castnál csak a kulcs számít (`'phone' => ..`), az érték nem
            quoted.find_iter(body).find_map(|at| {
                let ty = cast_type(&body[at.end()..])?;
                Some((at.start(), format!("casts {ty}")))
            })
        } else {
            quoted.find(body).map(|at| (at.start(), name.clone()))
        };
        let Some((at, label)) = hit else {
            continue;
        };
        listed |= name == "fillable";
        sites.push(Site {
            line: line_of(&clean, open + at),
            label,
            unsure: false,
        });
    }
    sites.extend(accessors(&clean, field));
    sites.sort_by_key(|site| site.line);
    Some(ModelInfo {
        file: rel_path(root, &path),
        table,
        sites,
        fillable,
        listed,
    })
}

/// A mező oszlopa a `table` tábla migrációiban (`Schema::create` / `Schema::table` törzsében a
/// `$table->típus('mező', ..)` hívás): fájlonként egy találat, a címke az oszlop típusa (`string(50) nullable`). A
/// `drop…` hívások kimaradnak (jellemzően a `down()` párja).
pub(super) fn migrations(root: &Path, table: &str, field: &str) -> Vec<Hit> {
    static SCHEMA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"Schema::(?:connection\([^)]*\)->)?(?:create|table)\s*(\()\s*['"]([^'"]+)['"]"#,
        )
        .expect("valid regex")
    });
    let Ok(column) = Regex::new(&format!(
        r#"\$table\s*->\s*(\w+)\(\s*['"]{}['"]\s*,?\s*([^)]*)\)"#,
        regex::escape(field)
    )) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for path in files_under(&root.join("database/migrations"), &["php"]) {
        let Ok(text) = crate::io::read_source_lossy(&path) else {
            continue;
        };
        if !text.contains(field) || !text.contains(table) {
            continue;
        }
        let clean = srcscan::strip_comments(&text, Dialect::Php);
        let mut sites = Vec::new();
        for call in SCHEMA.captures_iter(&clean) {
            let (Some(paren), Some(name)) = (call.get(1), call.get(2)) else {
                continue;
            };
            if name.as_str() != table {
                continue;
            }
            let open = paren.start();
            let Some(close) = srcscan::matching(&clean, open, clean.len(), Dialect::Php) else {
                continue;
            };
            let body = &clean[open..close];
            for found in column.captures_iter(body) {
                let (Some(all), Some(method)) = (found.get(0), found.get(1)) else {
                    continue;
                };
                if method.as_str().starts_with("drop") {
                    continue;
                }
                let mut label = method.as_str().to_owned();
                let args = found.get(2).map_or("", |args| args.as_str().trim());
                if !args.is_empty() {
                    let short: String = args.chars().take(MAX_ARGS).collect();
                    let _ = write!(label, "({short})");
                }
                // a lánc vége a `;`-ig: a `->nullable()` módosító a típus mellé kerül
                let tail = body[all.end()..].split(';').next().unwrap_or("");
                if tail.contains("nullable(") {
                    label.push_str(" nullable");
                }
                sites.push(Site {
                    line: line_of(&clean, open + all.start()),
                    label,
                    unsure: false,
                });
            }
        }
        if !sites.is_empty() {
            hits.push(Hit {
                file: rel_path(root, &path),
                sites,
            });
        }
    }
    hits
}

/// Az `app/` találatai: validációs szabályok és API Resource kulcsok.
pub(super) struct AppHits {
    pub rules: Vec<Hit>,
    pub resources: Vec<Hit>,
    /// A `<Modell>Resource` fájlja, ha létezik, de a mező kulcsa nincs benne.
    pub resource_gap: Option<String>,
}

/// A fájl validációs forrásaiban a mező szabályai (a beágyazott `x.mező` kulcs is); a címke a szabály-lánc, nem
/// `rules()` metódusnál a metódus nevével.
fn rule_sites(text: &str, field: &str, unsure: bool) -> Vec<Site> {
    let nested = format!(".{field}");
    let mut sites = Vec::new();
    for source in rule_sources(text) {
        for rule in &source.fields {
            if rule.field != field && !rule.field.ends_with(&nested) {
                continue;
            }
            let mut label = if rule.rules.is_empty() {
                "rule".to_owned()
            } else {
                rule.rules.clone()
            };
            if !source.is_class_level() && !source.is_top() && source.method != "rules" {
                let _ = write!(label, " in {}()", source.method);
            }
            sites.push(Site {
                line: rule.line,
                label,
                unsure,
            });
        }
    }
    sites
}

/// Az `app/` PHP-fájljai közül a modellhez tartozók (`related`) szabályai és Resource-kulcsai. Ha a fájl csak a
/// szövegében hivatkozik a modellre (a neve másé), a találat bizonytalan (`?`).
pub(super) fn app_hits(root: &Path, model: &str, field: &str) -> AppHits {
    let key = key(field);
    let resource_name = format!("{model}Resource");
    let mut out = AppHits {
        rules: Vec::new(),
        resources: Vec::new(),
        resource_gap: None,
    };
    for path in files_under(&root.join("app"), &["php"]) {
        let stem = stem_of(&path);
        let Ok(text) = crate::io::read_source_lossy(&path) else {
            continue;
        };
        if !related(model, stem, &text) {
            continue;
        }
        let unsure = !stem.contains(model);
        let rel = rel_path(root, &path);
        let rules = if text.contains(field) {
            rule_sites(&text, field, unsure)
        } else {
            Vec::new()
        };
        if !rules.is_empty() {
            out.rules.push(Hit {
                file: rel.clone(),
                sites: rules,
            });
        }
        if !text.contains("JsonResource") && !text.contains("ResourceCollection") {
            continue;
        }
        let clean = srcscan::strip_comments(&text, Dialect::Php);
        let sites: Vec<Site> = key
            .find_iter(&clean)
            .map(|at| Site {
                line: line_of(&clean, at.start()),
                label: String::new(),
                unsure,
            })
            .collect();
        if !sites.is_empty() {
            out.resources.push(Hit { file: rel, sites });
        } else if stem == resource_name && !text.contains("parent::toArray") {
            out.resource_gap = Some(rel);
        }
    }
    out
}

/// A `database/` találatai: factory- és seeder-kulcsok.
pub(super) struct DataHits {
    pub factories: Vec<Hit>,
    pub seeders: Vec<Hit>,
    /// A `<Modell>Factory` fájlja, ha létezik, de a mező kulcsa nincs benne.
    pub factory_gap: Option<String>,
}

/// A modell factory-jának (a fájlnév tartalmazza a modell nevét) és a modellre hivatkozó seedereknek a `'mező' =>`
/// kulcsai; a más nevű seeder találata bizonytalan (`?`).
pub(super) fn database_hits(root: &Path, model: &str, field: &str) -> DataHits {
    let key = key(field);
    let factory_name = format!("{model}Factory");
    let mut out = DataHits {
        factories: Vec::new(),
        seeders: Vec::new(),
        factory_gap: None,
    };
    for (dir, seeder) in [("database/factories", false), ("database/seeders", true)] {
        for path in files_under(&root.join(dir), &["php"]) {
            let stem = stem_of(&path);
            let named = stem.contains(model);
            if !seeder && !named {
                continue;
            }
            let Ok(text) = crate::io::read_source_lossy(&path) else {
                continue;
            };
            if !related(model, stem, &text) {
                continue;
            }
            let clean = srcscan::strip_comments(&text, Dialect::Php);
            let sites: Vec<Site> = key
                .find_iter(&clean)
                .map(|at| Site {
                    line: line_of(&clean, at.start()),
                    label: String::new(),
                    unsure: !named,
                })
                .collect();
            let rel = rel_path(root, &path);
            if sites.is_empty() {
                if stem == factory_name {
                    out.factory_gap = Some(rel);
                }
            } else if seeder {
                out.seeders.push(Hit { file: rel, sites });
            } else {
                out.factories.push(Hit { file: rel, sites });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_field_names_to_studly_and_camel() {
        assert_eq!(studly("phone"), "Phone");
        assert_eq!(studly("due_date"), "DueDate");
        assert_eq!(camel("due_date"), "dueDate");
        assert_eq!(camel("WorkOrder"), "workOrder");
        assert_eq!(camel(""), "");
    }

    #[test]
    fn reads_the_cast_type_only_after_a_key() {
        assert_eq!(cast_type(" => 'datetime',").as_deref(), Some("datetime"));
        assert_eq!(
            cast_type("=> Status::class\n]").as_deref(),
            Some("Status::class")
        );
        assert_eq!(cast_type(", 'other'"), None);
    }

    #[test]
    fn finds_accessors_in_both_styles() {
        let text = "<?php\nclass A {\n    public function getDueDateAttribute($v) {}\n    protected function dueDate(): Attribute {}\n    public function dueDates() {}\n}\n";
        let found: Vec<(u32, String)> = accessors(text, "due_date")
            .into_iter()
            .map(|site| (site.line, site.label))
            .collect();
        assert_eq!(
            found,
            [
                (3, "getDueDateAttribute()".to_owned()),
                (4, "Attribute dueDate()".to_owned())
            ]
        );
    }

    #[test]
    fn rule_sites_keep_only_the_field_and_its_nested_form() {
        let text = "<?php\nclass StoreClientRequest {\n    public function rules(): array\n    {\n        return [\n            'phone' => ['nullable', 'string', 'max:50'],\n            'telephone' => 'required',\n            'contact.phone' => 'required',\n        ];\n    }\n}\n";
        let found: Vec<(u32, String)> = rule_sites(text, "phone", false)
            .into_iter()
            .map(|site| (site.line, site.label))
            .collect();
        assert_eq!(
            found,
            [
                (6, "nullable|string|max:50".to_owned()),
                (8, "required".to_owned())
            ]
        );
    }
}
