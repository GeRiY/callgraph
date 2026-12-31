//! A CLI-mérés: a `main.rs` egyetlen helyen indítja (`CliProbe::start`) és zárja (`finish`); a kimenetet egy
//! számláló író (`Meter`) adja tovább, amely csak a karakterszámot és a kimenet első legfeljebb 64 KiB-ját tartja
//! meg (az eleje a levágás-figyelmeztetéshez, az egész minta az előző kimenet elemeihez, `reuse.rs`; csak a
//! memóriában). A háttérben indított gyerekfolyamatok (`CLIENT_ENV`) a hook frissítései kivételével nem mérnek; a
//! `callgraph mcp` és a `callgraph stats` sem (az MCP-hívásokat a szerver méri).

use std::io::{IsTerminal, Write};
use std::sync::Mutex;
use std::time::Instant;

use super::Recorder;
use super::buckets::{LatencyBucket, SizeBucket};
use super::detail::{Detail, UserError, variant};
use super::event::{Client, CommandKind, ErrorKind, Event, Outcome, truncated};
use super::events::now_ms;
use super::reuse::{OutputItems, SAMPLE_BYTES};
use super::target::{Call, cli_symbols, cli_target};
use super::{measure, options};
use crate::error::{CallgraphError, Result};
use crate::skill::SkillHome;

/// A leválasztott gyerekfolyamat jelzője (`update::check::spawn_detached_as`): `hook` = a hook háttér-frissítése
/// (mérjük, hook-kliensként), bármi más (`background`) = nem mérjük (a szülő már mért).
pub(crate) const CLIENT_ENV: &str = "CALLGRAPH_STATS_CLIENT";

/// A futás közben jelzett hiba-kategória (`note_failure`): a skill-parancs (`wrap`, `project`…) így adja át, hogy
/// felhasználói vagy belső hiba volt-e (a kilépési kód mindkettőnél 1).
static NOTED: Mutex<Option<ErrorKind>> = Mutex::new(None);

/// Egy skill-hiba kontextusának jelzése a CLI-mérésnek (`skill::finish`).
pub(crate) fn note_failure(context: &str) {
    *NOTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(ErrorKind::of_context(context));
}

