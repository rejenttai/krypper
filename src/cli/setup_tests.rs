use super::status::write_status;
use super::*;
use crate::cli::settings::load_credentials;
#[cfg(target_os = "linux")]
use crate::test_support::TempDir;
use crate::test_support::{lock_environment, RestoreEnvironmentVariable};
use std::fs;

pub(super) fn settings_paths(directory: &crate::test_support::TempDir) -> UserSettingsPaths {
    let config = directory.path().join("rejentt");
    UserSettingsPaths {
        model: config.join("config.toml"),
        credentials: config.join("credentials.json"),
        permission_mode: config.join("permission-mode"),
        provider_profiles: config.join("provider-profiles.json"),
        model_evidence: config.join("model-evidence.json"),
        model_evidence_key: config.join("model-evidence.key"),
        offline_process: config.join("offline-process.json"),
    }
}

#[cfg(target_os = "linux")]
fn create_offline_process_roots(directory: &TempDir) -> (PathBuf, PathBuf) {
    let toolchain = directory.path().join("toolchain");
    fs::create_dir_all(toolchain.join("bin")).expect("create toolchain bin directory");
    for executable in ["cargo", "rustc"] {
        fs::write(toolchain.join("bin").join(executable), b"\x7fELF")
            .expect("write toolchain identity fixture");
    }
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).expect("create registry root");
    (toolchain, registry)
}

#[cfg(target_os = "linux")]
fn tree_snapshot(root: &std::path::Path) -> Vec<(PathBuf, bool, Vec<u8>)> {
    fn collect(
        root: &std::path::Path,
        directory: &std::path::Path,
        snapshot: &mut Vec<(PathBuf, bool, Vec<u8>)>,
    ) {
        for entry in fs::read_dir(directory).expect("read fixture tree") {
            let entry = entry.expect("read fixture entry");
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .expect("fixture path is below root")
                .to_path_buf();
            let file_type = entry.file_type().expect("read fixture file type");
            if file_type.is_dir() {
                snapshot.push((relative, true, Vec::new()));
                collect(root, &path, snapshot);
            } else {
                snapshot.push((relative, false, fs::read(path).expect("read fixture file")));
            }
        }
    }

    let mut snapshot = Vec::new();
    collect(root, root, &mut snapshot);
    snapshot.sort_by(|left, right| left.0.cmp(&right.0));
    snapshot
}

#[test]
fn required_setup_input_distinguishes_eof_invalid_value_and_io() {
    let mut output = Vec::new();
    let cancelled = prompt_required_line(&mut &b""[..], &mut output, "> ").unwrap_err();
    assert!(matches!(cancelled, SetupInputError::Cancelled));
    assert_eq!(
        cancelled.to_string(),
        "setup cancelled; no settings were changed"
    );
    assert!(std::error::Error::source(&cancelled).is_none());

    let invalid = prompt_required_line(&mut &b" \n"[..], &mut output, "> ").unwrap_err();
    assert!(matches!(invalid, SetupInputError::InvalidValue));

    let read = prompt_required_line(&mut &[0xff][..], &mut output, "> ").unwrap_err();
    assert!(matches!(read, SetupInputError::ReadInput(_)));
    assert_eq!(read.to_string(), "could not read interactive input");
    let cause = std::error::Error::source(&read)
        .unwrap()
        .downcast_ref::<io::Error>()
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::InvalidData);
}

