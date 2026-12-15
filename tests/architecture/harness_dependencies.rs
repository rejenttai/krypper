use super::*;

#[test]
fn production_harness_modules_do_not_import_agent_loop() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/harness");
    let violations = scan_harness_layer_dependencies(&root);

    assert!(
        violations.is_empty(),
        "production Harness modules must not import agent_loop:\n{}",
        violations.join("\n")
    );
}

#[test]
fn harness_guard_rejects_agent_loop_paths_aliases_globs_reexports_and_macros() {
    let source = r#"
        use crate::{agent_loop::{WorkspaceAction, WorkspaceObservation}};
        pub use crate::agent_loop as turn_api;
        use turn_api::GoalTurnResult;
        mod nested {
            fn qualified() { let _: crate::agent_loop::GoalTurnStopReason; }
        }
        macro_rules! hidden_dependency {
            () => { use crate::agent_loop::*; };
        }
        #[cfg(test)]
        mod tests {
            use crate::agent_loop::WorkspaceAction;
        }
    "#;

    let violations = scan_harness_layer_source(source, "harness_agent_loop_fixture.rs");

    assert!(violations.len() >= 5, "{violations:?}");
}

#[test]
fn harness_guard_rejects_root_globs_that_can_import_agent_loop() {
    let source = r#"
        use crate::*;
        use crate as root_api;
        use root_api::*;
        macro_rules! hidden_root_glob {
            () => { use crate::*; };
        }
    "#;

    let violations = scan_harness_layer_source(source, "harness_root_glob_fixture.rs");

    assert!(violations.len() >= 3, "{violations:?}");
}

#[test]
fn harness_guard_ignores_agent_loop_dependencies_under_cfg_test() {
    let source = r#"
        #[cfg(test)]
        mod tests {
            use crate::agent_loop::{self, WorkspaceAction};
            fn qualified() { let _: crate::agent_loop::GoalTurnStopReason; }
            macro_rules! test_only_dependency {
                () => { use crate::agent_loop::*; };
            }
        }
    "#;

    let violations = scan_harness_layer_source(source, "harness_test_only_agent_loop_fixture.rs");

    assert!(violations.is_empty(), "{violations:?}");
}

#[test]
fn harness_guard_allows_other_product_layers() {
    let source = r#"
        use crate::brain::WorkspacePlan;
        use crate::contracts::goal_turn::WorkspaceObservation;
    "#;

    let violations = scan_harness_layer_source(source, "harness_allowed_dependencies_fixture.rs");

    assert!(violations.is_empty(), "{violations:?}");
}

#[test]
fn harness_guard_fails_closed_on_conditional_path_modules() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src/harness");
    fs::create_dir_all(&source_directory).unwrap();
    fs::write(temporary.path().join("src/lib.rs"), "pub mod agent_loop;").unwrap();
    let root = source_directory.join("mod.rs");
    fs::write(
        &root,
        r#"#[cfg_attr(any(unix, windows), path = "alternate.rs")] mod optional;"#,
    )
    .unwrap();
    fs::write(source_directory.join("optional.rs"), "pub fn safe() {}").unwrap();
    fs::write(
        source_directory.join("alternate.rs"),
        "use crate::agent_loop::GoalTurnResult;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&root);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("conditional path")),
        "conditional module paths must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_inline_path_modules() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src/harness");
    let default_module_directory = source_directory.join("inline");
    fs::create_dir_all(&default_module_directory).unwrap();
    fs::write(temporary.path().join("src/lib.rs"), "pub mod agent_loop;").unwrap();
    let root = source_directory.join("mod.rs");
    fs::write(
        &root,
        r#"#[path = "inline_alternate.rs"] mod inline { mod child; }"#,
    )
    .unwrap();
    fs::write(
        source_directory.join("inline_alternate.rs"),
        "pub fn safe() {}",
    )
    .unwrap();
    fs::write(
        default_module_directory.join("child.rs"),
        "pub fn safe() {}",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&root);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("inline path")),
        "inline module paths must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_crate_root_aliases_to_agent_loop() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; pub use crate::agent_loop as turn_api;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "crate-root re-exports of agent_loop must be rejected: {violations:?}"
    );
}
