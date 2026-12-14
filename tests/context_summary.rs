//! Offline summaries must never include user text or repository identifiers.
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

const CANARY: &str = "confidential_marker";

fn context(root: &Path, args: &[&str]) -> Output {
    // An instrumented child must not write its profile into the searched workspace.
    let profiles = TempDir::new().unwrap();
    let profile_file = std::env::var_os("LLVM_PROFILE_FILE")
        .filter(|path| Path::new(path).is_absolute())
        .unwrap_or_else(|| profiles.path().join("context-%p.profraw").into_os_string());
    Command::new(env!("CARGO_BIN_EXE_rejentt"))
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("LLVM_PROFILE_FILE", profile_file)
        .arg("context")
        .args(args)
        .output()
        .unwrap()
}

fn compare(root: &Path, goal: &str, map: bool) -> Value {
    let mut args = vec!["--goal", goal, "--workspace", CANARY];
    if map {
        args.push("--repository-map");
    }
    let raw = context(root, &args);
    assert!(raw.status.success() && raw.stderr.is_empty());
    let full: Value = serde_json::from_slice(&raw.stdout).unwrap();
    assert!(full.get("model_window_occupancy").is_none());
    args.push("--summary");
    let result = context(root, &args);
    assert!(
        result.status.success() && result.stderr.is_empty(),
        "context summary failed: {}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!String::from_utf8_lossy(&result.stdout).contains(CANARY));
    let summary: Value = serde_json::from_slice(&result.stdout).unwrap();
    let entries = full[if map { "modules" } else { "snippets" }]
        .as_array()
        .unwrap();
    let mut expected = json!({
        "kind": if map {"module_map"} else {"bounded_search"},
        "entries": entries.len(),
        "entry_bytes": serde_json::to_vec(entries).unwrap().len(),
        "entry_byte_limit": 4096,
        "stale_skipped": full["stale_skipped"],
        "oversized_skipped": full["oversized_skipped"],
        "truncated": full["truncated"],
        "model_window_occupancy":"unknown"
    });
    if !map {
        expected["neutralized_lines"] = full["neutralized_lines"].clone();
    }
    assert_eq!(summary, expected);
    summary
}

#[test]
fn summaries_keep_both_retrieval_modes_private_and_measured() {
    let root = TempDir::new().unwrap();
    let workspace = root.path().join(CANARY);
    fs::create_dir_all(workspace.join("src")).unwrap();
    for map in [false, true] {
        let empty = compare(root.path(), CANARY, map);
        assert_eq!(empty["entries"], 0);
        assert_eq!(empty["entry_bytes"], 2);
    }
    fs::write(workspace.join("src/lib.rs"), format!("pub mod {CANARY};\n")).unwrap();
    for map in [false, true] {
        let summary = compare(root.path(), CANARY, map);
        assert_eq!(summary["entries"], 1);
    }
    let goal = format!("{} {CANARY}", "x".repeat(4097));
    assert_eq!(compare(root.path(), &goal, false)["truncated"], true);
    let many = (0..160)
        .map(|i| format!("pub mod {CANARY}_{i};\n"))
        .collect::<String>();
    fs::write(workspace.join("src/lib.rs"), many).unwrap();
    assert_eq!(compare(root.path(), CANARY, true)["truncated"], true);
}

#[test]
fn summary_diagnostics_do_not_echo_inputs() {
    let root = TempDir::new().unwrap();
    for args in [
        &["--goal", CANARY, "--workspace", CANARY, "--summary"][..],
        &[
            "--goal",
            CANARY,
            "--repository-map",
            "--summary",
            "--workspace",
            CANARY,
        ],
        &[CANARY, "--summary"],
        &["--summary", "--goal", CANARY, "--summary"],
        &["--summary", "--goal"],
    ] {
        let result = context(root.path(), args);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(!error.contains(CANARY));
        assert!(!error.contains(&*root.path().to_string_lossy()));
        assert!(error.contains("cannot summarize repository context"));
    }
    let help = context(root.path(), &["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--summary"));
}

#[test]
fn summary_is_a_switch_only_outside_literal_values() {
    let root = TempDir::new().unwrap();
    fs::create_dir(root.path().join("--summary")).unwrap();
    for args in [
        vec!["--goal", "--summary"],
        vec!["--goal", "search", "--workspace", "--summary"],
    ] {
        let raw = context(root.path(), &args);
        assert!(raw.status.success() && raw.stderr.is_empty());
        let full: Value = serde_json::from_slice(&raw.stdout).unwrap();
        assert!(full["snippets"].is_array());
        assert!(full.get("model_window_occupancy").is_none());

        let mut summary = args;
        summary.push("--summary");
        let result = context(root.path(), &summary);
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "context summary failed: {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        );
        let counts: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(counts["entry_bytes"], full["bytes"]);
        assert_eq!(counts["model_window_occupancy"], "unknown");
        assert!(counts.get("snippets").is_none());
    }
}