#[cfg(target_os = "linux")]
#[test]
fn offline_process_setup_saves_private_roots_without_installing_and_status_reads_them() {
    let _environment_lock = lock_environment();
    let directory = TempDir::new();
    let _restore_config_home = RestoreEnvironmentVariable::set("XDG_CONFIG_HOME", directory.path());
    let (toolchain, registry) = create_offline_process_roots(&directory);
    let toolchain_before = tree_snapshot(&toolchain);
    let registry_before = tree_snapshot(&registry);
    let paths = settings_paths(&directory);

    let arguments = vec![
        OsString::from("--offline-process"),
        OsString::from("--toolchain-root"),
        toolchain.as_os_str().to_owned(),
        OsString::from("--registry-root"),
        registry.as_os_str().to_owned(),
    ];
    let mut input = &b""[..];
    let mut output = Vec::new();
    let mut error = Vec::new();
    assert_eq!(
        run(&arguments, &mut input, &mut output, &mut error).unwrap(),
        0
    );
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("Saved the preprovisioned offline process profile"));
    assert!(output.contains("No toolchain or registry files were installed or downloaded"));
    assert_eq!(tree_snapshot(&toolchain), toolchain_before);
    assert_eq!(tree_snapshot(&registry), registry_before);
    assert!(
        super::super::settings::load_offline_process_configuration(&paths.offline_process)
            .unwrap()
            .is_some()
    );

    let arguments = ["--status", "--json"].map(OsString::from);
    let mut output = Vec::new();
    let mut error = Vec::new();
    assert_eq!(
        run(&arguments, &mut input, &mut output, &mut error).unwrap(),
        0
    );
    let status: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        status["offline_process_profile"]["configured"],
        serde_json::Value::Bool(true)
    );
    let expected_settings_path = paths.offline_process.to_string_lossy().into_owned();
    assert_eq!(
        status["offline_process_profile"]["settings_file"].as_str(),
        Some(expected_settings_path.as_str())
    );
    assert_eq!(
        status["offline_process_profile"]["settings_file_must_be_outside_task_workspace"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(
        status["offline_process_profile"]["roots_must_be_disjoint_from_private_settings_directory"],
        serde_json::Value::Bool(true)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn offline_process_setup_rejects_missing_and_invalid_roots_without_writing_settings() {
    let _environment_lock = lock_environment();
    let directory = TempDir::new();
    let _restore_config_home = RestoreEnvironmentVariable::set("XDG_CONFIG_HOME", directory.path());
    let (toolchain, _registry) = create_offline_process_roots(&directory);
    let settings_path = settings_paths(&directory).offline_process;
    let mut input = &b""[..];

    let cases = [
        (
            vec![
                OsString::from("--offline-process"),
                OsString::from("--toolchain-root"),
                toolchain.as_os_str().to_owned(),
            ],
            "needs both --toolchain-root and --registry-root",
        ),
        (
            vec![
                OsString::from("--offline-process"),
                OsString::from("--toolchain-root"),
                toolchain.as_os_str().to_owned(),
                OsString::from("--registry-root"),
                OsString::from("relative/registry"),
            ],
            "toolchain and offline registry roots must be absolute paths",
        ),
        (
            vec![
                OsString::from("--offline-process"),
                OsString::from("--toolchain-root"),
                toolchain.as_os_str().to_owned(),
                OsString::from("--registry-root"),
                directory.path().join("missing-registry").into_os_string(),
            ],
            "cannot resolve offline registry root",
        ),
    ];

    for (arguments, expected_error) in cases {
        let mut output = Vec::new();
        let mut error = Vec::new();
        assert_eq!(
            run(&arguments, &mut input, &mut output, &mut error).unwrap(),
            2
        );
        assert!(String::from_utf8(error).unwrap().contains(expected_error));
        assert!(output.is_empty());
        assert!(!settings_path.exists());
    }
    assert!(!directory.path().join("missing-registry").exists());
}

#[test]
fn legacy_credential_migration_requires_explicit_consent() {
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let secret = "legacy-token-never-print";
    let mut values = std::collections::BTreeMap::new();
    values.insert("OPENAI_API_KEY", secret);
    let legacy = serde_json::to_vec(&values).unwrap();
    super::super::settings::write_private_file(&paths.credentials, &legacy, "credential store")
        .unwrap();

    let mut input = &b"n\n"[..];
    let mut output = Vec::new();
    let mut error = Vec::new();
    assert_eq!(
        configure(&paths, &mut input, &mut output, &mut error).unwrap(),
        0
    );
    assert_eq!(fs::read(&paths.credentials).unwrap(), legacy);
    assert!(String::from_utf8(output)
        .unwrap()
        .contains("Allow migration when these setup settings are saved?"));
}

#[test]
fn approved_legacy_migration_commits_only_after_settings_are_saved() {
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let secret = "legacy-token-never-print";
    let values = std::collections::BTreeMap::from([("OPENAI_API_KEY", secret)]);
    super::super::settings::write_private_file(
        &paths.credentials,
        &serde_json::to_vec(&values).unwrap(),
        "credential store",
    )
    .unwrap();

    let mut input = &b"y\ny\n\n\nllama3.2:1b\ny\n"[..];
    let mut output = Vec::new();
    let mut error = Vec::new();
    assert_eq!(
        configure(&paths, &mut input, &mut output, &mut error).unwrap(),
        0
    );
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("credentials were migrated to encrypted system-vault storage"));
    assert!(!output.contains(secret));
    let serialized = fs::read(&paths.credentials).unwrap();
    assert!(!String::from_utf8_lossy(&serialized).contains(secret));
    assert!(super::super::settings::load_credentials(&paths.credentials)
        .unwrap()
        .unwrap()
        .get("OPENAI_API_KEY")
        .is_some_and(|value| value == secret));
}

#[test]
fn approved_legacy_migration_keeps_plaintext_file_when_setup_is_cancelled() {
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let secret = "legacy-token-never-print";
    let values = std::collections::BTreeMap::from([("OPENAI_API_KEY", secret)]);
    let legacy = serde_json::to_vec(&values).unwrap();
    super::super::settings::write_private_file(&paths.credentials, &legacy, "credential store")
        .unwrap();

    let mut input = &b"y\nn\n"[..];
    let mut output = Vec::new();
    let mut error = Vec::new();
    assert_eq!(
        configure(&paths, &mut input, &mut output, &mut error).unwrap(),
        0
    );
    assert_eq!(fs::read(&paths.credentials).unwrap(), legacy);
    assert!(String::from_utf8(output)
        .unwrap()
        .contains("approved legacy credential file was left in place"));
    assert!(!paths.model.exists());
}

#[test]
fn provider_list_matches_every_supported_cli_provider() {
    for provider in provider_descriptors() {
        assert!(crate::brain::ModelProvider::parse(provider.selector).is_some());
    }
    assert_eq!(
        provider_descriptors()
            .iter()
            .find(|provider| provider.selector == "cloudflare")
            .unwrap()
            .setup_label,
        "Cloudflare Workers AI (direct)"
    );
    assert_eq!(
        provider_descriptors()
            .iter()
            .find(|provider| provider.selector == "cloudflare-ai-gateway")
            .unwrap()
            .setup_label,
        "Cloudflare AI Gateway"
    );
}

#[test]
fn provider_picker_keeps_the_saved_choice_and_accepts_provider_names() {
    let defaults = ModelDefaults {
        model: "gpt-4.1".to_owned(),
        provider: Some("openai".to_owned()),
        routing_mode: RoutingMode::Manual,
        allow_cross_provider_data_transfer: false,
        fallback_budget_micro_usd: None,
        path: PathBuf::from("/user/config/rejentt/config.toml"),
    };
    let mut input = &b"\n"[..];
    let mut output = Vec::new();
    let selected = choose_provider(&mut input, &mut output, Some(&defaults))
        .unwrap()
        .unwrap();
    assert_eq!(selected.selector, "openai");
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("OpenAI — credentials needed (current)"));
    assert!(output.contains("Enter keeps current"));

    let mut input = &b"Google Gemini\n"[..];
    let mut output = Vec::new();
    let selected = choose_provider(&mut input, &mut output, None)
        .unwrap()
        .unwrap();
    assert_eq!(selected.selector, "gemini");
}

#[test]
fn model_picker_keeps_the_saved_model_and_shows_catalog_names_with_ids() {
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let openai = provider_descriptor_by_selector("openai").unwrap();
    let mut input = &b"\n"[..];
    let mut output = Vec::new();
    assert_eq!(
        choose_model(&mut input, &mut output, *openai, &paths, Some("gpt-4.1"))
            .unwrap()
            .as_deref(),
        Some("gpt-4.1")
    );

    let mut input = &b"gpt-4.1-m\n\n"[..];
    let mut output = Vec::new();
    let model = choose_model(&mut input, &mut output, *openai, &paths, None)
        .unwrap()
        .unwrap();
    assert!(model.starts_with("gpt-4"));
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("GPT-4.1 mini (gpt-4.1-mini)"), "{output}");
}

