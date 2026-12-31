//! `callgraph` CLI-belépő: argumentumok → Command (opt-in javaslat-sorral, `next::decorate`) → futtatás; körülötte a helyi használati mérés (`stats::CliProbe`).

use std::io::{BufWriter, Write};
use std::process::ExitCode;

use callgraph::cli::{self, CliArgs};
use callgraph::stats::{CliProbe, Meter};

// a musl beépített allokátora sok szálon (rayon) zár-versengésbe fut: mimalloc minden platformon
// a transparent huge page kérése fordítási időben van kikapcsolva (Cargo.toml: `no_thp`): futásidőben, a `main`
// elején már késő volna (az első foglalás — és vele az aréna `madvise`-a — a `main` előtt megtörténhet), a
// mimalloc opció-API-ja pedig csak az `extended` feature-rel érhető el, ami új crate-et (`cty`) hozna
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if cli::take_no_gitignore(&mut args) {
        // SAFETY: a folyamat elején, minden más szál indulása előtt (egyszálú pont); a bejáró és a
        // gyermek-folyamatok (háttér-`refresh`) ebből tudják, hogy a `.gitignore` ki van kapcsolva
        unsafe {
            std::env::set_var(callgraph::io::GITIGNORE_ENV, "0");
        }
    }
    if cli::strict::take_strict(&mut args) {
        // SAFETY: mint fent — egyszálú pont; a `show` / `locate` / `profile` (és a `wrap`) ebből tudja, hogy a
        // szintaktikai hibás fájl 3-as kilépési kódot ad
        unsafe {
            std::env::set_var(cli::strict::STRICT_ENV, "1");
        }
    }
    if cli::signatures::take_signatures(&mut args) {
        // SAFETY: mint fent — egyszálú pont; az outline-formázó ebből tudja, hogy a szignatúrákat kell kiírni
        unsafe {
            std::env::set_var(cli::signatures::SIGNATURES_ENV, "1");
        }
    }
    if callgraph::next::take_next(&mut args) {
        // SAFETY: mint fent — egyszálú pont; a javaslat-sor (és a `callgraph mcp --next`) ebből tudja, hogy be van
        // kapcsolva
        unsafe {
            std::env::set_var(callgraph::next::NEXT_ENV, "1");
        }
    }
    if callgraph::generate::take_generate(&mut args) {
        // SAFETY: mint fent — egyszálú pont; a `callgraph mcp --generate` ebből tudja, hogy a `generate` eszköz be van
        // kapcsolva
        unsafe {
            std::env::set_var(callgraph::generate::GENERATE_ENV, "1");
        }
    }
    // a parancsszó nélküli alak (`<út> --grep x`, `<fájl>::m --body`) `show …` lesz: a mérés és a javaslat-sor is
    // ugyanazt látja, mint a `show` szóval indított hívásnál
    let args = cli::normalize(args);
    callgraph::update::cleanup_stale_binary();
    let probe = CliProbe::start(&args);
    let parsed = CliArgs::parse(args.clone()).and_then(|parsed| {
        // a napi ping döntése a feldolgozott argumentumokból (használati hibánál nincs)
        let daily = cli::DailyUse::of(&parsed);
        Ok((daily, cli::build_command(parsed)?))
    });
    let (daily, command) = match parsed {
        Ok((daily, c)) => (daily, callgraph::next::decorate(&args, c)),
        Err(e) => {
            eprintln!("{e}");
            probe.failed(&e);
            return ExitCode::from(2);
        }
    };
    // zár nélkül: a `callgraph mcp` a stdout-ot más szálról (tokio) írja, egy itt tartott zár holtpontot okozna
    let mut out = Meter::new(BufWriter::new(std::io::stdout()));
    let mut err = Meter::new(std::io::stderr());
    let result = command.run(&mut out, &mut err);
    let code = match &result {
        Ok(code) => *code,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            1
        }
    };
    if matches!(result, Ok(0))
        && let Some(line) = probe.agent_hint()
    {
        let _ = writeln!(out, "{line}");
    }
    let _ = out.flush();
    // a parancs után (nem nulla kilépési kódnál is); a kimeneten és a kilépési kódon nem változtat
    daily.finish();
    probe.finish(&result, &out, &err);
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
