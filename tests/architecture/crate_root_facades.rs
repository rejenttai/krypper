use super::*;

#[test]
fn crate_root_aliases_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(&root, "use crate as root;").unwrap();
    let mut violations = Vec::new();

    scan_crate_root_aliases(&root, &mut violations);

    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("alias")),
        "{violations:?}"
    );
}
#[test]
fn crate_root_item_attribute_macros_fail_closed() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");

    for source in [
        "#[opaque::facade] use std::fmt::Debug;",
        "#[opaque::facade] extern crate std;",
        "#[opaque::facade] extern \"C\" { fn generated(); }",
        "#[opaque::facade] pub struct Marker;",
        "#[opaque::facade] mod facade {}",
    ] {
        fs::write(&root, source).unwrap();
        let mut violations = Vec::new();

        scan_crate_root_aliases(&root, &mut violations);

        assert!(
            violations.iter().any(|violation| {
                violation.contains("uninspected production crate-root item attribute")
            }),
            "opaque crate-root item attribute was accepted for `{source}`: {violations:?}"
        );
    }
}
#[test]
fn crate_root_brain_reexports_and_globs_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");

    for (root_source, exported_name) in [
        ("pub(crate) use brain as brain_api;", "brain_api"),
        (
            "pub(crate) use crate::r#brain::Decision as PublicDecision;",
            "PublicDecision",
        ),
        (
            "pub(crate) type BrainDecision = crate::brain::Decision;",
            "BrainDecision",
        ),
    ] {
        fs::write(&root, root_source).unwrap();
        let mut violations = Vec::new();

        let brain_exports = scan_crate_root_aliases(&root, &mut violations);

        assert!(
            brain_exports.contains(exported_name),
            "source `{root_source}` did not record its Brain export: {brain_exports:?}"
        );

        let tool_source = format!("use crate::{exported_name};");
        let tool_violations =
            scan_source_with_root_exports(&tool_source, "tools_alias.rs", 1, &brain_exports);
        assert!(
            !tool_violations.is_empty(),
            "Tools import through `{exported_name}` was not rejected"
        );
    }

    fs::write(
        &root,
        "type BrainDecision = crate::brain::Decision; type Alias = BrainDecision;",
    )
    .unwrap();
    let mut violations = Vec::new();
    let brain_exports = scan_crate_root_aliases(&root, &mut violations);
    assert!(brain_exports.contains("Alias"), "{brain_exports:?}");
    let alias_chain_violations = scan_source_with_root_exports(
        "use crate::Alias;",
        "tools_alias_chain.rs",
        1,
        &brain_exports,
    );
    assert!(
        !alias_chain_violations.is_empty(),
        "a root type-alias chain to Brain was not rejected"
    );

    fs::write(&root, "pub(crate) use brain::*;").unwrap();
    let mut violations = Vec::new();
    let _ = scan_crate_root_aliases(&root, &mut violations);
    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("Brain glob import")),
        "Brain glob should fail closed: {violations:?}"
    );
}
#[test]
fn crate_root_brain_facades_preserve_neutral_contract_siblings() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod contracts {
                pub mod extensions {
                    pub struct ExtensionContractError;
                    pub use crate::brain::ModelError;
                }
                pub mod process_execution {
                    pub struct ProcessResult;
                }
            }
            pub use contracts::process_execution::ProcessResult;
            pub use crate::brain::ModelError as PublicModelError;
        "#,
    )
    .unwrap();
    let mut violations = Vec::new();

    let brain_exports = scan_crate_root_aliases(&root, &mut violations);

    assert!(
        brain_exports.contains("PublicModelError"),
        "{brain_exports:?}"
    );
    assert!(
        !brain_exports.contains("ProcessResult"),
        "neutral process result was marked Brain-backed: {brain_exports:?}"
    );
    for source in [
        "use crate::ProcessResult;",
        "use crate::contracts::process_execution::ProcessResult;",
        "use crate::contracts::extensions::ExtensionContractError;",
    ] {
        let source_violations =
            scan_source_with_root_exports(source, "neutral_contract.rs", 1, &brain_exports);
        assert!(
            source_violations.is_empty(),
            "neutral contract import `{source}` was rejected: {source_violations:?}"
        );
    }

    for source in [
        "use crate::contracts::extensions::ModelError;",
        "use crate::PublicModelError;",
    ] {
        let source_violations =
            scan_source_with_root_exports(source, "brain_contract.rs", 1, &brain_exports);
        assert!(
            !source_violations.is_empty(),
            "Brain-backed import `{source}` was accepted"
        );
    }
}
#[test]
fn crate_root_nested_brain_glob_facade_rejects_individual_exports() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    let scenarios = [
        (
            r#"
                pub mod brain { pub struct ModelError; }
                pub mod compatibility { pub use crate::brain::*; }
            "#,
            None,
        ),
        (
            r#"
                pub mod brain { pub struct ModelError; }
                pub mod contracts {
                    pub mod extensions {
                        pub struct ExtensionContractError;
                        pub use crate::brain::ModelError;
                    }
                }
                pub mod compatibility { pub use crate::contracts::extensions::*; }
            "#,
            Some("ExtensionContractError"),
        ),
        (
            r#"
                pub mod brain { pub struct ModelError; }
                pub mod compatibility {
                    pub mod nested {
                        pub struct ExtensionContractError;
                        pub use crate::brain::ModelError;
                    }
                    pub use self::nested::*;
                }
            "#,
            Some("ExtensionContractError"),
        ),
        (
            r#"
                pub mod brain { pub struct ModelError; }
                pub mod compatibility {
                    pub use self::nested::*;
                    pub mod nested {
                        pub struct ExtensionContractError;
                        pub use crate::brain::ModelError;
                    }
                }
            "#,
            Some("ExtensionContractError"),
        ),
    ];

    for (facade_source, neutral_sibling) in scenarios {
        fs::write(&root, facade_source).unwrap();
        let mut violations = Vec::new();
        let brain_exports = scan_crate_root_aliases(&root, &mut violations);

        let tool_violations = scan_source_with_root_exports(
            "use crate::compatibility::ModelError;",
            "tools_nested_glob_facade.rs",
            1,
            &brain_exports,
        );
        assert!(
            !tool_violations.is_empty(),
            "an individual Brain item imported through this nested glob facade was accepted: {facade_source}"
        );

        if let Some(neutral_sibling) = neutral_sibling {
            let neutral_source = format!("use crate::compatibility::{neutral_sibling};");
            let neutral_violations = scan_source_with_root_exports(
                &neutral_source,
                "tools_neutral_nested_glob_sibling.rs",
                1,
                &brain_exports,
            );
            assert!(
                neutral_violations.is_empty(),
                "neutral sibling through the nested glob facade was rejected for `{facade_source}`: {neutral_violations:?}; exports: {brain_exports:?}"
            );
        }
    }
}
#[test]
fn crate_root_brain_glob_facade_with_derive_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod brain { pub struct ModelError; }
            pub mod extensions { pub use crate::brain::ModelError; }
            pub mod compatibility {
                pub use crate::extensions::*;
                #[derive(Clone)]
                pub struct NeutralType;
            }
        "#,
    )
    .unwrap();

    let mut violations = Vec::new();
    let brain_exports = scan_crate_root_aliases(&root, &mut violations);
    let tool_violations = scan_source_with_root_exports(
        "use crate::compatibility::NeutralType;",
        "tools_derive_shadowed_by_glob.rs",
        1,
        &brain_exports,
    );

    assert!(
        !tool_violations.is_empty(),
        "a facade glob that could shadow a built-in derive must fail closed"
    );
}
#[test]
fn crate_root_brain_glob_facade_with_nested_derive_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod brain { pub struct ModelError; }
            pub mod extensions { pub use crate::brain::ModelError; }
            pub mod compatibility {
                pub use crate::extensions::*;
                pub fn local_type() {
                    #[derive(Clone)]
                    struct LocalType;
                }
            }
        "#,
    )
    .unwrap();

    let mut violations = Vec::new();
    let brain_exports = scan_crate_root_aliases(&root, &mut violations);
    let tool_violations = scan_source_with_root_exports(
        "use crate::compatibility::ModelError;",
        "tools_nested_derive_shadowed_by_glob.rs",
        1,
        &brain_exports,
    );

    assert!(
        !tool_violations.is_empty(),
        "a nested derive under a facade glob must fail closed"
    );
}
#[test]
fn crate_root_brain_glob_facade_with_serde_attribute_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod brain { pub struct ModelError; }
            pub mod extensions { pub use crate::brain::ModelError; }
            pub mod compatibility {
                pub use crate::extensions::*;
                #[serde]
                pub struct NeutralType;
            }
        "#,
    )
    .unwrap();

    let mut violations = Vec::new();
    let brain_exports = scan_crate_root_aliases(&root, &mut violations);
    let tool_violations = scan_source_with_root_exports(
        "use crate::compatibility::ModelError;",
        "tools_serde_attribute_shadowed_by_glob.rs",
        1,
        &brain_exports,
    );

    assert!(
        !tool_violations.is_empty(),
        "a serde attribute under a facade glob must fail closed"
    );
}
#[test]
fn crate_root_brain_glob_facade_ignores_test_only_derive_attributes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod brain { pub struct ModelError; }
            pub mod extensions { pub use crate::brain::ModelError; }
            pub mod compatibility {
                pub use crate::extensions::*;
                pub struct NeutralType;
                #[cfg(test)]
                pub mod test_support {
                    #[derive(Clone)]
                    pub struct TestOnly;
                }
            }
        "#,
    )
    .unwrap();

    let mut violations = Vec::new();
    let brain_exports = scan_crate_root_aliases(&root, &mut violations);
    let neutral_violations = scan_source_with_root_exports(
        "use crate::compatibility::NeutralType;",
        "tools_test_only_derive_neutral_sibling.rs",
        1,
        &brain_exports,
    );
    let brain_violations = scan_source_with_root_exports(
        "use crate::compatibility::ModelError;",
        "tools_brain_item_through_test_module_glob.rs",
        1,
        &brain_exports,
    );

    assert!(
        neutral_violations.is_empty(),
        "a derive inside a test-only module must not taint a neutral sibling: {neutral_violations:?}"
    );
    assert!(
        !brain_violations.is_empty(),
        "the production Brain-backed re-export must remain blocked"
    );
}
#[test]
fn crate_root_facade_rejects_globs_of_the_crate_root() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod brain { pub struct ModelError; }
            pub use crate::brain::ModelError as PublicModelError;
            pub mod compatibility { pub use crate::*; }
        "#,
    )
    .unwrap();

    let mut violations = Vec::new();
    let brain_exports = scan_crate_root_aliases(&root, &mut violations);
    let tool_violations = scan_source_with_root_exports(
        "use crate::compatibility::PublicModelError;",
        "tools_crate_root_glob_facade.rs",
        1,
        &brain_exports,
    );

    assert!(
        !tool_violations.is_empty(),
        "a crate-root glob facade must fail closed when it can expose Brain aliases"
    );
}
#[test]
fn crate_root_inline_facades_and_transitive_reexports_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub mod compatibility {
                pub use crate::extensions::provider::PublicModelError as ModelError;
            }
            pub use crate::compatibility::ModelError as PublicModelError;
            pub mod extensions {
                pub mod provider {
                    pub use crate::brain::ModelError as PublicModelError;
                }
            }
            pub mod type_aliases {
                pub(crate) type DecisionAlias = crate::brain::Decision;
            }
        "#,
    )
    .unwrap();
    let mut violations = Vec::new();

    let brain_exports = scan_crate_root_aliases(&root, &mut violations);

    for (facade, item) in [
        ("compatibility", "ModelError"),
        ("extensions", "provider::PublicModelError"),
        ("type_aliases", "DecisionAlias"),
    ] {
        let tool_source = format!("use crate::{facade}::{item};");
        let tool_violations =
            scan_source_with_root_exports(&tool_source, "tools_facade.rs", 1, &brain_exports);
        assert!(
            !tool_violations.is_empty(),
            "Tools import through `{facade}::{item}` was not rejected"
        );
    }
    assert!(brain_exports.contains("PublicModelError"));
    let root_alias_violations = scan_source_with_root_exports(
        "use crate::PublicModelError;",
        "tools_root_facade_alias.rs",
        1,
        &brain_exports,
    );
    assert!(
        !root_alias_violations.is_empty(),
        "a crate-root re-export of an inline facade was not rejected"
    );
}
#[test]
fn crate_root_external_facades_that_reexport_brain_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(&root, "pub mod facade;").unwrap();
    fs::write(
        directory.path().join("facade.rs"),
        "pub use crate::brain::ModelError;",
    )
    .unwrap();
    let mut violations = Vec::new();

    let brain_exports = scan_crate_root_aliases(&root, &mut violations);

    let tool_violations = scan_source_with_root_exports(
        "use crate::facade::ModelError;",
        "tools_external_facade.rs",
        1,
        &brain_exports,
    );
    assert!(
        !tool_violations.is_empty(),
        "Tools import through an external Brain facade was not rejected"
    );
}
#[test]
fn crate_root_named_items_and_nested_facades_that_expose_brain_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("lib.rs");
    fs::write(
        &root,
        r#"
            pub(crate) struct Wrapper {
                pub(crate) error: crate::brain::ModelError,
            }
            pub(crate) fn model_error() -> Option<crate::brain::ModelError> { None }
            pub(crate) struct ImplWrapper;
            impl ImplWrapper {
                pub(crate) fn model_error() -> Option<crate::brain::ModelError> { None }
            }
            extern "C" {
                pub(crate) fn foreign_model_error() -> Option<crate::brain::ModelError>;
            }
            pub(crate) mod compatibility {
                pub(crate) struct NestedWrapper {
                    pub(crate) error: crate::brain::ModelError,
                }
                pub(crate) fn nested_model_error() -> Option<crate::brain::ModelError> { None }
            }
        "#,
    )
    .unwrap();
    let mut violations = Vec::new();

    let brain_exports = scan_crate_root_aliases(&root, &mut violations);

    for (facade, item) in [
        ("Wrapper", ""),
        ("model_error", ""),
        ("ImplWrapper", ""),
        ("foreign_model_error", ""),
        ("compatibility", "NestedWrapper"),
        ("compatibility", "nested_model_error"),
    ] {
        let tool_source = if item.is_empty() {
            format!("use crate::{facade};")
        } else {
            format!("use crate::{facade}::{item};")
        };
        let tool_violations =
            scan_source_with_root_exports(&tool_source, "tools_named_facade.rs", 1, &brain_exports);
        assert!(
            !tool_violations.is_empty(),
            "Tools import through `{facade}::{item}` was not rejected; exports: {brain_exports:?}"
        );
    }
}