#[test]
fn nvidia_nim_setup_reuses_picker_and_keeps_a_saved_secret_private() {
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let mut input = &b"NVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\n\n"[..];
    let mut output = Vec::new();
    let provider = choose_provider(&mut input, &mut output, None)
        .unwrap()
        .unwrap();
    assert_eq!(provider.selector, "nvidia_nim");
    let model = choose_model(&mut input, &mut output, provider, &paths, None)
        .unwrap()
        .unwrap();
    assert_eq!(model, "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning");
    assert!(provider
        .auth_fields
        .iter()
        .any(|field| field.name == "NVIDIA_API_KEY" && field.secret));
    let mut credentials = CredentialStore::empty();
    credentials.insert("NVIDIA_API_KEY", "synthetic-nvidia-secret".to_owned());
    collect_credentials(&mut input, &mut output, provider, &mut credentials).unwrap();
    assert_eq!(
        credentials.get("NVIDIA_API_KEY"),
        Some("synthetic-nvidia-secret")
    );
    assert!(!String::from_utf8(output)
        .unwrap()
        .contains("synthetic-nvidia-secret"));
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn credential_prompt_keeps_an_existing_secret_by_default() {
    let provider = provider_descriptor_by_selector("openai").unwrap();
    let field = provider.auth_fields[0];
    let mut credentials = CredentialStore::empty();
    credentials.insert(field.name, "existing-secret-never-print".to_owned());
    let mut input = &b"\n"[..];
    let mut output = Vec::new();
    collect_credentials(&mut input, &mut output, *provider, &mut credentials).unwrap();
    assert!(credentials
        .get(field.name)
        .is_some_and(|value| value == "existing-secret-never-print"));
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("Keep the saved OPENAI_API_KEY credential? [Y/n]"));
    assert!(!output.contains("existing-secret-never-print"));
}

#[test]
fn catalog_search_keeps_gateway_and_workers_ai_models_available() {
    let models = crate::catalog_data::models().unwrap();
    for provider in ["cloudflare", "cloudflare-ai-gateway"] {
        assert!(models
            .iter()
            .any(|model| { crate::catalog_data::provider_matches(provider, &model.provider) }));
    }
}

#[test]
fn catalog_labels_cannot_emit_terminal_control_sequences() {
    assert_eq!(escape_terminal_text("model\u{1b}[31m"), "model\\u{1b}[31m");
}

#[test]
fn parses_bounded_usd_fallback_budgets_to_micro_usd() {
    for (value, expected) in [
        ("1", Some(1_000_000)),
        ("0.25", Some(250_000)),
        ("0.000001", Some(1)),
        ("1000.000000", Some(1_000_000_000)),
        ("0", None),
        ("0.0000001", None),
        ("1000.000001", None),
        ("1e2", None),
        ("-1", None),
    ] {
        assert_eq!(parse_usd_micro(value), expected, "{value}");
    }
}

#[test]
fn setup_status_does_not_render_saved_credential_values() {
    let secret = "must-not-appear-in-status";
    let credentials = {
        let mut credentials = CredentialStore::empty();
        credentials.insert("OPENAI_API_KEY", secret.to_owned());
        credentials
    };
    let paths = UserSettingsPaths {
        model: PathBuf::from("/user/config/rejentt/config.toml"),
        credentials: PathBuf::from("/user/config/rejentt/credentials.json"),
        permission_mode: PathBuf::from("/user/config/rejentt/permission-mode"),
        provider_profiles: PathBuf::from("/user/config/rejentt/provider-profiles.json"),
        model_evidence: PathBuf::from("/user/config/rejentt/model-evidence.json"),
        model_evidence_key: PathBuf::from("/user/config/rejentt/model-evidence.key"),
        offline_process: PathBuf::from("/user/config/rejentt/offline-process.json"),
    };
    let defaults = ModelDefaults {
        model: "test-model".to_owned(),
        provider: Some("openai".to_owned()),
        routing_mode: RoutingMode::Manual,
        allow_cross_provider_data_transfer: false,
        fallback_budget_micro_usd: None,
        path: paths.model.clone(),
    };
    let mut output = Vec::new();
    write_status(
        &mut output,
        Some(&defaults),
        [credentials.len(), 0],
        0,
        &paths,
        false,
    )
    .unwrap();
    let output = String::from_utf8(output).unwrap();
    assert!(!output.contains(secret));
    assert!(output.contains("values hidden"));
}

#[test]
fn setup_review_hides_credential_values() {
    let secret = "review-secret-must-not-appear";
    let mut credentials = CredentialStore::empty();
    credentials.insert("OPENAI_API_KEY", secret.to_owned());
    let paths = UserSettingsPaths {
        model: PathBuf::from("/user/config/rejentt/config.toml"),
        credentials: PathBuf::from("/user/config/rejentt/credentials.json"),
        permission_mode: PathBuf::from("/user/config/rejentt/permission-mode"),
        provider_profiles: PathBuf::from("/user/config/rejentt/provider-profiles.json"),
        model_evidence: PathBuf::from("/user/config/rejentt/model-evidence.json"),
        model_evidence_key: PathBuf::from("/user/config/rejentt/model-evidence.key"),
        offline_process: PathBuf::from("/user/config/rejentt/offline-process.json"),
    };
    let provider = provider_descriptors()
        .iter()
        .find(|provider| provider.selector == "openai")
        .unwrap();
    let mut output = Vec::new();
    write_review(&mut output, &paths, *provider, "gpt-4.1", 1, 0, false).unwrap();
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("OpenAI"));
    assert!(output.contains("gpt-4.1"));
    assert!(output.contains("values hidden"));
    assert!(!output.contains(secret));
}

