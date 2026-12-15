use super::*;

#[test]
fn production_harness_modules_do_not_import_agent_loop() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let violations = scan_harness_layer_dependencies(root);

    assert!(
        violations.is_empty(),
        "production Harness modules must not import agent_loop:\n{}",
        violations.join("\n")
    );
}

#[test]
fn harness_guard_rejects_agent_loop_paths_aliases_globs_reexports_and_macros() {
    let cases = [
        (
            "use crate::{agent_loop::{WorkspaceAction, WorkspaceObservation}};",
            "import uses a forbidden application module",
            2,
        ),
        (
            "pub use crate::agent_loop as turn_api;",
            "import uses a forbidden application module",
            1,
        ),
        (
            "pub use crate::agent_loop as turn_api; use turn_api::GoalTurnResult;",
            "import uses a forbidden application module",
            2,
        ),
        (
            "mod nested { fn qualified() { let _: crate::agent_loop::GoalTurnStopReason; } }",
            "path imports a forbidden application module",
            1,
        ),
        (
            "macro_rules! hidden_dependency { () => { use crate::agent_loop::*; }; }",
            "macro hides a forbidden application dependency",
            1,
        ),
    ];

    for (source, expected, expected_count) in cases {
        let violations = scan_harness_layer_source(source, "harness_agent_loop_fixture.rs");
        let matches = violations
            .iter()
            .filter(|violation| violation.contains(expected))
            .count();
        assert_eq!(
            matches, expected_count,
            "expected each forbidden route to be diagnosed for {source}: {violations:?}"
        );
    }
}

#[test]
fn harness_guard_rejects_root_globs_that_can_import_agent_loop() {
    for (source, route) in [
        ("use crate::*;", "direct crate-root glob"),
        (
            "use crate as root_api; use root_api::*;",
            "crate-root glob through alias",
        ),
    ] {
        let violations = scan_harness_layer_source(source, "harness_root_glob_fixture.rs");
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("glob import uses a forbidden")),
            "{route} was not rejected: {violations:?}"
        );
    }

    let macro_violations = scan_harness_layer_source(
        "macro_rules! hidden_root_glob { () => { use crate::*; }; }",
        "harness_root_glob_macro_fixture.rs",
    );
    assert!(
        macro_violations
            .iter()
            .any(|violation| violation.contains("macro hides a forbidden application dependency")),
        "macro-token glob was not rejected independently: {macro_violations:?}"
    );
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
fn harness_guard_rejects_nested_include_macros_inside_inspected_macros() {
    let source = r#"
        fn inspect() {
            assert_eq!(include!("value.expr"), 1);
        }
    "#;

    let violations = scan_harness_layer_source(source, "harness_nested_include_fixture.rs");

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("macro hides a forbidden application dependency")),
        "an opaque include nested inside assert_eq! must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_rejects_crate_root_macros_with_nested_include_calls() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            macro_rules! included_expression {
                () => { assert_eq!(include!("value.expr"), 1); };
            }
            included_expression!();
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub fn value() -> u8 { 1 }",
    )
    .unwrap();
    fs::write(
        source_directory.join("value.expr"),
        "crate::agent_loop::value()",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("crate-root macro `included_expression`")),
        "crate-root macro includes must fail closed: {violations:?}"
    );
}

#[test]
fn harness_guard_allows_unary_negation_in_dependency_free_crate_root_macros() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            macro_rules! invert {
                ($value:expr) => { if !($value) { true } else { false } };
            }
            pub mod harness;
        "#,
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        !violations
            .iter()
            .any(|violation| violation.contains("crate-root macro `invert`")),
        "ordinary unary negation must not be mistaken for an opaque macro call: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_local_extern_crate_self_aliases() {
    for source in [
        "extern crate self as root_api; use root_api::agent_loop::WorkspaceObservation;",
        "fn observe() { extern crate self as root_api; let _: root_api::agent_loop::WorkspaceObservation; }",
    ] {
        let violations = scan_harness_layer_source(source, "harness_self_alias_fixture.rs");
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("forbidden application module")),
            "self-crate aliases in module and block scopes must be resolved: {source}: {violations:?}"
        );
    }
}

