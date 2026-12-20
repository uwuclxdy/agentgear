//! Strict observation of `claude plugin list --json` for the lifecycle tests:
//! each asserts the fixture's own exact `<name>@<mkt>` row, never the raw body.
//! The real list also carries CC's built-in plugins (which no lifecycle op
//! removes), and a string scan of the body also matches another row's id or
//! fields. A failed command or malformed body is an error, never an absence.

use std::process::Output;

use serde_json::Value;

/// The fields the lifecycle tests assert on one plugin row.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PluginRow {
    pub(crate) enabled: bool,
    pub(crate) version: Option<String>,
    pub(crate) install_path: Option<String>,
}

/// The row with exactly `id` in a finished `claude plugin list --json` run.
///
/// `Ok(None)` means no row carries exactly `id`; `Ok(Some(row))` carries that
/// row whether enabled or disabled. A failed command, non-UTF-8 or non-JSON
/// stdout, a non-array body, a row missing or mistyping `id`/`enabled`, or
/// duplicate rows carrying `id` are errors, never an absence.
pub(crate) fn plugin_row(out: &Output, id: &str) -> Result<Option<PluginRow>, String> {
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("`claude plugin list --json` failed:\n{}", stderr.trim()));
    }
    let body = std::str::from_utf8(&out.stdout).map_err(|err| format!("`claude plugin list --json` stdout is not UTF-8: {err}"))?;
    let rows: Vec<Value> = serde_json::from_str(body).map_err(|err| format!("`claude plugin list --json` is not a JSON array: {err}"))?;
    let mut target = None;
    for (index, value) in rows.iter().enumerate() {
        let (row_id, row) = parse_row(index, value)?;
        if row_id != id {
            continue;
        }
        if target.is_some() {
            return Err(format!("`claude plugin list --json` has more than one row with id `{id}`"));
        }
        target = Some(row);
    }
    Ok(target)
}

fn parse_row(index: usize, value: &Value) -> Result<(String, PluginRow), String> {
    let Some(object) = value.as_object() else {
        return Err(format!("`claude plugin list --json` row {index} is not an object"));
    };
    let Some(id) = object.get("id").and_then(Value::as_str) else {
        return Err(format!("`claude plugin list --json` row {index} has no string `id`"));
    };
    let Some(enabled) = object.get("enabled").and_then(Value::as_bool) else {
        return Err(format!("`claude plugin list --json` row {index} has no bool `enabled`"));
    };
    let version = object.get("version").and_then(Value::as_str).map(str::to_owned);
    let install_path = object.get("installPath").and_then(Value::as_str).map(str::to_owned);
    Ok((id.to_owned(), PluginRow { enabled, version, install_path }))
}