#[test]
fn setup_status_preserves_writer_errors() {
    struct ClosedOutput;

    impl Write for ClosedOutput {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "status output closed",
            ))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let error = write_status(&mut ClosedOutput, None, [0, 0], 0, &paths, false).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(error.to_string(), "status output closed");
}

#[test]
fn nvidia_setup_rejects_unavailable_keys_before_collection_and_at_commit() {
    use crate::cli::credential_vault::{fail_next_retrieval_for, CredentialsEnvelope};

    for (shared, at_commit) in [(true, false), (false, false), (true, true), (false, true)] {
        let directory = crate::test_support::TempDir::new();
        let paths = settings_paths(&directory);
        let isolated = paths.nvidia_nim_credentials();
        for (path, name) in [
            (&paths.credentials, "OPENAI_API_KEY"),
            (&isolated, NVIDIA_NIM_API_KEY),
        ] {
            let mut store = CredentialStore::empty();
            store.insert(name, "synthetic-existing-key".to_owned());
            save_credentials(path, &mut store).unwrap();
        }
        let before = fs::read(&paths.credentials).unwrap();
        let nim_before = fs::read(&isolated).unwrap();
        let envelope =
            CredentialsEnvelope::parse(if shared { &before } else { &nim_before }).unwrap();
        if !at_commit {
            fail_next_retrieval_for(envelope.key_reference());
        }

        let mut input =
            &b"y\nNVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\ny\nn\n"[..];
        let mut error = Vec::new();
        let mut collected = false;
        let result = configure_with_credentials(
            &paths,
            &mut input,
            &mut Vec::new(),
            &mut error,
            |_, _, _, selected| {
                collected = true;
                selected.insert(NVIDIA_NIM_API_KEY, "synthetic-replacement".to_owned());
                fail_next_retrieval_for(envelope.key_reference());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(collected, at_commit);
        assert_eq!(result, 2);
        assert!(String::from_utf8_lossy(&error).contains("vault is unavailable"));
        assert!(!paths.model.try_exists().unwrap());
        assert_eq!(fs::read(&paths.credentials).unwrap(), before);
        assert_eq!(fs::read(&isolated).unwrap(), nim_before);
        for path in [&paths.credentials, &isolated] {
            assert!(!path
                .with_file_name("credentials.json.pending")
                .try_exists()
                .unwrap());
        }
        assert_eq!(
            load_credentials(&paths.credentials)
                .unwrap()
                .unwrap()
                .get("OPENAI_API_KEY"),
            Some("synthetic-existing-key")
        );
        assert_eq!(
            load_credentials(&isolated)
                .unwrap()
                .unwrap()
                .get(NVIDIA_NIM_API_KEY),
            Some("synthetic-existing-key")
        );
        super::super::settings::remove_settings(&paths).unwrap();
    }
}

#[test]
fn combined_nvidia_setup_checks_isolated_rotation_before_shared_migration() {
    use crate::cli::credential_vault::{fail_next_retrieval_for, CredentialsEnvelope};
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let isolated = paths.nvidia_nim_credentials();
    let mut store = CredentialStore::empty();
    store.insert(NVIDIA_NIM_API_KEY, "synthetic-existing".to_owned());
    save_credentials(&isolated, &mut store).unwrap();
    let before = fs::read(&isolated).unwrap();
    let envelope = CredentialsEnvelope::parse(&before).unwrap();
    let plaintext = br#"{"OPENAI_API_KEY":"synthetic-shared"}"#;
    super::super::settings::write_private_file(&paths.credentials, plaintext, "credential store")
        .unwrap();

    for outage in [true, false] {
        let mut input =
            &b"y\ny\nNVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\ny\nn\n"[..];
        let mut error = Vec::new();
        let result = configure_with_credentials(
            &paths,
            &mut input,
            &mut Vec::new(),
            &mut error,
            |_, _, _, selected| {
                selected.insert(NVIDIA_NIM_API_KEY, "synthetic-updated".to_owned());
                if outage {
                    fail_next_retrieval_for(envelope.key_reference());
                }
                Ok(())
            },
        )
        .unwrap();
        if outage {
            assert_eq!(result, 2);
            assert!(String::from_utf8_lossy(&error).contains("vault is unavailable"));
            assert!(!paths.model.try_exists().unwrap());
            assert!(fs::read(&paths.credentials).unwrap() == plaintext);
            assert_eq!(fs::read(&isolated).unwrap(), before);
            for path in [&paths.credentials, &isolated] {
                assert!(!path
                    .with_file_name("credentials.json.pending")
                    .try_exists()
                    .unwrap());
            }
        } else {
            assert_eq!(result, 0);
            assert!(paths.model.try_exists().unwrap());
            assert_eq!(
                load_credentials(&paths.credentials)
                    .unwrap()
                    .unwrap()
                    .get("OPENAI_API_KEY"),
                Some("synthetic-shared")
            );
            assert_eq!(
                load_credentials(&isolated)
                    .unwrap()
                    .unwrap()
                    .get(NVIDIA_NIM_API_KEY),
                Some("synthetic-updated")
            );
        }
    }
    super::super::settings::remove_settings(&paths).unwrap();
}

#[test]
fn nvidia_builtin_setup_preserves_the_original_encrypted_credential_generation() {
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let mut existing = CredentialStore::empty();
    existing.insert("OPENAI_API_KEY", "synthetic-existing-openai-key".to_owned());
    save_credentials(&paths.credentials, &mut existing).unwrap();
    let before = fs::read(&paths.credentials).unwrap();

    // Reuse a preconfigured NVIDIA key to drive the real setup routine without a
    // real terminal's masked prompt or any network request.
    let mut settings = CredentialStore::empty();
    settings.insert(NVIDIA_NIM_API_KEY, "synthetic-nvidia-key".to_owned());
    let isolated = paths.nvidia_nim_credentials();
    save_credentials(&isolated, &mut settings).unwrap();

    let mut input = &b"y\nNVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\n\ny\nn\n"[..];
    let mut output = Vec::new();
    let mut error = Vec::new();
    assert_eq!(
        configure(&paths, &mut input, &mut output, &mut error).unwrap(),
        0
    );
    let output_text = String::from_utf8_lossy(&output);
    assert!(output_text.contains("Saved NVIDIA NIM"));
    assert!(output_text.contains(&format!(
        "Encrypted NVIDIA NIM credential file: {}",
        isolated.display()
    )));
    assert!(!String::from_utf8_lossy(&output).contains("synthetic-nvidia-key"));
    // Old binaries must be able to read their original bytes while the new
    // provider remains configured.
    assert!(
        fs::read(&paths.credentials).unwrap() == before,
        "NVIDIA NIM setup changed the shared credential generation"
    );
    assert!(load_credentials(&paths.credentials)
        .unwrap()
        .unwrap()
        .get(NVIDIA_NIM_API_KEY)
        .is_none());
    let saved = load_credentials(&isolated).unwrap().unwrap();
    assert!(saved.get(NVIDIA_NIM_API_KEY) == Some("synthetic-nvidia-key"));
    assert_eq!(saved.len(), 1);
    assert!(
        !String::from_utf8_lossy(&fs::read(&isolated).unwrap()).contains("synthetic-nvidia-key")
    );
    let mut status = Vec::new();
    write_status(&mut status, None, [0, 1], 0, &paths, false).unwrap();
    let status = String::from_utf8(status).unwrap();
    assert!(status.contains("Encrypted NVIDIA NIM credential file:"));
    assert!(!status.contains("Encrypted credential file:"));
    assert!(!status.contains("synthetic-nvidia-key"));
    super::super::settings::remove_settings(&paths).unwrap();
    assert!(!isolated.exists());
    assert!(!paths.credentials.exists());
}

#[test]
fn nvidia_unreadable_store_does_not_hide_unrelated_setup_status() {
    use crate::test_support::{lock_environment, RestoreEnvironmentVariable, TempDir};
    let _environment_lock = lock_environment();
    let directory = TempDir::new();
    let _config_home = RestoreEnvironmentVariable::set("XDG_CONFIG_HOME", directory.path());
    let _openai_env = RestoreEnvironmentVariable::remove("OPENAI_API_KEY");
    let paths = user_settings_paths().unwrap();
    let mut existing = CredentialStore::empty();
    existing.insert(
        "OPENAI_API_KEY",
        "synthetic-openai-status-do-not-print".to_owned(),
    );
    save_credentials(&paths.credentials, &mut existing).unwrap();
    save_model_configuration(
        &paths.model,
        "openai",
        "gpt-4.1",
        RoutingMode::Manual,
        false,
        None,
    )
    .unwrap();
    fs::create_dir_all(paths.nvidia_nim_credentials()).unwrap();
    let mut output = Vec::new();
    assert_eq!(show_status(&mut output, true).unwrap(), 0);
    assert!(!String::from_utf8_lossy(&output).contains("synthetic-openai-status"));
    let status: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(status["provider"], "openai");
    assert_eq!(status["credential_count"], 1);
    assert_eq!(status["nvidia_nim_credentials"], "unavailable");
    assert_eq!(status["provider_readiness"]["configured"], true);
}

#[test]
fn nvidia_setup_refuses_to_restore_defaults_after_reset_at_confirmation() {
    assert_nvidia_setup_rejects_reset_at_confirmation(true, false);
}

#[test]
fn nvidia_setup_refuses_to_save_after_reset_without_model_defaults() {
    assert_nvidia_setup_rejects_reset_at_confirmation(false, false);
}

#[test]
fn nvidia_setup_refuses_to_migrate_legacy_credentials_removed_by_reset() {
    assert_nvidia_setup_rejects_reset_at_confirmation(false, true);
}

fn assert_nvidia_setup_rejects_reset_at_confirmation(
    has_model_defaults: bool,
    legacy_shared_store: bool,
) {
    use std::io::Cursor;

    struct ResetAtConfirmation<'a> {
        prefix: Cursor<&'a [u8]>,
        confirm: Cursor<&'a [u8]>,
        paths: &'a UserSettingsPaths,
        reset: bool,
    }

    impl Read for ResetAtConfirmation<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let count = self.prefix.read(bytes)?;
            if count != 0 {
                return Ok(count);
            }
            if !self.reset {
                super::super::settings::remove_settings(self.paths).unwrap();
                self.reset = true;
            }
            self.confirm.read(bytes)
        }
    }

    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    if legacy_shared_store {
        super::super::settings::write_private_file(
            &paths.credentials,
            br#"{"OPENAI_API_KEY":"synthetic-existing-key"}"#,
            "credential store",
        )
        .unwrap();
    } else {
        let mut existing = CredentialStore::empty();
        existing.insert("OPENAI_API_KEY", "synthetic-existing-key".to_owned());
        save_credentials(&paths.credentials, &mut existing).unwrap();
    }
    if has_model_defaults {
        save_model_configuration(
            &paths.model,
            "openai",
            "gpt-4.1",
            RoutingMode::Automatic,
            true,
            Some(1_000_000),
        )
        .unwrap();
    }
    let prefix: &[u8] = if legacy_shared_store {
        b"y\ny\nNVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\n"
    } else {
        b"y\nNVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\n"
    };
    let mut input = ResetAtConfirmation {
        prefix: Cursor::new(prefix),
        confirm: Cursor::new(&b"y\nn\n"[..]),
        paths: &paths,
        reset: false,
    };
    let mut output = Vec::new();
    let mut error = Vec::new();
    let result = configure_with_credentials(
        &paths,
        &mut input,
        &mut output,
        &mut error,
        |_, _, _, credentials| {
            assert!(credentials.is_empty());
            credentials.insert(NVIDIA_NIM_API_KEY, "synthetic-first-nvidia".to_owned());
            Ok(())
        },
    )
    .unwrap();
    assert!(input.reset);
    assert_eq!(result, 2);
    assert!(String::from_utf8_lossy(&error).contains("changed during setup"));
    assert!(!paths.model.exists());
    assert!(!paths.credentials.exists());
    assert!(!paths.nvidia_nim_credentials().exists());
}

