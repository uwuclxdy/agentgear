//! Hermetic controls for the strict `claude plugin list --json` observation the
//! lifecycle suites assert through: no CLI and no environment.

mod common;

use std::process::{ExitStatus, Output};

use common::{PluginRow, plugin_row};

const ID: &str = "ez-fixture-plugin@ez-fixture-plugin";
const VERSION: &str = "0.1.5";
const CACHE: &str = "/cfg/plugins/cache/ez-fixture-plugin/ez-fixture-plugin/0.1.5";

#[cfg(unix)]
fn exit_status(success: bool) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(i32::from(!success) << 8)
}

#[cfg(windows)]
fn exit_status(success: bool) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt;
    ExitStatus::from_raw(u32::from(!success))
}

fn output(success: bool, stdout: impl Into<Vec<u8>>) -> Output {
    Output { status: exit_status(success), stdout: stdout.into(), stderr: Vec::new() }
}

fn fixture(enabled: bool) -> PluginRow {
    PluginRow { enabled, version: Some(VERSION.to_owned()), install_path: Some(CACHE.to_owned()) }
}

#[test]
fn observes_an_enabled_fixture_beside_a_mixed_pretty_list() {
    let body = format!(
        r#"[
            {{"id": "cc-helper@builtin", "version": "0.2.0", "scope": "user", "enabled": false,
             "installPath": "/cfg/plugins/cache/cc-helper/0.2.0",
             "installedAt": "2026-11-29T00:00:00.000Z", "lastUpdated": "2026-11-29T00:00:00.000Z"}},
            {{"id": "{ID}", "version": "{VERSION}", "scope": "user", "enabled": true,
             "installPath": "{CACHE}", "errors": []}}
        ]"#
    );
    assert_eq!(plugin_row(&output(true, body), ID), Ok(Some(fixture(true))));
    assert_eq!(plugin_row(&output(true, "[]"), ID), Ok(None));
    assert_eq!(plugin_row(&output(true, " [ ] "), ID), Ok(None));
}

#[test]
fn present_disabled_and_absent_fixture_differ() {
    let disabled = format!(r#"[{{"id": "{ID}", "enabled": false}}, {{"id": "cc-helper@builtin", "enabled": true}}]"#);
    assert_eq!(plugin_row(&output(true, disabled), ID), Ok(Some(PluginRow { enabled: false, version: None, install_path: None })));
    let unrelated_disabled = r#"[{"id": "cc-helper@builtin", "enabled": false}]"#;
    assert_eq!(plugin_row(&output(true, unrelated_disabled), ID), Ok(None));
    let unrelated_enabled = r#"[{"id": "cc-helper@builtin", "enabled": true}]"#;
    assert_eq!(plugin_row(&output(true, unrelated_enabled), ID), Ok(None));
}

#[test]
fn matches_only_the_exact_id() {
    let lookalikes = format!(
        r#"[
            {{"id": "ez-fixture-plugin@ez.fixture", "enabled": true}},
            {{"id": "x{ID}", "enabled": true}},
            {{"id": "{ID}-next", "enabled": true}},
            {{"id": "EZ-FIXTURE-PLUGIN@EZ-FIXTURE-PLUGIN", "enabled": true}},
            {{"id": "other@other", "enabled": true, "installPath": "/cache/{ID}"}}
        ]"#
    );
    assert_eq!(plugin_row(&output(true, lookalikes), ID), Ok(None));
    let with_target = format!(
        r#"[
            {{"id": "ez-fixture-plugin@ez.fixture", "enabled": true}},
            {{"id": "x{ID}", "enabled": true}},
            {{"id": "{ID}-next", "enabled": true}},
            {{"id": "EZ-FIXTURE-PLUGIN@EZ-FIXTURE-PLUGIN", "enabled": true}},
            {{"id": "other@other", "enabled": true, "installPath": "/cache/{ID}"}},
            {{"id": "{ID}", "enabled": true, "version": "{VERSION}", "installPath": "{CACHE}"}}
        ]"#
    );
    assert_eq!(plugin_row(&output(true, with_target), ID), Ok(Some(fixture(true))));
}

