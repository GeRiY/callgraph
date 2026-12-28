use std::collections::HashMap;

use super::mine::{MAX_FILES, parse};
use super::pairs::{Partner, TOP_K, score};
use super::store::{self, Commit, Sidecar};

const DAY: i64 = 86_400;

fn commit(ts: i64, files: &[&str]) -> Commit {
    let mut files: Vec<String> = files.iter().map(|f| (*f).to_owned()).collect();
    files.sort();
    Commit { ts, files }
}

fn all(_: &str) -> bool {
    true
}

fn partners_of(table: &[(String, Vec<Partner>)], file: &str) -> Vec<Partner> {
    table
        .iter()
        .find(|(name, _)| name == file)
        .map(|(_, list)| list.clone())
        .unwrap_or_default()
}

#[test]
fn a_pair_needs_three_common_commits_and_enough_confidence() {
    let two: Vec<Commit> = (0..2).map(|i| commit(i * DAY, &["a", "b"])).collect();
    assert!(score(&two, &all).is_empty());
    let three: Vec<Commit> = (0..3).map(|i| commit(i * DAY, &["a", "b"])).collect();
    let table = score(&three, &all);
    let a = partners_of(&table, "a");
    assert_eq!((a[0].path.as_str(), a[0].together, a[0].of), ("b", 3, 3));
    // a-nak 3 közös és 10 külön commitja van: a bizalma 3/13 < 0.3
    let mut diluted = three.clone();
    diluted.extend((10..20).map(|i| commit(i * DAY, &["a"])));
    assert!(partners_of(&score(&diluted, &all), "a").is_empty());
    // de b-nek csak a közös: b → a megmarad
    assert_eq!(partners_of(&score(&diluted, &all), "b")[0].path, "a");
}

#[test]
fn a_big_commit_counts_less_than_a_small_one() {
    let mut commits: Vec<Commit> = (0..3).map(|i| commit(i * DAY, &["a", "b"])).collect();
    let crowd: Vec<String> = (0..20).map(|n| format!("x{n}")).collect();
    for i in 3..9 {
        let mut files: Vec<&str> = crowd.iter().map(String::as_str).collect();
        files.push("a");
        commits.push(commit(i * DAY, &files));
    }
    let table = score(&commits, &all);
    let a = partners_of(&table, "a");
    // a b-vel 3 kis commitban, 6 nagy commitban a tömeggel: b marad, a tömeg tagjai nem
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].path, "b");
    assert!(a[0].conf > 0.8, "{}", a[0].conf);
    assert_eq!(a[0].of, 9);
}

#[test]
fn old_commits_decay_with_a_half_life() {
    let mut commits: Vec<Commit> = (0..3).map(|i| commit(i * DAY, &["a", "b"])).collect();
    // a c-vel 720 nappal korábban (4 felezési idő): súlya 1/16
    commits.extend((0..3).map(|i| commit(i * DAY - 720 * DAY, &["a", "c"])));
    let table = score(&commits, &all);
    let a = partners_of(&table, "a");
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(a[0].path, "b");
}

#[test]
fn partners_are_capped_and_ties_break_by_path() {
    let files: Vec<String> = (0..15).map(|n| format!("p{n:02}")).collect();
    let mut names: Vec<&str> = files.iter().map(String::as_str).collect();
    names.push("a");
    let commits: Vec<Commit> = (0..3).map(|i| commit(i * DAY, &names)).collect();
    let a = partners_of(&score(&commits, &all), "a");
    assert_eq!(a.len(), TOP_K);
    let order: Vec<&str> = a.iter().map(|p| p.path.as_str()).collect();
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(order, sorted);
    assert_eq!(order[0], "p00");
}