fn noted_failure() -> Option<ErrorKind> {
    NOTED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Ennyi bájtot tart meg a kimenet elejéből a levágás-figyelmeztetés felismeréséhez.
const HEAD_BYTES: usize = 512;

/// Egy CLI-futás mérése.
pub struct CliProbe {
    target: Option<(CommandKind, Client)>,
    /// Nem mért hívás, amely után a tájékoztatások és a beküldés indítása mégis jár (`telemetry …`).
    unrecorded: Option<Client>,
    started: Instant,
    recorder: Recorder,
    /// A nyers argumentumok (csak a hívás céljának megkereséséhez a végén, `target::cli_target`; nem tárolódik).
    args: Vec<String>,
}

impl CliProbe {
    /// A futás elején, a nyers argumentumokból (a program neve nélkül).
    pub fn start(args: &[String]) -> Self {
        let started = Instant::now();
        let env = std::env::var(CLIENT_ENV).ok();
        let target = classify(args, env.as_deref());
        let unrecorded = unrecorded_client(args, env.as_deref());
        let recorder = if target.is_some() || unrecorded.is_some() {
            Recorder::from_env(&SkillHome::from_env())
        } else {
            Recorder::disabled()
        };
        Self {
            target,
            unrecorded,
            started,
            args: if recorder.enabled() {
                args.to_vec()
            } else {
                Vec::new()
            },
            recorder,
        }
    }

    /// Ritka sor az agentnek a beküldés lehetőségéről (`crate::telemetry`): csak sikeres, mért
    /// parancssori lekérdezés (`show` / `locate` / `profile`) végén.
    pub fn agent_hint(&self) -> Option<String> {
        let (command, Client::Cli) = self.target? else {
            return None;
        };
        if !self.recorder.enabled()
            || !matches!(
                command,
                CommandKind::Show | CommandKind::Locate | CommandKind::Profile
            )
        {
            return None;
        }
        crate::telemetry::Telemetry::from_env(&SkillHome::from_env())
            .agent_hint(crate::telemetry::now_secs())
    }

    /// Az argumentumok hibásak voltak (a parancs el sem indult).
    pub fn failed(self, error: &CallgraphError) {
        let kind = ErrorKind::of(error);
        let user_error = UserError::of(kind, &error.to_string());
        self.record(Outcome::Error(kind), 0, false, None, user_error, false);
    }

    /// A futás vége: az eredmény, a kimenet mérete, és nem nulla kilépési kódnál a hibacsatorna eleje (csak a
    /// kategóriához: „nincs meg” / használat / egyéb; a szöveg nem tárolódik).
    pub fn finish<W: Write, E: Write>(self, result: &Result<i32>, out: &Meter<W>, err: &Meter<E>) {
        let err_head = String::from_utf8_lossy(err.head());
        let outcome = match result {
            // `--strict`: a 3-as kód (szintaktikai hibás fájl) sikeres lekérdezés
            Ok(0 | crate::cli::strict::STRICT_EXIT_CODE) => Outcome::Ok,
            // a skill-parancs pontos kategóriája (`note_failure`), különben a 2-es kód használati hiba
            Ok(code) => Outcome::Error(noted_failure().unwrap_or_else(|| {
                if *code == 2 {
                    ErrorKind::Usage
                } else {
                    ErrorKind::of_message(&err_head)
                }
            })),
            Err(error) => Outcome::Error(ErrorKind::of(error)),
        };
        // a felhasználói hiba fajtája a hibaüzenetből (csak itt nézi, nem tárolja); sikeres `--lines`-nál a
        // „kívül esik a metóduson” válasz
        let lines = self
            .args
            .iter()
            .any(|a| a == "--lines" || a.starts_with("--lines="));
        let user_error = match (outcome, result) {
            (Outcome::Error(kind), Err(error)) => UserError::of(kind, &error.to_string()),
            (Outcome::Error(kind), Ok(_)) => UserError::of(kind, &err_head),
            (Outcome::Ok, _) if lines => {
                UserError::of_output(&String::from_utf8_lossy(out.sample()))
            }
            (Outcome::Ok, _) => None,
        };
        let head = String::from_utf8_lossy(out.head());
        let cut = truncated(&head);
        // az előző-kimenet összevetéshez csak sikeres futás mintája kell (a hibás futás után a következő `-`)
        let output = match outcome {
            Outcome::Ok if self.recorder.enabled() => {
                OutputItems::from_text(&String::from_utf8_lossy(out.sample()))
            }
            _ => None,
        };
        let empty = matches!(outcome, Outcome::Ok)
            && self.target.is_some_and(|(command, _)| {
                measure::is_empty_result(command, &String::from_utf8_lossy(out.sample()), &err_head)
            });
        self.record(outcome, out.chars(), cut, output, user_error, empty);
    }

    fn record(
        self,
        outcome: Outcome,
        chars: usize,
        truncated: bool,
        output: Option<OutputItems>,
        user_error: Option<UserError>,
        empty: bool,
    ) {
        let Some(client) = self.target.map(|(_, client)| client).or(self.unrecorded) else {
            return;
        };
        if !self.recorder.enabled() {
            return;
        }
        let telemetry = crate::telemetry::Telemetry::from_env(&SkillHome::from_env());
        // egyszer gépenként, csak a parancssorban (a hook háttérfolyamatának nincs terminálja)
        if client == Client::Cli {
            if let Some(notice) = self.recorder.first_notice() {
                eprintln!("{notice}");
            }
            // a már bekapcsolt telemetriánál egyszer: mostantól a parancs-sorrend számai is mennek
            if let Some(notice) = telemetry.order_notice() {
                eprintln!("{notice}");
            }
            // a névtelen napi statisztika tájékoztatása: géperenként egyszer, csak terminálra (`telemetry::notice`)
            telemetry.notice(
                std::io::stderr().is_terminal(),
                crate::telemetry::now_secs(),
                &mut std::io::stderr(),
            );
        }
        if let Some((command, client)) = self.target {
            let elapsed = self.started.elapsed().as_millis();
            let cwd = std::env::current_dir().unwrap_or_default();
            self.recorder.record_call(&Call {
                event: Event {
                    command,
                    client,
                    outcome,
                    latency: LatencyBucket::from_millis(elapsed),
                    size: SizeBucket::from_chars(chars),
                    truncated,
                },
                end_ms: now_ms(),
                ms: u64::try_from(elapsed).unwrap_or(u64::MAX),
                target: cli_target(command, &self.args, &cwd),
                symbols: cli_symbols(command, &self.args),
                output,
                detail: Detail {
                    variant: cli_variant(command, &self.args),
                    user_error,
                    opts: options::names(&self.args),
                    empty,
                    chars,
                },
            });
        }
        // opt-in beküldés a normál futásokra ráülve (bekapcsolva és esedékesen: leválasztott háttérfolyamat)
        telemetry.maybe_spawn(crate::telemetry::now_secs());
    }
}

/// A parancs és a kliens a nyers (a `cli::normalize` utáni: a puszta `<út>` / `<fájl>::m` alak már `show …`)
/// argumentumokból; `None` = nem mérjük (`mcp`, `stats`, `telemetry …`). A `hook pre-nudge` / `session-start` (a
/// Claude Code-hookok: minden Grep / Read / Bash előtt, ill. munkamenet-induláskor) hook-kliensként, saját `hook`
/// sorban; az `other` csak az ismeretlen alak.
pub(crate) fn classify(args: &[String], client: Option<&str>) -> Option<(CommandKind, Client)> {
    let client = client_of(client)?;
    let first = args.first().map_or("", String::as_str);
    let second = args.get(1).map(String::as_str);
    // a súgó (`help …`, bárhol `--help` / `-h`) és a magában álló verzió-kérés a puszta alak előtt dől el
    let help = first == "help"
        || args.iter().any(|a| a == "--help" || a == "-h")
        || (args.len() == 1 && matches!(first, "--version" | "-V" | "version"));
    let command = match first {
        "mcp" | "stats" | "telemetry" => return None,
        "hook" if second == Some("post-edit") => return None,
        "hook" if matches!(second, Some("pre-nudge" | "session-start")) => {
            return Some((CommandKind::Hook, Client::Hook));
        }
        _ if help => CommandKind::Help,
        "show" | "wrap" => CommandKind::Show,
        "locate" => CommandKind::Locate,
        "profile" => CommandKind::Profile,
        "deps" => CommandKind::Deps,
        "gen" => CommandKind::Generate,
        "undo" => CommandKind::Undo,
        "modify" => CommandKind::Modify,
        "rename" => CommandKind::Rename,
        "refresh" => CommandKind::Refresh,
        "callers" => CommandKind::Callers,
        "note" => CommandKind::Notes,
        "project" => CommandKind::Projects,
        "next" => CommandKind::Next,
        "uses" => CommandKind::PackageUsage,
        "trace" | "field" => CommandKind::FrameworkView,
        "impact" => CommandKind::FindCallers,
        "hook" | "setup" | "set-lang" | "self-update" | "prune" | "feedback" | "error"
        | "usage-check" => CommandKind::Setup,
        _ if args.iter().any(|a| is_analyze_flag(a)) => CommandKind::Analyze,
        _ => CommandKind::Other,
    };
    Some((command, client))
}

/// A `CLIENT_ENV` értéke → kliens; `None`: háttérfolyamat (se mérés, se tájékoztatás).
fn client_of(env: Option<&str>) -> Option<Client> {
    match env {
        None | Some("") => Some(Client::Cli),
        Some("hook") => Some(Client::Hook),
        Some(_) => None,
    }
}

/// Parancssori (nem hookból és nem háttérben indított) folyamat-e: a napi ping is ebből dönt (`cli::DailyUse`).
pub(crate) fn is_cli_client(env: Option<&str>) -> bool {
    client_of(env) == Some(Client::Cli)
}

/// A `telemetry …` hívás nem számolódik (mint a `stats`), de ami eddig utána járt (egyszeri tájékoztatások, a
/// beküldés indítása), az marad: ennek a kliense.
pub(crate) fn unrecorded_client(args: &[String], env: Option<&str>) -> Option<Client> {
    client_of(env).filter(|_| args.first().is_some_and(|a| a == "telemetry"))
}

/// A nyers JSON-elemzés kapcsolója-e (`--json`, `--cache`, `--no-cache`, `--lang`; `=érték` alakban is).
fn is_analyze_flag(arg: &str) -> bool {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    matches!(name, "--json" | "--no-cache" | "--lang" | "--cache")
}

/// A CLI-hívás változata (csak helyben, `detail::variant`): az alparancs rögzített neve és a kapcsolók.
pub(crate) fn cli_variant(command: CommandKind, args: &[String]) -> Option<String> {
    let first = args.first().map_or("", String::as_str);
    let second = args.get(1).map_or("", String::as_str);
    let sub: Option<&'static str> = match command {
        CommandKind::FrameworkView => match first {
            "trace" => Some("trace"),
            "field" => Some("field"),
            _ => None,
        },
        CommandKind::FindCallers if first == "impact" => Some("impact"),
        CommandKind::Hook => match second {
            "pre-nudge" => Some("nudge"),
            "session-start" => Some("session"),
            _ => None,
        },
        CommandKind::Help if args.len() == 1 && matches!(first, "--version" | "-V" | "version") => {
            Some("version")
        }
        CommandKind::Help => Some("help"),
        CommandKind::Setup => match first {
            "hook" => Some("hook_admin"),
            "setup" => Some("setup"),
            "set-lang" => Some("set_lang"),
            "self-update" => Some("self_update"),
            "prune" => Some("prune"),
            "feedback" => Some("feedback"),
            "error" => Some("error"),
            "usage-check" => Some("usage_check"),
            _ => None,
        },
        _ => None,
    };
    if matches!(
        command,
        CommandKind::Help | CommandKind::Setup | CommandKind::Hook
    ) {
        return sub.map(str::to_owned);
    }
    // a puszta alaknál az első argumentum már út, nem parancsszó
    let rest = if matches!(command, CommandKind::Other | CommandKind::Analyze) {
        args
    } else {
        args.get(1..).unwrap_or_default()
    };
    variant(command, sub, rest)
}

