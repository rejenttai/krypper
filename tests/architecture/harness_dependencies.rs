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
