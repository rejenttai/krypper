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
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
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

#[test]
fn harness_guard_resolves_aliases_of_the_crate_root() {
    for crate_root in [
        "pub mod agent_loop; pub use crate as public_root;",
        "pub mod agent_loop; extern crate self as public_root;",
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let source_directory = temporary.path().join("src");
        let harness_directory = source_directory.join("harness");
        fs::create_dir_all(&harness_directory).unwrap();
        fs::write(source_directory.join("lib.rs"), crate_root).unwrap();
        fs::write(
            source_directory.join("agent_loop.rs"),
            "pub struct WorkspaceObservation;",
        )
        .unwrap();
        fs::write(
            harness_directory.join("mod.rs"),
            "use crate::public_root::agent_loop::WorkspaceObservation;",
        )
        .unwrap();

        let violations = scan_harness_layer_dependencies(&harness_directory);

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("forbidden application module")),
            "crate-root self aliases must expose forbidden module routes: {crate_root}: {violations:?}"
        );
    }
}

#[test]
fn harness_guard_resolves_agent_loop_reexports_inside_inline_root_modules() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                pub use crate::agent_loop as turn_api;
            }
            pub use crate::api as public_api;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::public_api::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "inline module re-exports of agent_loop must be rejected: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_grouped_self_reexports_to_agent_loop() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                pub use crate::agent_loop as turn_api;
            }
            pub mod facade {
                pub use crate::api::{self};
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::facade::api::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "grouped `self` re-exports must preserve the exported prefix route: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_grouped_self_import_aliases_to_agent_loop() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                pub use crate::agent_loop as turn_api;
            }
            pub mod facade {
                pub use crate::api::{self};
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        r#"
            use crate::facade::{self};
            fn use_facade() {
                let _: facade::api::turn_api::WorkspaceObservation;
            }
        "#,
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "grouped `self` imports must preserve their binding and source prefix: {violations:?}"
    );
}

#[test]
fn harness_guard_does_not_treat_private_nested_imports_as_crate_root_reexports() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                use crate::agent_loop as turn_api;
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::api::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .all(|violation| !violation.contains("forbidden application module")),
        "private imports from another module are not crate-root re-exports: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_agent_loop_reexports_in_external_root_modules() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; pub mod api; pub use crate::api as public_api;",
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        source_directory.join("api.rs"),
        "pub use crate::agent_loop as turn_api;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::public_api::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "external module re-exports of agent_loop must be rejected: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_root_and_nested_type_aliases_to_agent_loop() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub type TurnObservation = crate::agent_loop::WorkspaceObservation;
            pub mod api {
                pub type ApiObservation = crate::agent_loop::WorkspaceObservation;
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::{TurnObservation, api::ApiObservation};",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .filter(|violation| violation.contains("forbidden application module"))
            .count()
            >= 2,
        "root and nested type aliases to agent_loop must be rejected: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_macros_that_generate_crate_root_facades() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            macro_rules! export_turn_api {
                () => { pub mod api { pub use crate::agent_loop as turn_api; } };
            }
            export_turn_api!();
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::api::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("macro")),
        "macro-generated crate-root re-exports must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_opaque_macro_calls_inside_macro_definitions() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            macro_rules! emit_facade {
                () => { opaque_macros::emit_facade!(); };
            }
            emit_facade!();
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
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
            .any(|violation| violation.contains("crate-root macro `emit_facade`")),
        "a locally defined macro that calls an uninspected macro may generate a crate-root facade: {violations:?}"
    );
}

#[test]
fn harness_guard_rejects_globs_that_hide_forbidden_crate_root_aliases() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                pub use crate::agent_loop as turn_api;
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::api::*; use crate::api as api_facade; use api_facade::*; use turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .filter(|violation| violation.contains("glob import uses a forbidden"))
            .count()
            >= 2,
        "direct and aliased globs must not hide a forbidden crate-root alias: {violations:?}"
    );
}