/// Számláló író: továbbad, és megjegyzi a karakterszámot (UTF-8) meg az első `SAMPLE_BYTES` bájtot (ennek eleje a
/// `head`).
pub struct Meter<W> {
    inner: W,
    chars: usize,
    sample: Vec<u8>,
}

impl<W: Write> Meter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            chars: 0,
            sample: Vec::new(),
        }
    }

    /// Az eddig átment karakterek száma.
    pub(crate) fn chars(&self) -> usize {
        self.chars
    }

    /// A kimenet első (legfeljebb `HEAD_BYTES`) bájtja.
    pub(crate) fn head(&self) -> &[u8] {
        &self.sample[..self.sample.len().min(HEAD_BYTES)]
    }

    /// A kimenet első (legfeljebb `SAMPLE_BYTES`) bájtja.
    pub(crate) fn sample(&self) -> &[u8] {
        &self.sample
    }
}

impl<W: Write> Write for Meter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        let written = &buf[..n];
        // a UTF-8 folytató bájtok (10xxxxxx) nem új karakterek
        self.chars += written.iter().filter(|b| (**b & 0xC0) != 0x80).count();
        let room = SAMPLE_BYTES.saturating_sub(self.sample.len());
        self.sample
            .extend_from_slice(&written[..room.min(written.len())]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