#[test]
fn the_result_does_not_depend_on_the_file_order_and_skips_untracked_files() {
    let a: Vec<Commit> = (0..4)
        .map(|i| commit(i * DAY, &["a", "b", "gone"]))
        .collect();
    let mut b = a.clone();
    for commit in &mut b {
        commit.files.reverse();
    }
    let keep = |file: &str| file != "gone";
    assert_eq!(score(&a, &keep), score(&b, &keep));
    let table = score(&a, &keep);
    assert!(
        partners_of(&table, "a")
            .iter()
            .all(|partner| partner.path != "gone")
    );
    assert!(partners_of(&table, "gone").is_empty());
}

#[test]
fn the_z_output_is_parsed_with_renames_collapsed() {
    let bytes = b"\x011700000300\0M\0a.php\0M\0b.php\0\
        \x011700000200\0R087\0old.php\0new.php\0M\0c.php\0\
        \x011700000100\0A\0old.php\0M\0a.php\0";
    let parsed = parse(bytes);
    assert_eq!(parsed.commits.len(), 3);
    assert_eq!(
        parsed.commits[0],
        commit(1_700_000_300, &["a.php", "b.php"])
    );
    assert_eq!(
        parsed.commits[1],
        commit(1_700_000_200, &["c.php", "new.php"])
    );
    // a régebbi commitban a régi út már a mai
    assert_eq!(
        parsed.commits[2],
        commit(1_700_000_100, &["a.php", "new.php"])
    );
    assert_eq!(
        parsed.aliases.get("old.php").map(String::as_str),
        Some("new.php")
    );
}

#[test]
fn a_newline_after_the_header_and_an_empty_commit_are_tolerated() {
    let bytes = b"\x011700000300\nM\0a.php\0M\0b.php\0\x011700000200\0\x011700000100\nA\0c.php\0";
    let parsed = parse(bytes);
    assert_eq!(parsed.commits.len(), 2);
    assert_eq!(parsed.commits[0].files, ["a.php", "b.php"]);
    assert_eq!(parsed.commits[1].files, ["c.php"]);
}

#[test]
fn a_commit_with_too_many_files_is_skipped_but_its_renames_still_count() {
    let mut text = String::from("\u{1}1700000200\0R100\0old.php\0new.php\0");
    for n in 0..MAX_FILES {
        text.push_str(&format!("M\0f{n}.php\0"));
    }
    text.push_str("\u{1}1700000100\0M\0old.php\0M\0z.php\0");
    let parsed = parse(text.as_bytes());
    assert_eq!(parsed.commits.len(), 1);
    assert_eq!(parsed.commits[0].files, ["new.php", "z.php"]);
}

#[test]
fn merging_applies_new_renames_to_the_stored_commits_and_drops_the_window_overflow() {
    let old = vec![
        commit(1_000 * DAY, &["old.php", "z.php"]),
        commit(10 * DAY, &["z.php"]),
    ];
    let fresh = vec![commit(1_010 * DAY, &["new.php"])];
    let aliases = HashMap::from([("old.php".to_owned(), "new.php".to_owned())]);
    let merged = store::merge(old, fresh, &aliases);
    assert_eq!(merged.len(), 2, "a 2 évnél régebbi commit kimarad");
    assert_eq!(merged[1].files, ["new.php", "z.php"]);
}

#[test]
fn the_sidecar_round_trips_and_a_foreign_file_is_ignored() {
    let root = std::env::temp_dir().join(format!("cg-cochange-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = store::path(&root);
    assert!(store::read(&path).is_none());
    let side = Sidecar {
        head: "a".repeat(40),
        commits: vec![commit(5, &["a", "b"])],
        partners: vec![(
            "a".to_owned(),
            vec![Partner {
                path: "b".to_owned(),
                together: 3,
                of: 4,
                conf: 0.75,
            }],
        )],
    };
    store::write(&root, &path, &side);
    let read = store::read(&path).expect("round trip");
    assert_eq!(read.head, side.head);
    assert_eq!(read.commits, side.commits);
    assert_eq!(read.partners, side.partners);
    std::fs::write(&path, b"CGC1 not a store").unwrap();
    assert!(store::read(&path).is_none());
    let _ = std::fs::remove_dir_all(&root);
}