#[test]
fn an_unrelated_row_never_masks_the_target_fields() {
    let mixed = format!(
        r#"[
            {{"id": "other@other", "enabled": true, "version": "{VERSION}", "installPath": "{CACHE}"}},
            {{"id": "{ID}", "enabled": false, "version": "0.0.1", "installPath": "/wrong/0.0.1"}}
        ]"#
    );
    assert_eq!(
        plugin_row(&output(true, mixed), ID),
        Ok(Some(PluginRow { enabled: false, version: Some("0.0.1".to_owned()), install_path: Some("/wrong/0.0.1".to_owned()) }))
    );
    let mirror = format!(
        r#"[
            {{"id": "other@other", "enabled": false, "version": "{VERSION}", "installPath": "{CACHE}"}},
            {{"id": "{ID}", "enabled": true, "version": "0.0.1", "installPath": "/wrong/0.0.1"}}
        ]"#
    );
    assert_eq!(
        plugin_row(&output(true, mirror), ID),
        Ok(Some(PluginRow { enabled: true, version: Some("0.0.1".to_owned()), install_path: Some("/wrong/0.0.1".to_owned()) }))
    );
    let target_first_missing = format!(
        r#"[
            {{"id": "{ID}", "enabled": true}},
            {{"id": "other@other", "enabled": false, "version": "{VERSION}", "installPath": "{CACHE}"}}
        ]"#
    );
    assert_eq!(
        plugin_row(&output(true, target_first_missing), ID),
        Ok(Some(PluginRow { enabled: true, version: None, install_path: None }))
    );
    let target_first_conflicting = format!(
        r#"[
            {{"id": "{ID}", "enabled": false, "version": "0.0.1", "installPath": "/wrong/0.0.1"}},
            {{"id": "other@other", "enabled": true, "version": "{VERSION}", "installPath": "{CACHE}"}}
        ]"#
    );
    assert_eq!(
        plugin_row(&output(true, target_first_conflicting), ID),
        Ok(Some(PluginRow { enabled: false, version: Some("0.0.1".to_owned()), install_path: Some("/wrong/0.0.1".to_owned()) }))
    );
}

#[test]
fn rejects_a_failed_list_command() {
    if let Ok(observed) = plugin_row(&output(false, "[]"), ID) {
        panic!("a failed command must not read as {observed:?}");
    }
}

#[test]
fn rejects_a_malformed_list() {
    for body in [
        "",
        "   \n\t ",
        "garbage",
        r#"{"id": "ez-fixture-plugin@ez-fixture-plugin", "enabled": true}"#,
        r#""rows""#,
        "42",
        "null",
        "[1]",
        r#"[{"enabled": true}]"#,
        r#"[{"id": 7, "enabled": true}]"#,
        r#"[{"id": "ez-fixture-plugin@ez-fixture-plugin"}]"#,
        r#"[{"id": "ez-fixture-plugin@ez-fixture-plugin", "enabled": "true"}]"#,
        r#"[{"id": "cc-helper@builtin", "enabled": true}, {"id": "ez-fixture-plugin@ez-fixture-plugin"}]"#,
    ] {
        if let Ok(observed) = plugin_row(&output(true, body), ID) {
            panic!("malformed body parsed as {observed:?}: {body}");
        }
    }
    let mut invalid_utf8 = br#"[{"id":"ez-fixture-plugin@ez-fixture-plugin","enabled":true,"installPath":""#.to_vec();
    invalid_utf8.push(0xFF);
    invalid_utf8.extend_from_slice(br#""}]"#);
    if let Ok(observed) = plugin_row(&output(true, invalid_utf8), ID) {
        panic!("non-UTF-8 stdout parsed as {observed:?}");
    }
}

#[test]
fn rejects_duplicate_rows_for_the_fixture_id() {
    let duplicate = format!(r#"[{{"id": "{ID}", "enabled": true}}, {{"id": "{ID}", "enabled": false}}]"#);
    if let Ok(observed) = plugin_row(&output(true, duplicate), ID) {
        panic!("duplicate exact ids must be ambiguous, got {observed:?}");
    }
}
