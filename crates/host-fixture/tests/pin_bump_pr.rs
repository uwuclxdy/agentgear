//! Gate for the pin-bump PR job: opening (or carrying) today's bump PR and closing every
//! older open bump PR with a `Superseded by #<n>.` comment, driven through a recording
//! `gh` double that pins each call's exact argv, its scripted reply and its exit status.
//!
//! The script under test is `tests/docker/bump-pr.sh`. It reads the open-PR listing with
//! `gh pr list`, so every case feeds it one JSON reply per call and then asserts the whole
//! ordered call log. No case touches the network or a real repository, a close or comment
//! is only a recorded argv, and the child environment is cleared of the live HOME and
//! GH_TOKEN.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BOT: &str = "app/github-actions";
const BASE: &str = "mommy";
const TODAY: &str = "20261129";
const LEG_LIST: &str = "kimi and droid";
const SERVER: &str = "https://github.example";
const REPO: &str = "octo/agentgear";
const RUN: &str = "42366760255";

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// The recording `gh` double: appends each argv to `$GH_SHIM_LOG` (NUL-separated,
/// newline-ended) and serves the reply files the test pre-wrote (`<n>.out` on stdout,
/// `<n>.code` as the exit status). A `--body-file` argument's content is recorded to
/// `$GH_SHIM_DIR/bodies` as `<path>\t<content>` so the test can assert the exact body.
const SHIM: &str = r#"#!/usr/bin/env bash
log=${GH_SHIM_LOG:?GH_SHIM_LOG is not set}
dir=${GH_SHIM_DIR:?GH_SHIM_DIR is not set}
n=0
if [ -f "$log" ]; then
    n=$(tr -cd '\n' < "$log" | wc -c)
fi
printf '%s\0' "$@" >> "$log"
printf '\n' >> "$log"
n=$((n + 1))
prev=
for arg in "$@"; do
    if [ "$prev" = "--body-file" ]; then
        printf '%s\t' "$arg" >> "$dir/bodies"
        cat "$arg" >> "$dir/bodies"
    fi
    prev=$arg
done
if [ ! -f "$dir/$n.out" ] || [ ! -f "$dir/$n.code" ]; then
    printf 'gh shim: no scripted reply for call %s\n' "$n" >&2
    exit 1
fi
cat "$dir/$n.out"
exit "$(cat "$dir/$n.code")"
"#;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/docker/bump-pr.sh")
}

struct Case {
    root: PathBuf,
    branch: String,
}

impl Case {
    #[expect(clippy::create_dir, reason = "exclusive creation refuses an existing temp path; create_dir_all would reuse one")]
    fn new(name: &str) -> io::Result<Self> {
        let pid = std::process::id();
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)?;
        let root = parent.join(format!("agentgear-pin-bump-pr-{pid}-{name}"));
        fs::create_dir(&root)?;
        let case = Self { root, branch: format!("pin-bump/{TODAY}") };
        fs::create_dir_all(case.shim())?;
        let gh = case.shim().join("gh");
        fs::write(&gh, SHIM)?;
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755))?;
        Ok(case)
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn shim(&self) -> PathBuf {
        self.root.join("shim")
    }

    fn write(&self, rel: &str, body: &str) -> io::Result<()> {
        fs::write(self.root.join(rel), body)
    }

    fn read(&self, rel: &str) -> io::Result<String> {
        fs::read_to_string(self.root.join(rel))
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.root) {
            eprintln!("pin_bump_pr: could not remove {}: {err}", self.root.display());
        }
    }
}

fn reply(case: &Case, n: usize, out: &str, code: i32) -> io::Result<()> {
    case.write(&format!("shim/{n}.out"), out)?;
    case.write(&format!("shim/{n}.code"), &code.to_string())
}

fn replies(case: &Case, items: &[(&str, i32)]) -> io::Result<()> {
    for (index, (out, code)) in items.iter().enumerate() {
        reply(case, index + 1, out, *code)?;
    }
    Ok(())
}