#[test]
fn harness_guard_ignores_test_only_members_but_rejects_production_members() {
    let test_only_sources = [
        "struct Record { #[cfg(test)] observation: crate::agent_loop::WorkspaceObservation }",
        "enum Record { #[cfg(test)] Test(crate::agent_loop::WorkspaceObservation) }",
        "impl Record { #[cfg(test)] fn test_only() -> crate::agent_loop::WorkspaceObservation { loop {} } }",
        "trait Record { #[cfg(test)] fn test_only() -> crate::agent_loop::WorkspaceObservation { loop {} } }",
        "fn record() { #[cfg(test)] let _: crate::agent_loop::WorkspaceObservation; }",
    ];
    let production_sources = [
        "struct Record { observation: crate::agent_loop::WorkspaceObservation }",
        "enum Record { Test(crate::agent_loop::WorkspaceObservation) }",
        "impl Record { fn production() -> crate::agent_loop::WorkspaceObservation { loop {} } }",
        "trait Record { fn production() -> crate::agent_loop::WorkspaceObservation { loop {} } }",
        "fn record() { let _: crate::agent_loop::WorkspaceObservation; }",
    ];

    for (test_only, production) in test_only_sources.iter().zip(production_sources) {
        let test_violations = scan_harness_layer_source(test_only, "harness_test_member.rs");
        assert!(
            test_violations.is_empty(),
            "{test_only}: {test_violations:?}"
        );
        let production_violations = scan_harness_layer_source(production, "harness_prod_member.rs");
        assert!(
            production_violations
                .iter()
                .any(|violation| violation.contains("forbidden application module")),
            "production member was not checked: {production}: {production_violations:?}"
        );
    }
}

#[test]
fn harness_guard_checks_path_bearing_serde_attributes_on_items_fields_variants_and_cfg_attr() {
    let forbidden_cases = [
        (
            "#[serde(from = \"crate::agent_loop::WireValue\")] struct Record;",
            "container `from`",
        ),
        (
            "struct Record { #[serde(default = \"crate::agent_loop::default_value\")] value: u8 }",
            "field `default`",
        ),
        (
            "struct Record { #[cfg_attr(feature = \"custom\", serde(deserialize_with = \"crate::agent_loop::decode\"))] value: u8 }",
            "feature-gated `deserialize_with`",
        ),
        (
            "enum Event { #[serde(serialize_with = \"crate::agent_loop::encode\")] Value }",
            "variant `serialize_with`",
        ),
    ];

    for (source, description) in forbidden_cases {
        let violations = scan_harness_layer_source(source, "harness_serde_paths.rs");
        assert_eq!(
            violations.len(),
            1,
            "{description} must produce exactly one independent diagnostic: {violations:?}"
        );
        assert!(violations[0].contains("Serde attribute references a forbidden"));
    }

    for source in [
        "struct Record { #[cfg_attr(test, serde(default = \"crate::agent_loop::test_default\"))] value: u8 }",
        "#[serde(default = \"crate::contracts::default_value\")] struct Allowed { value: u8 }",
    ] {
        let violations = scan_harness_layer_source(source, "harness_serde_paths.rs");
        assert!(
            violations.is_empty(),
            "test-only and allowed Serde paths must not produce diagnostics: {violations:?}"
        );
    }
}

#[test]
fn production_harness_scan_uses_the_module_declared_in_lib_rs() {
    let temporary = tempfile::tempdir().unwrap();
    let project_directory = temporary.path();
    let source_directory = project_directory.join("src");
    let stale_harness_directory = source_directory.join("harness");
    fs::create_dir_all(&stale_harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; #[path = \"alternate_harness.rs\"] pub mod harness;",
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(
        source_directory.join("alternate_harness.rs"),
        "use crate::agent_loop::WorkspaceObservation;",
    )
    .unwrap();
    fs::write(stale_harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    let violations = scan_harness_layer_dependencies(project_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "the scanner must follow lib.rs instead of a stale src/harness file: {violations:?}"
    );
}

#[test]
fn production_harness_scan_fails_closed_on_an_uninspected_inline_module() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    fs::create_dir_all(&source_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; pub mod harness { use crate::agent_loop::WorkspaceObservation; }",
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(temporary.path());

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("unable to inspect inline Harness module")),
        "an inline Harness declaration must be scanned or reported as unknown: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_public_aliases_through_private_bindings() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                use crate::agent_loop as hidden;
                pub type Observation = hidden::WorkspaceObservation;
            }
            pub use crate::api as facade;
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
        "use crate::api::Observation;",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "a public type alias through a private import must expose the forbidden route: {violations:?}"
    );

    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::facade::Observation;",
    )
    .unwrap();
    let facade_violations = scan_harness_layer_dependencies(&harness_directory);
    assert!(
        facade_violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "a public alias must preserve public type aliases resolved through private bindings: {facade_violations:?}"
    );

    fs::write(
        harness_directory.join("mod.rs"),
        "use crate::api::hidden::WorkspaceObservation;",
    )
    .unwrap();
    let private_binding_violations = scan_harness_layer_dependencies(&harness_directory);
    assert!(
        !private_binding_violations
            .iter()
            .any(|violation| violation.contains("forbidden application module")),
        "private bindings must be used for internal resolution without being exposed to Harness: {private_binding_violations:?}"
    );
}

