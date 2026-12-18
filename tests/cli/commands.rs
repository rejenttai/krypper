use super::*;

#[test]
fn help_prints_usage_and_succeeds() {
    let directory = TempDir::new();
    let output = run(Some(directory.path()), &["--help"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("usage: rejentt"));
    assert!(text.contains("{show,list,write,task,task-history,models,providers,context,setup}"));
    assert!(text.contains("--version"));
    assert!(text.contains("If you installed the separate, optional rejentt-tui binary"));
    assert!(text.lines().any(|line| line == "  rejentt-tui --help"));
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn version_prints_the_build_package_version_without_running_a_command() {
    let directory = TempDir::new();
    let output = run(Some(directory.path()), &["--version"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        concat!("rejentt ", env!("CARGO_PKG_VERSION"), "\n")
    );
    assert!(stderr(&output).is_empty());

    let extra = run(Some(directory.path()), &["--version", "list"]);
    assert_eq!(extra.status.code(), Some(2));
    assert!(stdout(&extra).is_empty());
    assert!(stderr(&extra).contains("unrecognized arguments: list"));
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn missing_command_prints_usage_and_fails() {
    let output = run(None, &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("usage: rejentt"));
    assert!(stderr(&output)
        .contains("{show,list,write,task,task-history,models,providers,context,setup}"));
}

#[test]
fn workspace_commands_and_subcommand_help_do_not_read_model_defaults() {
    let workspace = TempDir::new();
    let config = workspace.path().join("config.toml");
    fs::write(&config, "broken = [").unwrap();
    for args in [
        &["list"][..],
        &["show", "--help"],
        &["list", "--help"],
        &["task", "--help"],
        &["models", "--help"],
        &["setup", "--help"],
    ] {
        let output = command(Some(workspace.path()), args)
            .env("REJENTT_CONFIG", &config)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
    }
    assert_eq!(fs::read_to_string(config).unwrap(), "broken = [");
}

#[test]
fn models_consumes_help_spellings_as_catalog_filter_values() {
    let workspace = TempDir::new();
    for args in [
        ["models", "--id", "--help", "--json"],
        ["models", "--provider", "-h", "--json"],
    ] {
        let output = run(Some(workspace.path()), &args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        assert_eq!(stdout(&output).trim(), "[]");
    }
}

#[test]
fn canonical_config_reads_user_defaults_and_respects_the_explicit_override() {
    let workspace = TempDir::new();
    let args = [
        "task",
        "--goal",
        "config fixture",
        "--max-actions",
        "1",
        "--workspace",
        "does-not-exist",
    ];
    for (override_defaults, expected) in [(false, "user-model"), (true, "explicit-model")] {
        let mut cmd = command(Some(workspace.path()), &args);
        let root = cmd._config_root.path();
        let user = root.join("xdg-config/rejentt/config.toml");
        fs::create_dir_all(user.parent().unwrap()).unwrap();
        fs::write(&user, "provider = \"openai\"\nmodel = \"user-model\"\n").unwrap();
        let explicit = root.join("explicit.toml");
        fs::write(
            &explicit,
            "provider = \"openai\"\nmodel = \"explicit-model\"\n",
        )
        .unwrap();
        if override_defaults {
            cmd.env("REJENTT_CONFIG", &explicit);
        } else {
            cmd.env_remove("REJENTT_CONFIG");
        }
        let output = cmd.env("OPENAI_API_KEY", "synthetic").output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        let error = stderr(&output);
        assert!(
            error.contains(&format!("using model '{expected}'")),
            "{error}"
        );
        assert!(error.contains("invalid workspace path"), "{error}");
    }
}

#[test]
fn providers_browse_offline_without_using_account_settings() {
    use std::collections::BTreeSet;

    let workspace = TempDir::new();
    let config_path = workspace.path().join("config.toml");
    let invalid_config = b"synthetic-private-value = [invalid";
    fs::write(&config_path, invalid_config).unwrap();
    let mut cmd = command(Some(workspace.path()), &["providers", "--json"]);
    cmd.env("REJENTT_CONFIG", &config_path);
    cmd.env("OPENAI_API_KEY", "example-sensitive-value-never-print");
    let output = cmd.output().expect("browse providers");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stderr.is_empty());
    let text = stdout(&output);
    assert!(!text.contains("example-sensitive-value-never-print"));
    assert!(!text.contains("synthetic-private-value"));
    assert!(!text.contains("https://"));
    let rows: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
    let entry = |id: &str| rows.iter().find(|row| row["id"] == id).unwrap();
    let represented: BTreeSet<_> = rows
        .iter()
        .flat_map(|row| row["catalog_ids"].as_array().unwrap())
        .map(|id| id.as_str().unwrap())
        .collect();
    let excluded = ["opencode", "opencode-zen", "opencode-go"];
    for model in rejentt::catalog_data::models().unwrap() {
        assert_eq!(
            represented.contains(model.provider.as_str()),
            !excluded.contains(&model.provider.as_str()),
            "{}",
            model.provider
        );
    }
    for id in excluded {
        assert!(!represented.contains(id));
        assert!(rows.iter().all(|row| row["id"] != id));
    }
    assert_eq!(
        entry("nvidia_nim")["connection_methods"],
        serde_json::json!(["api_key"])
    );
    assert_eq!(
        entry("nvidia_nim")["catalog_ids"],
        serde_json::json!(["nvidia"])
    );
    assert_eq!(
        entry("openai")["connection_methods"],
        serde_json::json!(["api_key"])
    );
    assert_eq!(
        entry("ollama")["connection_methods"],
        serde_json::json!(["local_runtime"])
    );
    assert!(rows
        .iter()
        .all(|row| row["configured"].is_null() && row["live_verified"].is_null()));
    assert_eq!(fs::read(config_path).unwrap(), invalid_config);
    assert_eq!(fs::read_dir(workspace.path()).unwrap().count(), 1);
}

#[test]
fn providers_filter_by_catalog_id_and_reject_unknown_or_duplicate_options() {
    let output = run(None, &["providers", "--provider", "google", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "gemini");
    for args in [
        &["providers", "--provider", "not-a-listed-provider"][..],
        &["providers", "--provider", "opencode"][..],
        &["providers", "--provider", "opencode-zen"][..],
        &["providers", "--provider", "opencode-go"][..],
        &["providers", "--provider", "--json"][..],
        &["providers", "--json", "--json"][..],
    ] {
        let output = run(None, args);
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(output.stdout.is_empty());
        assert!(stderr(&output).contains("usage: rejentt providers"));
    }
}

#[test]
fn provider_search_is_offline_and_does_not_change_exact_selection() {
    let workspace = TempDir::new();
    let config_path = workspace.path().join("config.toml");
    let invalid_config = b"synthetic-private-value = [invalid";
    fs::write(&config_path, invalid_config).unwrap();
    let browse = |args: &[&str]| {
        let mut cmd = command(Some(workspace.path()), args);
        cmd.env("REJENTT_CONFIG", &config_path);
        cmd.env("OPENAI_API_KEY", "example-sensitive-value-never-print");
        cmd.output().expect("browse providers")
    };
    let all = browse(&["providers", "--json"]);
    assert!(all.status.success(), "{}", stderr(&all));
    let all: Vec<serde_json::Value> = serde_json::from_slice(&all.stdout).unwrap();
    let filtered = browse(&["providers", "--search", " CLOUDFLARE-WORKERS ", "--json"]);
    assert!(filtered.status.success(), "{}", stderr(&filtered));
    assert!(filtered.stderr.is_empty());
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["cloudflare", "cloudflare-ai-gateway"]
    );
    for row in &rows {
        assert_eq!(
            row,
            all.iter().find(|entry| entry["id"] == row["id"]).unwrap()
        );
    }
    let text = browse(&["providers", "--search", "CLOUDFLARE-WORKERS"]);
    assert!(text.status.success(), "{}", stderr(&text));
    assert!(stdout(&text)
        .lines()
        .any(|line| line.starts_with("cloudflare\t")));
    assert!(stdout(&text)
        .lines()
        .any(|line| line.starts_with("cloudflare-ai-gateway\t")));
    let empty = browse(&["providers", "--search", "absent_fixture_query", "--json"]);
    assert!(empty.status.success(), "{}", stderr(&empty));
    assert_eq!(stdout(&empty).trim(), "[]");
    for args in [
        &["providers", "--provider", "CLOUDFLARE-WORKERS"][..],
        &["providers", "--search", " "][..],
        &["providers", "--search", "--json"][..],
        &["providers", "--search", "cloudflare", "--search", "openai"][..],
        &["providers", "--provider", "openai", "--search", "open"][..],
        &["providers", "--search", "open", "--provider", "openai"][..],
    ] {
        let output = browse(args);
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(output.stdout.is_empty());
        assert!(stderr(&output).contains("usage: rejentt providers"));
    }
    assert_eq!(fs::read(config_path).unwrap(), invalid_config);
    assert_eq!(fs::read_dir(workspace.path()).unwrap().count(), 1);
}

#[test]
fn setup_help_describes_local_configuration_and_masked_credentials() {
    let output = run(None, &["setup", "--help"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let help = stdout(&output);
    assert!(help.contains("offline model catalog"), "{help}");
    assert!(
        help.contains("encrypted under the canonical per-user `rejentt` config directory"),
        "{help}"
    );
    assert!(help.contains("may incur provider charges"), "{help}");
}

#[test]
fn setup_requires_a_terminal_for_interactive_changes() {
    let directory = TempDir::new();
    let output = run(Some(directory.path()), &["setup"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("requires an interactive terminal"));
    assert!(!directory
        .path()
        .join(".config/rejentt/config.toml")
        .exists());
}

#[test]
fn setup_status_redacts_saved_credentials_and_writes_nothing_to_the_workspace() {
    let workspace = TempDir::new();
    let xdg = TempDir::new();
    let config_directory = xdg.path().join("rejentt");
    fs::create_dir_all(&config_directory).unwrap();
    let model_config = config_directory.join("config.toml");
    fs::write(
        &model_config,
        "provider = \"openai\"\nmodel = \"gpt-4.1\"\n",
    )
    .unwrap();
    let secret = "status-secret-must-not-appear";
    let credentials = config_directory.join("credentials.json");
    fs::write(&credentials, format!("{{\"OPENAI_API_KEY\":\"{secret}\"}}")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&config_directory, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&credentials, fs::Permissions::from_mode(0o600)).unwrap();
    }

    // Browse does not create a transaction lock just to inspect a store.
    let lock = config_directory.join("credentials.json.lock");
    let before = fs::read(&credentials).unwrap();
    let lockless = command(Some(workspace.path()), &["setup", "--status"])
        .env("XDG_CONFIG_HOME", xdg.path())
        .output()
        .expect("inspect setup without an existing credential lock");
    assert_eq!(lockless.status.code(), Some(2), "{}", stderr(&lockless));
    let visible = format!("{}{}", stdout(&lockless), stderr(&lockless));
    assert!(visible.contains("credentials.json.lock"), "{visible}");
    assert!(visible.contains("run `rejentt setup`"), "{visible}");
    assert!(visible.contains("approve migration"), "{visible}");
    assert!(!visible.contains(secret), "{visible}");
    assert!(!lock.exists());
    assert_eq!(fs::read(&credentials).unwrap(), before);

    // With the existing private lock, inspection still gives migration
    // guidance without recovering, creating, or writing credential state.
    fs::write(&lock, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let output = command(Some(workspace.path()), &["setup", "--status"])
        .env("XDG_CONFIG_HOME", xdg.path())
        .output()
        .expect("show setup status");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let visible = format!("{}{}", stdout(&output), stderr(&output));
    assert!(visible.contains("approve migration"), "{visible}");
    assert!(!visible.contains(secret), "{visible}");
    assert!(!workspace
        .path()
        .join(".config/rejentt/config.toml")
        .exists());

    let json = command(Some(workspace.path()), &["setup", "--status", "--json"])
        .env("XDG_CONFIG_HOME", xdg.path())
        .output()
        .expect("show JSON setup status");
    assert_eq!(json.status.code(), Some(2), "{}", stderr(&json));
    assert!(!String::from_utf8_lossy(&json.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&json.stderr).contains(secret));
    assert_eq!(fs::read(&credentials).unwrap(), before);
    assert_eq!(fs::read(&lock).unwrap(), b"");
    assert_eq!(fs::read_dir(&config_directory).unwrap().count(), 3);
}

#[test]
fn setup_status_json_matches_manual_routing_snapshot() {
    let workspace = TempDir::new();
    let xdg = TempDir::new();
    let config_directory = xdg.path().join("rejentt");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("config.toml"),
        "provider = \"openai\"\nmodel = \"gpt-4.1\"\n",
    )
    .unwrap();

    let output = command(Some(workspace.path()), &["setup", "--status", "--json"])
        .env("XDG_CONFIG_HOME", xdg.path())
        .env_remove("REJENTT_CONFIG")
        .env_remove("OPENAI_API_KEY")
        .output()
        .expect("show status JSON for the saved manual route");
    assert!(output.status.success(), "{}", stderr(&output));
    let mut status: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(status["catalog"]["stale"].is_boolean());
    assert!(status["catalog"]["provenance"][0]["retrieved_at_unix"].is_u64());
    status["catalog"]["stale"] = serde_json::json!("<dynamic>");
    status["catalog"]["provenance"][0]["retrieved_at_unix"] = serde_json::json!("<dynamic>");
    status["full_access_available"] = serde_json::json!("<dynamic>");
    status["offline_process_profile"]["available"] = serde_json::json!("<dynamic>");
    status["offline_process_profile"]["settings_file"] = serde_json::json!("<dynamic>");
    assert_eq!(
        serde_json::to_string_pretty(&status).unwrap(),
        include_str!("../fixtures/cli/setup-status-manual.json").trim_end()
    );
}

#[test]
fn setup_status_reports_readiness_for_a_saved_provider_profile() {
    let workspace = TempDir::new();
    let xdg = TempDir::new();
    let config_directory = xdg.path().join("rejentt");
    fs::create_dir_all(&config_directory).unwrap();
    let config_path = config_directory.join("config.toml");
    let profiles_path = config_directory.join("provider-profiles.json");
    fs::write(
        &config_path,
        "provider = \"my-worker\"\nmodel = \"gpt-4.1\"\n",
    )
    .unwrap();
    fs::write(
        &profiles_path,
        r#"{"version":1,"profiles":[
          {"id":"my-worker","label":"My Worker","enabled":true,"protocol":"openai-compatible-chat","endpoint":"https://example.invalid/v1/chat/completions","credential_ref":"profile:my-worker:api-key"},
          {"id":"blocked-worker","label":"Blocked Worker","enabled":true,"protocol":"openai-compatible-chat","endpoint":"http://127.0.0.1:8080/v1/chat/completions","credential_ref":"profile:blocked-worker:api-key"}
        ]}"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&config_directory, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&profiles_path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    let output = command(Some(workspace.path()), &["setup", "--status", "--json"])
        .env("XDG_CONFIG_HOME", xdg.path())
        .env_remove("REJENTT_CONFIG")
        .env(
            "REJENTT_PROVIDER_MY_WORKER_API_KEY",
            "private-profile-secret",
        )
        .output()
        .expect("show status for the saved provider profile");
    assert!(output.status.success(), "{}", stderr(&output));
    let status: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(status["provider"], "my-worker");
    assert_eq!(status["provider_readiness"]["discoverable"], true);
    assert_eq!(status["provider_readiness"]["executable"], true);
    assert_eq!(status["provider_readiness"]["configured"], true);
    assert_eq!(status["provider_readiness"]["verification"], "unknown");
    assert_eq!(status["route"]["reason"], "manual_override");
    let profiles = status["provider_profiles"].as_array().unwrap();
    assert_eq!(profiles[0]["id"], "blocked-worker");
    assert_eq!(profiles[0]["blocked_reason"], "https_required");
    assert_eq!(profiles[1]["id"], "my-worker");
    assert!(profiles[1].get("blocked_reason").is_none());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private-profile-secret"));
}

#[test]
fn setup_routing_mode_is_per_user_and_automatic_task_fails_before_provider_access_without_probe() {
    let workspace = TempDir::new();
    let xdg = TempDir::new();
    let config_directory = xdg.path().join("rejentt");
    fs::create_dir_all(&config_directory).unwrap();
    let model_config = config_directory.join("config.toml");
    fs::write(
        &model_config,
        "provider = \"openai\"\nmodel = \"gpt-4.1\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&config_directory, fs::Permissions::from_mode(0o700)).unwrap();
    }

    let automatic = command(
        Some(workspace.path()),
        &[
            "setup",
            "--routing-mode",
            "automatic",
            "--fallback-budget-usd",
            "0.25",
        ],
    )
    .env("XDG_CONFIG_HOME", xdg.path())
    .output()
    .expect("save automatic routing preferences");
    assert!(automatic.status.success(), "{}", stderr(&automatic));
    assert!(stdout(&automatic).contains("Bounded fallback: enabled"));

    let task = command(
        Some(workspace.path()),
        &[
            "task",
            "--goal",
            "do not send a request without verified route evidence",
            "--max-actions",
            "1",
            "--workspace",
            workspace.path().to_str().unwrap(),
        ],
    )
    .env("REJENTT_CONFIG", &model_config)
    .env("XDG_CONFIG_HOME", xdg.path())
    .output()
    .expect("reject automatic routing without current probe evidence");
    assert_eq!(task.status.code(), Some(2), "{}", stderr(&task));
    assert!(stderr(&task).contains("automatic routing found no eligible model"));
    assert!(!stderr(&task).contains("selected route"));

    let manual = command(
        Some(workspace.path()),
        &["setup", "--routing-mode", "manual"],
    )
    .env("XDG_CONFIG_HOME", xdg.path())
    .output()
    .expect("restore manual routing preferences");
    assert!(manual.status.success(), "{}", stderr(&manual));
    let saved = fs::read_to_string(&model_config).unwrap();
    assert!(!saved.contains("routing_mode"));
    assert!(!saved.contains("fallback_budget_micro_usd"));
    assert!(saved.contains("provider = \"openai\""));
    assert!(saved.contains("model = \"gpt-4.1\""));
}

#[test]
fn unsupported_argument_prints_error_and_usage() {
    let output = run(None, &["--unsupported"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("usage: rejentt"));
    assert!(stderr(&output).contains("error: unrecognized arguments: --unsupported"));
}

#[test]
fn help_and_option_terminators_follow_the_command_parser_rules() {
    let directory = TempDir::new();
    fs::write(directory.path().join("-note.txt"), "leading option\n").unwrap();

    let show = run(Some(directory.path()), &["show", "--", "-note.txt"]);
    let help = run(Some(directory.path()), &["write", "--stdin", "--help"]);
    let write = run(
        Some(directory.path()),
        &["write", "--", "-created.txt", "-draft"],
    );

    assert!(show.status.success());
    assert_eq!(stdout(&show), "leading option\n");
    assert!(help.status.success());
    assert!(stdout(&help).contains("usage: rejentt write"));
    assert!(help.stderr.is_empty());
    assert!(write.status.success());
    assert_eq!(
        fs::read_to_string(directory.path().join("-created.txt")).unwrap(),
        "-draft"
    );
}