fn command(case: &Case, branch: &str) -> Command {
    let mut path = OsString::from(case.shim());
    if let Some(orig) = std::env::var_os("PATH") {
        path.push(":");
        path.push(orig);
    }
    let mut cmd = Command::new("bash");
    cmd.arg(script())
        .env_clear()
        .env("PATH", path)
        .env("BRANCH", branch)
        .env("LEG_LIST", LEG_LIST)
        .env("GITHUB_SERVER_URL", SERVER)
        .env("GITHUB_REPOSITORY", REPO)
        .env("GITHUB_RUN_ID", RUN)
        .env("TMPDIR", &case.root)
        .env("GH_SHIM_LOG", case.root.join("calls"))
        .env("GH_SHIM_DIR", case.shim());
    cmd
}

fn run_branch(case: &Case, branch: &str) -> io::Result<Output> {
    command(case, branch).output()
}

fn run(case: &Case) -> io::Result<Output> {
    run_branch(case, &case.branch)
}

fn calls(case: &Case) -> Vec<Vec<String>> {
    let Ok(bytes) = fs::read(case.root.join("calls")) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.trim_end_matches('\0').split('\0').map(str::to_string).collect())
        .collect()
}

fn strs(parts: &[&str]) -> Vec<String> {
    parts.iter().copied().map(str::to_string).collect()
}

fn list_call() -> Vec<String> {
    strs(&["pr", "list", "--state", "open", "--limit", "1000", "--json", "number,state,author,headRefName,baseRefName,isCrossRepository"])
}

fn create_call(head: &str, body_path: &str) -> Vec<String> {
    strs(&[
        "pr",
        "create",
        "--base",
        BASE,
        "--head",
        head,
        "--title",
        "test(docker): bump the kimi and droid leg pins",
        "--body-file",
        body_path,
    ])
}

fn comment_call(number: u32, replacement: u32) -> Vec<String> {
    vec!["pr".into(), "comment".into(), number.to_string(), "--body".into(), format!("Superseded by #{replacement}.")]
}

fn close_call(number: u32) -> Vec<String> {
    vec!["pr".into(), "close".into(), number.to_string()]
}

fn pr(number: u32, head: &str) -> String {
    pr_state(number, head, BOT, BASE, false, "OPEN")
}

fn pr_with(number: u32, head: &str, author: &str, base: &str, cross: bool) -> String {
    pr_state(number, head, author, base, cross, "OPEN")
}

fn pr_state(number: u32, head: &str, author: &str, base: &str, cross: bool, state: &str) -> String {
    format!(
        r#"{{"number":{number},"state":"{state}","author":{{"login":"{author}"}},"headRefName":"{head}","baseRefName":"{base}","isCrossRepository":{cross}}}"#
    )
}

fn list(prs: &[String]) -> String {
    format!("[{}]", prs.join(","))
}

fn expected_body(date: &str) -> String {
    format!(
        "## What does this PR do\n\nBumps the docker leg pins `pin-staleness` marked stale on the {date} run: {LEG_LIST}.\n\nEvery bumped leg passed its `run.sh <leg>` leg on this branch: {SERVER}/{REPO}/actions/runs/{RUN}. The bump run never merges; these pins are only current again once this lands.\n"
    )
}