#[test]
fn harness_guard_does_not_project_private_descendants_through_public_module_aliases() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        r#"
            pub mod agent_loop;
            pub mod api {
                use crate::agent_loop as hidden;
            }
            pub use crate::api as facade;
            pub mod harness;
        "#,
    )
    .unwrap();
    fs::write(
        source_directory.join("agent_loop.rs"),
        "pub struct WorkspaceObservation;",
    )
    .unwrap();
    fs::write(harness_directory.join("mod.rs"), "use crate::facade::*;").unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .all(|violation| !violation.contains("glob import uses a forbidden")),
        "a public facade must not expose a private descendant alias: {violations:?}"
    );
}

#[test]
fn harness_guard_resolves_type_aliases_against_the_complete_module_namespace() {
    let cases = [
        (
            r#"
                pub mod agent_loop;
                pub mod api {
                    pub type Forward = Hidden;
                    type Hidden = crate::agent_loop::WorkspaceObservation;
                }
            "#,
            "crate::api::Forward",
        ),
        (
            r#"
                pub mod agent_loop;
                pub mod api {
                    pub type Child = defs::Hidden;
                    mod defs {
                        pub type Hidden = crate::agent_loop::WorkspaceObservation;
                    }
                }
            "#,
            "crate::api::Child",
        ),
    ];

    for (crate_root, import) in cases {
        let temporary = tempfile::tempdir().unwrap();
        let source_directory = temporary.path().join("src");
        let harness_directory = source_directory.join("harness");
        fs::create_dir_all(&harness_directory).unwrap();
        fs::write(
            source_directory.join("lib.rs"),
            format!("{crate_root}\npub mod harness;"),
        )
        .unwrap();
        fs::write(
            source_directory.join("agent_loop.rs"),
            "pub struct WorkspaceObservation;",
        )
        .unwrap();
        fs::write(harness_directory.join("mod.rs"), format!("use {import};")).unwrap();

        let violations = scan_harness_layer_dependencies(&harness_directory);

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("forbidden application module")),
            "the complete module namespace must resolve `{import}`: {violations:?}"
        );
    }
}

#[test]
fn harness_guard_fails_closed_on_qualified_builtin_attributes_in_cfg_attr() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(source_directory.join("agent_loop.rs"), "pub struct X;").unwrap();
    fs::write(source_directory.join("api.rs"), "pub fn safe() {} ").unwrap();
    fs::write(harness_directory.join("mod.rs"), "pub fn safe() {} ").unwrap();

    for metadata in [
        "opaque::allow",
        "opaque::doc = \"safe\"",
        "opaque::cfg_attr(unix, allow(dead_code))",
    ] {
        fs::write(
            source_directory.join("lib.rs"),
            format!(
                "pub mod agent_loop; #[cfg_attr(unix, {metadata})] pub mod api; pub mod harness;"
            ),
        )
        .unwrap();
        let violations = scan_harness_layer_dependencies(&harness_directory);

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("uninspected crate-root item attribute")),
            "qualified metadata `{metadata}` must not pass as built-in cfg_attr: {violations:?}"
        );
    }

    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; #[cfg_attr(unix, allow(dead_code))] pub mod api; pub mod harness;",
    )
    .unwrap();
    let builtin_violations = scan_harness_layer_dependencies(&harness_directory);
    assert!(
        builtin_violations
            .iter()
            .all(|violation| !violation.contains("uninspected crate-root item attribute")),
        "unqualified built-in cfg_attr metadata must remain accepted: {builtin_violations:?}"
    );
}

#[test]
fn harness_guard_fails_closed_on_file_backed_modules_declared_in_blocks() {
    let temporary = tempfile::tempdir().unwrap();
    let source_directory = temporary.path().join("src");
    let harness_directory = source_directory.join("harness");
    fs::create_dir_all(&harness_directory).unwrap();
    fs::write(
        source_directory.join("lib.rs"),
        "pub mod agent_loop; pub mod harness;",
    )
    .unwrap();
    fs::write(source_directory.join("agent_loop.rs"), "pub struct X;").unwrap();
    fs::write(
        harness_directory.join("mod.rs"),
        "fn load() { #[path = \"child.rs\"] mod child; child::load(); }",
    )
    .unwrap();
    fs::write(
        harness_directory.join("child.rs"),
        "use crate::agent_loop::X; pub fn load() { let _: Option<X> = None; }",
    )
    .unwrap();

    let violations = scan_harness_layer_dependencies(&harness_directory);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("block module")),
        "a file-backed module declared in a block must be scanned or reported as unknown: {violations:?}"
    );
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

    let uninspected_attributes = violations
        .iter()
        .filter(|violation| violation.contains("uninspected crate-root item attribute"))
        .count();
    assert_eq!(
        uninspected_attributes, 2,
        "both the api module and Marker struct attributes must fail closed: {violations:?}"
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
        "pub mod agent_loop; pub mod api { pub use crate::*; }",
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