#[test]
fn dedicated_saved_key_rotation_and_removal_are_scoped_and_confirmed() {
    use saved_key::Change;
    for id in [
        "ollama",
        "anthropic",
        "openAI",
        "custom:work",
        "https://invalid.example",
        "",
    ] {
        assert!(Change::resolve(id, true).is_none());
    }
    for (id, field) in [
        ("openai", "OPENAI_API_KEY"),
        ("nvidia_nim", NVIDIA_NIM_API_KEY),
    ] {
        let dir = crate::test_support::TempDir::new();
        let paths = settings_paths(&dir);
        let mut store = CredentialStore::empty();
        store.insert("GEMINI_API_KEY", "synthetic-other".into());
        save_credentials(&paths.credentials, &mut store).unwrap();
        let target = if field == NVIDIA_NIM_API_KEY {
            paths.nvidia_nim_credentials()
        } else {
            paths.credentials.clone()
        };
        let before = fs::read(&paths.credentials).unwrap();
        fs::write(&paths.model, b"unchanged model").unwrap();
        fs::write(&paths.provider_profiles, b"unchanged profiles").unwrap();
        for (key, answer, expected) in [
            (Some("synthetic-cancel"), "n\n", None),
            (Some("synthetic-first"), "y\n", Some("synthetic-first")),
            (Some("synthetic-next"), "y\n", Some("synthetic-next")),
            (None, "", Some("synthetic-next")),
            (None, "y\n", None),
            (None, "y\n", None),
        ] {
            let previous = fs::read(&target).ok();
            let mut output = Vec::new();
            let mut error = Vec::new();
            let mut prompted = false;
            let code = Change::resolve(id, key.is_none())
                .unwrap()
                .run(
                    &paths,
                    &mut answer.as_bytes(),
                    &mut output,
                    &mut error,
                    |_, _| {
                        prompted = true;
                        Ok(key.unwrap().into())
                    },
                )
                .unwrap();
            if !cfg!(unix) {
                assert_eq!(code, 2);
                assert!(String::from_utf8_lossy(&error).contains("durability"));
                assert!(!prompted);
                assert!(output.is_empty());
                assert_eq!(fs::read(&target).ok(), previous);
                assert_eq!(fs::read(&paths.credentials).unwrap(), before);
                assert_eq!(fs::read(&paths.model).unwrap(), b"unchanged model");
                assert_eq!(
                    fs::read(&paths.provider_profiles).unwrap(),
                    b"unchanged profiles"
                );
                assert!(!paths
                    .model
                    .with_file_name("provider-settings.lock")
                    .exists());
                continue;
            }
            assert_eq!(code, 0, "{}", String::from_utf8_lossy(&error));
            assert_eq!(prompted, key.is_some());
            assert!(error.is_empty());
            assert!(!String::from_utf8_lossy(&output).contains("synthetic-"));
            let document = fs::read(&target).ok();
            if answer != "y\n" {
                assert_eq!(previous, document);
            }
            if let Some(bytes) = document {
                assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-"));
            }
            let saved = load_credentials(&target).unwrap();
            assert_eq!(saved.as_ref().and_then(|s| s.get(field)), expected);
            assert_eq!(
                load_credentials(&paths.credentials)
                    .unwrap()
                    .unwrap()
                    .get("GEMINI_API_KEY"),
                Some("synthetic-other")
            );
            if field == NVIDIA_NIM_API_KEY {
                assert_eq!(fs::read(&paths.credentials).unwrap(), before);
            }
            assert_eq!(fs::read(&paths.model).unwrap(), b"unchanged model");
            assert_eq!(
                fs::read(&paths.provider_profiles).unwrap(),
                b"unchanged profiles"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn dedicated_saved_key_requires_fresh_confirmation_after_settings_change() {
    use saved_key::Change;
    struct ChangeOnRead<'a> {
        paths: &'a UserSettingsPaths,
        reply: &'a [u8],
        reset: bool,
        changed: bool,
    }
    impl Read for ChangeOnRead<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.changed {
                self.changed = true;
                if self.reset {
                    crate::cli::settings::remove_settings(self.paths).unwrap();
                } else {
                    assert_eq!(
                        add_profile::run(
                            self.paths,
                            &mut &b"fixture-stale-confirmation\nollama-chat\nhttp://127.0.0.1:11434\ny\n"[..],
                            &mut Vec::new(),
                            &mut Vec::new(),
                        )
                        .unwrap(),
                        0
                    );
                }
            }
            self.reply.read(buf)
        }
    }
    for reset in [true, false] {
        let directory = crate::test_support::TempDir::new();
        let paths = settings_paths(&directory);
        let mut input = ChangeOnRead {
            paths: &paths,
            reply: b"y\n",
            reset,
            changed: false,
        };
        let mut error = Vec::new();
        let code = Change::resolve("openai", false)
            .unwrap()
            .run(&paths, &mut input, &mut Vec::new(), &mut error, |_, _| {
                Ok("synthetic-never-saved".to_owned())
            })
            .unwrap();
        assert!(input.changed);
        assert_ne!(code, 0);
        assert!(String::from_utf8_lossy(&error).contains("settings changed during confirmation"));
        assert!(!paths.credentials.exists());
        assert!(!paths.model.exists());
        assert_eq!(paths.provider_profiles.exists(), !reset);
    }
}

#[cfg(unix)]
#[test]
fn dedicated_saved_key_rejects_locked_store_and_conflicting_rotation() {
    use crate::cli::credential_vault::{fail_next_retrieval_for, CredentialsEnvelope};
    let dir = crate::test_support::TempDir::new();
    let paths = settings_paths(&dir);
    let mut store = CredentialStore::empty();
    store.insert("OPENAI_API_KEY", "synthetic-first".into());
    save_credentials(&paths.credentials, &mut store).unwrap();
    let mut expected = fs::read(&paths.credentials).unwrap();
    let change = saved_key::Change::resolve("openai", false).unwrap();
    for locked in [true, false] {
        let mut error = Vec::new();
        let code = change
            .run(
                &paths,
                &mut &b"y\n"[..],
                &mut Vec::new(),
                &mut error,
                |_, _| {
                    if locked {
                        fail_next_retrieval_for(
                            CredentialsEnvelope::parse(&expected)
                                .unwrap()
                                .key_reference(),
                        );
                    } else {
                        store.insert("OPENAI_API_KEY", "synthetic-concurrent".into());
                        save_credentials(&paths.credentials, &mut store).unwrap();
                        expected = fs::read(&paths.credentials).unwrap();
                    }
                    Ok("synthetic-refused".into())
                },
            )
            .unwrap();
        assert_ne!(code, 0);
        let diagnostic = String::from_utf8_lossy(&error);
        assert!(!diagnostic.contains("synthetic-"));
        assert!(
            diagnostic.contains(if locked {
                "vault is unavailable or locked"
            } else {
                "changed during this operation"
            }),
            "{diagnostic}"
        );
        assert!(!paths
            .credentials
            .with_file_name("credentials.json.pending")
            .exists());
        assert_eq!(fs::read(&paths.credentials).unwrap(), expected);
    }
}

#[test]
fn setup_does_not_accept_a_key_as_an_argument_or_echo_it() {
    for option in ["--save-key", "--remove-key", "--recover-key"] {
        let mut error = Vec::new();
        let args = [option.into(), "openai".into(), "synthetic-argument".into()];
        let mut output = Vec::new();
        assert_eq!(
            run(&args, &mut io::empty(), &mut output, &mut error).unwrap(),
            2
        );
        let error = String::from_utf8_lossy(&error);
        assert!(
            error.contains("unrecognized or duplicate option"),
            "{error}"
        );
        assert!(!error.contains("synthetic-argument"));
        assert!(!String::from_utf8_lossy(&output).contains("synthetic-argument"));
    }
}

#[cfg(unix)]
#[test]
fn guided_setup_retries_only_the_selected_credential_store() {
    use std::os::unix::fs::PermissionsExt;

    // A privileged UID does not exercise the denied read/write lock open.
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    for nvidia in [true, false] {
        let directory = crate::test_support::TempDir::new();
        let paths = settings_paths(&directory);
        fs::create_dir_all(paths.model.parent().unwrap()).unwrap();
        fs::set_permissions(
            paths.model.parent().unwrap(),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let shared_lock = paths.credentials.with_file_name("credentials.json.lock");
        fs::write(&shared_lock, b"").unwrap();
        fs::set_permissions(&shared_lock, fs::Permissions::from_mode(0o400)).unwrap();
        assert_eq!(
            fs::OpenOptions::new()
                .write(true)
                .open(&shared_lock)
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied,
        );

        let mut input = if nvidia {
            &b"NVIDIA NIM\nnvidia/nemotron-3-nano-omni-30b-a3b-reasoning\ny\nn\n"[..]
        } else {
            &b"OpenAI\ngpt-4.1\ny\nn\n"[..]
        };
        let mut error = Vec::new();
        let mut collected = false;
        let result = configure_with_credentials(
            &paths,
            &mut input,
            &mut Vec::new(),
            &mut error,
            |_, _, _, selected| {
                collected = true;
                selected.insert(NVIDIA_NIM_API_KEY, "synthetic-isolated".into());
                Ok(())
            },
        )
        .unwrap();
        if nvidia {
            assert_eq!(result, 0, "{}", String::from_utf8_lossy(&error));
            assert!(collected);
            assert!(paths.nvidia_nim_credentials().exists());
            assert!(paths.model.exists());
        } else {
            assert_eq!(result, 2);
            assert!(!collected);
            assert!(String::from_utf8_lossy(&error).contains("credential"));
            assert!(!paths.model.exists());
        }
        assert!(!paths.credentials.exists());
        assert!(!paths
            .credentials
            .with_file_name("credentials.json.pending")
            .exists());
        assert_eq!(
            fs::metadata(&shared_lock).unwrap().permissions().mode() & 0o777,
            0o400
        );
    }
}

#[test]
fn interactive_profile_requires_explicit_scope_and_preserves_existing_routes() {
    use crate::cli::provider_profiles::{load_provider_profiles, selected_profile};
    let _lock = lock_environment();
    let _restore_endpoint =
        RestoreEnvironmentVariable::remove("REJENTT_PROVIDER_FIXTURE_ENDPOINT_API_KEY");
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let run = |form: &str| {
        add_profile::run(
            &paths,
            &mut form.as_bytes(),
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .unwrap()
    };
    let base =
        "fixture-endpoint\nopenai-compatible-chat\nhttps://example.invalid/v1/chat/completions\n";
    assert_eq!(run(&format!("{base}n\n")), 0);
    assert!(!paths.model.parent().unwrap().exists());
    for invalid in [
        "http://example.invalid/chat",
        "http://127.0.0.1:8080/v1/chat/completions",
        "https://user@example.invalid/chat",
        "https://example.invalid?key=secret",
        "https://example.invalid/#token",
        "https://example.invalid:0/chat",
    ] {
        assert_ne!(
            run(&format!(
                "fixture-endpoint\nopenai-compatible-chat\n{invalid}\ny\n"
            )),
            0
        );
        assert!(!paths.provider_profiles.exists());
    }
    assert_eq!(run(&format!("{base}y\n")), 0);
    let saved = fs::read(&paths.provider_profiles).unwrap();
    assert_ne!(
        run("fixture-endpoint\nopenai-responses\nhttps://second.invalid/responses\ny\n"),
        0
    );
    assert_eq!(fs::read(&paths.provider_profiles).unwrap(), saved);
    assert_eq!(
        run("fixture-local\nollama-chat\nhttp://127.0.0.1:11434\ny\n"),
        0
    );
    let profiles = load_provider_profiles(&paths.provider_profiles).unwrap();
    let selected = selected_profile(&profiles, "fixture-endpoint", "model").unwrap();
    let key = selected.credential_name();
    let (_, endpoint, _) = selected.into_target();
    assert_eq!(endpoint, "https://example.invalid/v1/chat/completions");
    assert_eq!(
        key.as_deref(),
        Some("REJENTT_PROVIDER_FIXTURE_ENDPOINT_API_KEY")
    );
    let selected = selected_profile(&profiles, "fixture-local", "model").unwrap();
    let key = selected.credential_name();
    let (_, endpoint, _) = selected.into_target();
    assert_eq!(endpoint, "http://127.0.0.1:11434/api/chat");
    assert_eq!(key, None);
    assert!(!paths.credentials.exists() && !paths.model.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn interactive_profile_never_rebinds_orphaned_keys_or_model_defaults() {
    let _lock = lock_environment();
    let directory = TempDir::new();
    let paths = settings_paths(&directory);
    let attempt = || {
        add_profile::run(&paths,&mut &b"fixture-unbound\nopenai-responses\nhttps://example.invalid/v1/responses\ny\n"[..],&mut Vec::new(),&mut Vec::new()).unwrap()
    };
    let key = "REJENTT_PROVIDER_FIXTURE_UNBOUND_API_KEY";
    let _restore = RestoreEnvironmentVariable::remove(key);
    {
        let _env = RestoreEnvironmentVariable::set(key, "synthetic");
        assert_ne!(attempt(), 0);
        assert!(!paths.provider_profiles.exists());
    }
    let config = b"provider = \"fixture-unbound\"\nmodel = \"unchanged\"\n";
    fs::write(&paths.model, config).unwrap();
    assert_ne!(attempt(), 0);
    assert!(!paths.provider_profiles.exists());
    assert_eq!(fs::read(&paths.model).unwrap(), config);
}

#[test]
fn profile_activation_is_exact_reversible_and_does_not_rebind_credentials() {
    use crate::cli::provider_profiles::{load_provider_profiles, selected_profile};
    let _lock = lock_environment();
    let _restore_one = RestoreEnvironmentVariable::remove("REJENTT_PROVIDER_FIXTURE_ONE_API_KEY");
    let _restore_two = RestoreEnvironmentVariable::remove("REJENTT_PROVIDER_FIXTURE_TWO_API_KEY");
    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    for id in ["fixture-one", "fixture-two"] {
        let form = format!("{id}\nopenai-responses\nhttps://{id}.invalid/responses\ny\n");
        assert_eq!(
            add_profile::run(
                &paths,
                &mut form.as_bytes(),
                &mut Vec::new(),
                &mut Vec::new()
            )
            .unwrap(),
            0
        );
    }
    let before = fs::read(&paths.provider_profiles).unwrap();
    let run = |id: &str, enable, form: &str| {
        let mut output = Vec::new();
        let result = activation::run(
            &paths,
            id.as_ref(),
            enable,
            &mut form.as_bytes(),
            &mut output,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(!String::from_utf8(output).unwrap().contains(".invalid"));
        result
    };
    assert_ne!(run("fixture-missing", false, "yes\n"), 0);
    assert_eq!(run("fixture-one", false, "n\n"), 0);
    assert_eq!(fs::read(&paths.provider_profiles).unwrap(), before);
    assert_eq!(run("fixture-one", false, "y\n"), 0);
    let disabled = fs::read(&paths.provider_profiles).unwrap();
    let profiles = load_provider_profiles(&paths.provider_profiles).unwrap();
    assert!(selected_profile(&profiles, "fixture-one", "m").is_err());
    assert_eq!(
        selected_profile(&profiles, "fixture-two", "m")
            .unwrap()
            .credential_name()
            .as_deref(),
        Some("REJENTT_PROVIDER_FIXTURE_TWO_API_KEY")
    );
    assert_ne!(
        run(
            "fixture-one",
            true,
            "https://fixture-two.invalid/responses\ny\n"
        ),
        0
    );
    assert_eq!(run("fixture-one", false, ""), 0);
    assert_eq!(fs::read(&paths.provider_profiles).unwrap(), disabled);
    assert_eq!(
        run(
            "fixture-one",
            true,
            "https://fixture-one.invalid/responses\ny\n"
        ),
        0
    );
    assert_eq!(fs::read(&paths.provider_profiles).unwrap(), before);
    assert!(!paths.credentials.exists() && !paths.model.exists());
}

#[test]
fn profile_disable_preserves_a_confirmed_add_during_its_prompt() {
    use crate::cli::provider_profiles::load_provider_profiles;
    let _lock = lock_environment();
    let _restore_one = RestoreEnvironmentVariable::remove("REJENTT_PROVIDER_FIXTURE_ONE_API_KEY");
    let _restore_two = RestoreEnvironmentVariable::remove("REJENTT_PROVIDER_FIXTURE_TWO_API_KEY");

    struct ConfirmAfter<F> {
        other_setup: Option<F>,
        response: &'static [u8],
    }

    impl<F: FnOnce()> std::io::Read for ConfirmAfter<F> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !buf.is_empty() {
                if let Some(other_setup) = self.other_setup.take() {
                    other_setup();
                }
            }
            std::io::Read::read(&mut self.response, buf)
        }
    }

    let directory = crate::test_support::TempDir::new();
    let paths = settings_paths(&directory);
    let add = |id: &str| {
        let form = format!("{id}\nopenai-responses\nhttps://{id}.invalid/responses\ny\n");
        assert_eq!(
            add_profile::run(
                &paths,
                &mut form.as_bytes(),
                &mut Vec::new(),
                &mut Vec::new(),
            )
            .unwrap(),
            0
        );
    };
    add("fixture-one");
    let mut input = ConfirmAfter {
        other_setup: Some(|| add("fixture-two")),
        response: b"y\n",
    };

    assert_eq!(
        activation::run(
            &paths,
            "fixture-one".as_ref(),
            false,
            &mut input,
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .unwrap(),
        0
    );
    let profiles = load_provider_profiles(&paths.provider_profiles).unwrap();
    let states: Vec<_> = profiles
        .iter()
        .map(|p| (p.id.as_str(), p.enabled))
        .collect();
    assert_eq!(states, [("fixture-one", false), ("fixture-two", true)]);
    assert!(!paths.credentials.exists() && !paths.model.exists());
}