fn recorded_body(case: &Case) -> Result<(String, String), Box<dyn std::error::Error>> {
    let recorded = case.read("shim/bodies")?;
    let Some((path, body)) = recorded.split_once('\t') else {
        return Err("the shim recorded no --body-file argument".into());
    };
    Ok((path.to_string(), body.to_string()))
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_exit(out: &Output, code: i32) {
    assert_eq!(out.status.code(), Some(code), "exit status; stderr: {}", stderr(out));
}

fn assert_calls(case: &Case, expected: &[Vec<String>]) {
    let got = calls(case);
    assert_eq!(got, expected, "recorded gh calls");
}

fn outcome(case: &Case, code: i32, expected: &[Vec<String>]) -> io::Result<Output> {
    let out = run(case)?;
    assert_exit(&out, code);
    assert_calls(case, expected);
    Ok(out)
}

fn is_create_call(call: &[String]) -> bool {
    let expected = create_call(&format!("pin-bump/{TODAY}"), "");
    call.len() == expected.len() && call[..expected.len() - 1] == expected[..expected.len() - 1]
}

#[test]
fn create_path_opens_pr_and_closes_older_with_superseded_comment() -> TestResult {
    let case = Case::new("create")?;
    let first = list(&[pr(28, "pin-bump/20261128")]);
    let fresh = list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261129")]);
    replies(&case, &[(&first, 0), ("not a PR url\n", 0), (&fresh, 0), ("", 0), ("", 0)])?;

    let out = run(&case)?;
    assert_exit(&out, 0);

    let (body_path, body) = recorded_body(&case)?;
    assert_eq!(body, expected_body("2026-11-29"));
    assert_calls(&case, &[list_call(), create_call(&case.branch, &body_path), list_call(), comment_call(28, 29), close_call(28)]);
    Ok(())
}

#[test]
fn empty_first_listing_creates_pr_with_branch_date_body() -> TestResult {
    let case = Case::new("empty-list")?;
    let fresh = list(&[pr(29, "pin-bump/20250115")]);
    replies(&case, &[("[]", 0), ("not a PR url\n", 0), (&fresh, 0)])?;

    let out = run_branch(&case, "pin-bump/20250115")?;
    assert_exit(&out, 0);
    let (body_path, body) = recorded_body(&case)?;
    assert_eq!(body, expected_body("2025-01-15"));
    assert_calls(&case, &[list_call(), create_call("pin-bump/20250115", &body_path), list_call()]);
    Ok(())
}

#[test]
fn found_pr_carries_without_creating_and_closes_older() -> TestResult {
    let case = Case::new("found")?;
    let rows = list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261129")]);
    replies(&case, &[(&rows, 0), ("", 0), ("", 0)])?;

    outcome(&case, 0, &[list_call(), comment_call(28, 29), close_call(28)])?;
    Ok(())
}

#[test]
fn no_older_prs_is_a_single_listing() -> TestResult {
    let case = Case::new("noop")?;
    let rows = list(&[pr(29, "pin-bump/20261129")]);
    replies(&case, &[(&rows, 0)])?;

    outcome(&case, 0, &[list_call()])?;
    Ok(())
}

#[test]
fn six_older_prs_close_once_each_in_id_order_and_dates_not_numbers_decide() -> TestResult {
    let case = Case::new("six-older")?;
    let mut rows = vec![pr(29, "pin-bump/20261129")];
    rows.extend([
        pr(45, "pin-bump/20261123"),
        pr(30, "pin-bump/20261124"),
        pr(22, "pin-bump/20261125"),
        pr(23, "pin-bump/20261126"),
        pr(24, "pin-bump/20261127"),
        pr(28, "pin-bump/20261128"),
    ]);
    let listing = list(&rows);
    let mut scripted: Vec<(&str, i32)> = vec![(&listing, 0)];
    scripted.extend([("", 0); 12]);
    replies(&case, &scripted)?;

    let mut expected = vec![list_call()];
    for number in [22, 23, 24, 28, 30, 45] {
        expected.push(comment_call(number, 29));
        expected.push(close_call(number));
    }
    outcome(&case, 0, &expected)?;
    Ok(())
}

#[test]
fn closed_rows_are_left_alone() -> TestResult {
    let case = Case::new("closed-rows")?;
    let rows = list(&[
        pr_state(30, "pin-bump/20261129", BOT, BASE, false, "CLOSED"),
        pr(28, "pin-bump/20261128"),
        pr_state(31, "pin-bump/20261127", BOT, BASE, false, "CLOSED"),
        pr_state(32, "pin-bump/20261126", BOT, BASE, false, "MERGED"),
        pr(29, "pin-bump/20261129"),
    ]);
    replies(&case, &[(&rows, 0), ("", 0), ("", 0)])?;

    outcome(&case, 0, &[list_call(), comment_call(28, 29), close_call(28)])?;
    Ok(())
}

#[test]
fn non_bump_prs_and_invalid_date_lookalikes_are_left_alone() -> TestResult {
    let case = Case::new("mixed")?;
    let scripted = vec![
        pr(24, "pin-bump/20260101"),
        pr(25, "pin-bump/20251201"),
        pr(26, "pin-bump/20000229"),
        pr(27, "pin-bump/20240229"),
        pr(28, "pin-bump/20261128"),
        pr(29, "pin-bump/20261129"),
        pr_with(50, "pin-bump/20261127", "octo", BASE, false),
        pr_with(51, "pin-bump/20261127", "dependabot[bot]", BASE, false),
        pr_with(52, "pin-bump/20261127", BOT, "other", false),
        pr_with(53, "pin-bump/20261127", BOT, BASE, true),
        pr_with(54, "pinbump/20261127", BOT, BASE, false),
        pr_with(55, "pin-bump/2026112", BOT, BASE, false),
        pr_with(56, "pin-bump/202611270", BOT, BASE, false),
        pr_with(57, "pin-bump/notadate", BOT, BASE, false),
        pr_with(58, "feature/older", BOT, BASE, false),
        pr_with(59, "pin-bump/20261130", "octo", BASE, false),
        pr_with(60, "pin-bump/20260230", BOT, BASE, false),
        pr_with(61, "pin-bump/20260229", BOT, BASE, false),
        pr_with(62, "pin-bump/20261301", BOT, BASE, false),
        pr_with(63, "pin-bump/00000101", BOT, BASE, false),
        pr_with(64, "pin-bump/$(id)", BOT, BASE, false),
        pr_with(65, "pin-bump/20261127", "app/github-actions[bot]", BASE, false),
        pr_with(66, "pin-bump/19000229", BOT, BASE, false),
        pr_with(70, "pin-bump/20261129", BOT, BASE, true),
        pr_with(71, "pin-bump/20261129", BOT, "other", false),
    ];
    let rows = list(&scripted);
    let mut scripted_replies: Vec<(&str, i32)> = vec![(&rows, 0)];
    scripted_replies.extend([("", 0); 10]);
    replies(&case, &scripted_replies)?;

    let mut expected = vec![list_call()];
    for number in [24, 25, 26, 27, 28] {
        expected.push(comment_call(number, 29));
        expected.push(close_call(number));
    }
    outcome(&case, 0, &expected)?;
    Ok(())
}

#[test]
fn invalid_branch_shapes_and_impossible_dates_are_refused_before_gh() -> TestResult {
    for (name, branch) in [
        ("prefix", "pinbump/20261129"),
        ("short", "pin-bump/2026112"),
        ("long", "pin-bump/202611290"),
        ("nondigit", "pin-bump/2026112x"),
        ("metachar", "pin-bump/20261129;id"),
        ("month-13", "pin-bump/20261301"),
        ("month-00", "pin-bump/20260010"),
        ("feb-29-nonleap", "pin-bump/20260229"),
        ("feb-29-century-nonleap", "pin-bump/19000229"),
        ("feb-30", "pin-bump/20260230"),
        ("apr-31", "pin-bump/20260431"),
        ("day-00", "pin-bump/20261100"),
        ("year-0000", "pin-bump/00000101"),
    ] {
        let case = Case::new(&format!("bad-branch-{name}"))?;
        let out = run_branch(&case, branch)?;
        assert_exit(&out, 1);
        assert_calls(&case, &[]);
    }

    for date in ["20240229", "20000229", "20260101", "20261201"] {
        let branch = format!("pin-bump/{date}");
        let case = Case::new(&format!("good-branch-{date}"))?;
        let rows = list(&[pr(29, &branch)]);
        replies(&case, &[(&rows, 0)])?;
        let out = run_branch(&case, &branch)?;
        assert_exit(&out, 0);
        assert_calls(&case, &[list_call()]);
    }
    Ok(())
}

#[test]
fn malformed_listings_and_ids_are_refused_without_any_write() -> TestResult {
    let base = pr(28, "pin-bump/20261128");
    let mutate = |from: &str, to: &str| format!("[{}]", base.replace(from, to));
    let cases: [(&str, String, i32); 19] = [
        ("gh-fails", String::new(), 1),
        ("blank-output", String::new(), 0),
        ("whitespace-output", " \n".into(), 0),
        ("not-json", "not json".into(), 0),
        ("object", r#"{"number":29}"#.into(), 0),
        ("two-arrays", "[] []".into(), 0),
        ("duplicate", format!("[{}]", [base.clone(), base.clone()].join(",")), 0),
        ("missing-state", mutate("\"state\":\"OPEN\",", ""), 0),
        ("missing-author", mutate("\"author\":{\"login\":\"app/github-actions\"},", ""), 0),
        ("missing-login", mutate("\"login\":\"app/github-actions\"", ""), 0),
        ("missing-cross", mutate(",\"isCrossRepository\":false", ""), 0),
        ("missing-base", mutate(",\"baseRefName\":\"mommy\"", ""), 0),
        ("string-number", mutate("\"number\":28", "\"number\":\"28\""), 0),
        ("float-number", mutate("\"number\":28", "\"number\":28.5"), 0),
        ("decimal-number", mutate("\"number\":28", "\"number\":28.0"), 0),
        ("zero-number", mutate("\"number\":28", "\"number\":0"), 0),
        ("negative-number", mutate("\"number\":28", "\"number\":-1"), 0),
        ("flag-number", mutate("\"number\":28", "\"number\":\"--repo\""), 0),
        ("bad-state", mutate("\"OPEN\"", "\"open\""), 0),
    ];
    for (name, out, code) in &cases {
        let case = Case::new(&format!("list-bad-{name}"))?;
        replies(&case, &[(out.as_str(), *code)])?;
        outcome(&case, 1, &[list_call()])?;
    }
    Ok(())
}

#[test]
fn listing_at_the_limit_is_refused_as_possibly_truncated() -> TestResult {
    let case = Case::new("truncated")?;
    let rows: Vec<String> = (1..=1000).map(|i| pr(i, "pin-bump/20201128")).collect();
    let listing = list(&rows);
    replies(&case, &[(&listing, 0)])?;

    outcome(&case, 1, &[list_call()])?;
    Ok(())
}

#[test]
fn ambiguous_or_newer_initial_listing_refuses_before_any_write() -> TestResult {
    let cases = [
        ("human-today", list(&[pr(28, "pin-bump/20261128"), pr_with(62, "pin-bump/20261129", "octo", BASE, false)])),
        ("two-today", list(&[pr(29, "pin-bump/20261129"), pr(61, "pin-bump/20261129")])),
        ("newer-bot", list(&[pr(28, "pin-bump/20261128"), pr(60, "pin-bump/20261130")])),
        ("newer-bot-dec", list(&[pr(28, "pin-bump/20261128"), pr(60, "pin-bump/20261201")])),
        ("newer-bot-jan", list(&[pr(28, "pin-bump/20261128"), pr(60, "pin-bump/20270101")])),
        ("newer-bot-carried", list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261129"), pr(60, "pin-bump/20261130")])),
    ];
    for (name, rows) in cases {
        let case = Case::new(&format!("initial-refuse-{name}"))?;
        replies(&case, &[(&rows, 0)])?;
        outcome(&case, 1, &[list_call()])?;
    }
    Ok(())
}

#[test]
fn post_create_listing_must_show_exactly_one_qualifying_open_replacement() -> TestResult {
    let first = list(&[pr(28, "pin-bump/20261128")]);
    let variants = [
        ("missing", list(&[pr(28, "pin-bump/20261128")]), 0),
        ("mismatched-head", list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261128")]), 0),
        ("closed-replacement", list(&[pr(28, "pin-bump/20261128"), pr_state(29, "pin-bump/20261129", BOT, BASE, false, "CLOSED")]), 0),
        ("fork-replacement", list(&[pr(28, "pin-bump/20261128"), pr_with(29, "pin-bump/20261129", BOT, BASE, true)]), 0),
        ("wrong-base-replacement", list(&[pr(28, "pin-bump/20261128"), pr_with(29, "pin-bump/20261129", BOT, "other", false)]), 0),
        ("human-replacement", list(&[pr(28, "pin-bump/20261128"), pr_with(29, "pin-bump/20261129", "octo", BASE, false)]), 0),
        (
            "conflict-replacement",
            list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261129"), pr_with(30, "pin-bump/20261129", "octo", BASE, false)]),
            0,
        ),
        ("two-replacements", list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261129"), pr(30, "pin-bump/20261129")]), 0),
        ("newer", list(&[pr(28, "pin-bump/20261128"), pr(29, "pin-bump/20261129"), pr(60, "pin-bump/20261130")]), 0),
        ("lookup-fails", String::new(), 1),
        ("blank-output", String::new(), 0),
        ("malformed-row", r#"[{"number":28}]"#.to_string(), 0),
    ];
    for (name, fresh, code) in variants {
        let case = Case::new(&format!("post-create-{name}"))?;
        replies(&case, &[(&first, 0), ("https://github.example/octo/agentgear/pull/29\n", 0), (&fresh, code)])?;
        let out = run(&case)?;
        assert_exit(&out, 1);
        let got = calls(&case);
        assert_eq!(got.len(), 3, "{name}: only the two listings and the create; got {got:?}");
        assert_eq!(got[0], list_call(), "{name}");
        assert!(is_create_call(&got[1]), "{name}: create argv {:?}", got[1]);
        assert_eq!(got[2], list_call(), "{name}");
    }
    Ok(())
}

#[test]
fn failed_create_closes_nothing() -> TestResult {
    let case = Case::new("create-fail")?;
    let first = list(&[pr(28, "pin-bump/20261128")]);
    replies(&case, &[(&first, 0), ("", 1)])?;

    let out = run(&case)?;
    assert_exit(&out, 1);
    let got = calls(&case);
    assert_eq!(got.len(), 2, "the create failed and nothing else ran; got {got:?}");
    assert_eq!(got[0], list_call());
    assert!(is_create_call(&got[1]));
    Ok(())
}

#[test]
fn close_failure_still_tries_every_other_older_pr_and_reds_the_step() -> TestResult {
    let case = Case::new("close-fail")?;
    let rows = list(&[pr(28, "pin-bump/20261128"), pr(26, "pin-bump/20261126"), pr(27, "pin-bump/20261127"), pr(29, "pin-bump/20261129")]);
    replies(&case, &[(&rows, 0), ("", 0), ("", 0), ("", 0), ("", 1), ("", 0), ("", 0)])?;

    let out = run(&case)?;
    assert_exit(&out, 1);
    assert_calls(
        &case,
        &[list_call(), comment_call(26, 29), close_call(26), comment_call(27, 29), close_call(27), comment_call(28, 29), close_call(28)],
    );
    assert!(stderr(&out).contains("#27"), "stderr: {}", stderr(&out));
    Ok(())
}

#[test]
fn comment_failure_skips_that_close_and_reds_the_step() -> TestResult {
    let case = Case::new("comment-fail")?;
    let rows = list(&[pr(28, "pin-bump/20261128"), pr(27, "pin-bump/20261127"), pr(29, "pin-bump/20261129")]);
    replies(&case, &[(&rows, 0), ("", 1), ("", 0), ("", 0)])?;

    let out = run(&case)?;
    assert_exit(&out, 1);
    assert_calls(&case, &[list_call(), comment_call(27, 29), comment_call(28, 29), close_call(28)]);
    assert!(stderr(&out).contains("#27"), "stderr: {}", stderr(&out));
    Ok(())
}

#[test]
fn missing_required_env_is_refused_before_any_gh_call() -> TestResult {
    for var in ["BRANCH", "LEG_LIST", "GITHUB_SERVER_URL", "GITHUB_REPOSITORY", "GITHUB_RUN_ID"] {
        let case = Case::new(&format!("missing-env-{var}"))?;
        let mut cmd = command(&case, &case.branch);
        cmd.env_remove(var);
        let out = cmd.output()?;
        assert_exit(&out, 1);
        assert_calls(&case, &[]);
    }
    Ok(())
}

#[test]
fn missing_gh_or_jq_is_refused_before_any_gh_call() -> TestResult {
    for (name, shim_on_path) in [("no-jq", true), ("no-gh", false)] {
        let case = Case::new(&format!("tools-{name}"))?;
        let tools = case.root().join("tools");
        fs::create_dir_all(&tools)?;
        symlink("/bin/bash", tools.join("bash"))?;
        let mut path = OsString::from(&tools);
        if shim_on_path {
            path.push(":");
            path.push(case.shim());
        }
        let mut cmd = command(&case, &case.branch);
        cmd.env("PATH", path);
        let out = cmd.output()?;
        assert_exit(&out, 1);
        assert_calls(&case, &[]);
    }
    Ok(())
}