#[test]
fn harness_guard_rejects_super_globs_that_hide_nested_forbidden_aliases() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod facade {
                pub use crate::agent_loop as turn_api;
            }
            pub mod harness;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub mod api; mod nested;").unwrap();
    fs::write(
        harness_directory.join("api.rs"),
        "pub use crate::facade as api_facade;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("nested.rs"),
        "use super::api::*; fn observe() { let _: api_facade::turn_api::WorkspaceObservation; }",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("glob import uses a forbidden")),
        "a parent-module glob must not hide a nested forbidden alias: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_parent_relative_aliases_in_child_modules() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod facade {
                pub use crate::agent_loop as turn_api;
            }
            pub mod harness;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use super::facade as facade_alias; mod nested;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("nested.rs"),
        "use super::facade_alias::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "a parent-relative alias must resolve from its declaration module: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_chained_parent_relative_aliases_in_child_modules() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod facade {
                pub use crate::agent_loop as turn_api;
            }
            pub mod harness;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use super::facade as facade_alias; mod nested;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("nested.rs"),
        "use super::facade_alias as child_facade; fn observe() { let _: child_facade::turn_api::WorkspaceObservation; }",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "a chained parent-relative alias must resolve through its declaration scopes: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_self_aliases_through_existing_imports() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod facade {
                pub use crate::agent_loop as turn_api;
            }
            pub mod harness;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use super::facade as facade_alias; use self::facade_alias as facade_alias2; fn observe() { let _: facade_alias2::turn_api::WorkspaceObservation; }",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "a self-relative alias must resolve through an existing import in its declaration scope: {violations:?}"
    );
}

#[test]
fn harness_guard_does_not_trust_interpolated_macros_named_after_prelude_macros() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            macro_rules! format {
                ($format:ident) => { $format!(); };
            }
            format!(opaque_facade_macro);
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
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
            .any(|violation| violation.contains("crate-root macro `format`")),
        "a macro metavariable invocation must not be trusted as the prelude macro: {violations:?}"
    );
}

#[test]
fn harness_guard_does_not_trust_same_named_macro_definitions_in_other_scopes() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {}
            pub mod local_macros {
                macro_rules! emit_facade { () => {} }
            }
            external_macros::emit_facade!();
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::api::turn_api::WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| { violation.contains("crate-root macro invocation `emit_facade`") }),
        "a macro invocation must match its scoped definition before being trusted: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_macro_metavariables_for_forbidden_modules() {
    let source = r#"
        macro_rules! import_from {
            ($module:ident) => { use crate::$module::WorkspaceObservation; };
        }
        fn import_observation() {
            import_from!(agent_loop);
        }
    "#;

    let violations = scan_harness_layer_source(source, "harness_macro_metavariable_fixture.rs");

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("macro hides a forbidden")),
        "macro metavariables naming forbidden modules must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_empty_uninspected_macro_invocations() {
    let source = "fn inject() { opaque::inject!(); }";

    let violations = scan_harness_layer_source(source, "harness_empty_macro_fixture.rs");

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("macro hides a forbidden")),
        "empty-token uninspected macro invocations must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_uninspected_item_attribute_macros() {
    let source = "#[opaque::inject] fn marker() {}";

    let violations = scan_harness_layer_source(source, "harness_attribute_macro_fixture.rs");

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("uninspected production Harness item attribute")),
        "item attribute macros must fail closed when their expansions are unknown: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_non_stabilizing_crate_root_alias_cycles() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod a {
                pub use crate::agent_loop as A;
                pub use crate::b as a2;
            }
            pub mod b {
                pub use crate::a as b2;
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations.iter().any(|violation| {
            violation.contains("alias graph did not stabilize")
                || violation.contains("alias graph exceeded")
        }),
        "cyclic re-export aliases must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_module_attribute_macros_in_crate_root_graph() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; #[opaque::inject_facade] pub mod api; #[opaque::inject_facade] pub struct Marker;",
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(source_directory.join("api.rs"), "pub fn safe() {} ").unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("uninspected crate-root item attribute")),
        "unknown crate-root item attribute macros must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_attributes_that_can_rewrite_private_aliases() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                #[opaque::make_public]
                use crate::agent_loop as turn_api;
                #[opaque::expose]
                type TurnObservation = crate::agent_loop::WorkspaceObservation;
            }
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::api::{turn_api::WorkspaceObservation, TurnObservation};",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    let uninspected_attributes = violations
        .iter()
        .filter(|violation| violation.contains("uninspected crate-root item attribute"))
        .count();
    assert_eq!(
        uninspected_attributes, 2,
        "private use-item and type-alias attribute macros must each fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_crate_root_glob_reexports() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; pub use crate::agent_loop::*;",
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("crate-root module glob")),
        "crate-root globs of forbidden modules must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_crate_root_wide_glob_reexports() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; pub use crate::*;",
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("crate-root module glob")),
        "crate-root-wide glob re-exports must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_globs_of_modules_with_forbidden_reexports() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                pub use crate::agent_loop as turn_api;
            }
            pub use crate::api::*;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("crate-root module glob")),
        "globs of modules exposing forbidden aliases must fail closed: {violations:?}"
    );
}
