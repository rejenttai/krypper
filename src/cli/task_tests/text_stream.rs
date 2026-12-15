use super::*;

#[test]
fn task_help_documents_stream_text_jsonl_limits() {
    let (code, output, error) = run(
        &[OsString::from("--help")],
        "",
        SocketAddr::from(([127, 0, 0, 1], 0)),
    );

    assert_eq!(code, 0, "{error}");
    assert!(output.contains("--stream-text-jsonl"));
    assert!(output.contains("requires --json"));
    assert!(output.contains("built-in Responses or"));
    assert!(output.contains("Anthropic Messages only; configured profiles and other providers"));
    assert!(output.contains("reject before a provider request"));
    assert!(output.contains("excludes tool arguments"));
    assert!(output.contains("thinking/signatures, prompts and results"));
    assert!(output.contains("partial preview"));
    assert!(output.contains("not saved or replayable"));
}

#[test]
fn task_rejects_unsupported_text_stream_provider_before_local_request() {
    use std::io::ErrorKind;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake Ollama endpoint");
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let endpoint = listener.local_addr().expect("listener address");
    let request_observed = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            match listener.accept() {
                Ok((_stream, _)) => return true,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("accept fake provider request: {error}"),
            }
        }
    });
    let args = [
        "--goal",
        "Create the requested output",
        "--max-actions",
        "1",
        "--model",
        "fixture-model",
        "--json",
        "--stream-text-jsonl",
    ]
    .map(OsString::from);
    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let mut error = Vec::new();

    let code = run_task_with_endpoint(&args, &mut input, &mut output, &mut error, endpoint)
        .expect("usage error is reported normally");

    assert_eq!(code, 2);
    assert!(String::from_utf8_lossy(&error)
        .contains("selected provider does not support --stream-text-jsonl"));
    assert!(!request_observed.join().expect("request probe completed"));
}

#[cfg(target_os = "linux")]
#[test]
fn task_rejects_text_stream_with_automatic_fallback_before_provider_request() {
    const CHILD_MARKER: &str = "REJENTT_TEST_AUTOMATIC_FALLBACK_STREAM_CHILD";
    const TEST_PATH: &str = "cli::task::tests::text_stream::task_rejects_text_stream_with_automatic_fallback_before_provider_request";
    if std::env::var_os(CHILD_MARKER).is_some() {
        run_automatic_fallback_stream_fixture();
        return;
    }

    let output = std::process::Command::new(
        std::env::current_exe().expect("resolve the current Rust test executable"),
    )
    .args(["--exact", TEST_PATH, "--nocapture", "--test-threads=1"])
    .env(CHILD_MARKER, "1")
    .output()
    .expect("run the environment-sensitive fixture in an isolated test process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected_test_line = format!("test {TEST_PATH} ... ok");
    assert!(
        output.status.success() && stdout.lines().any(|line| line == expected_test_line),
        "isolated fixture failed\nstdout:\n{}\nstderr:\n{}",
        stdout,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
fn run_automatic_fallback_stream_fixture() {
    use crate::brain::capability_evidence::{
        now_unix_secs, EvidenceHealth, ProviderEvidenceObservation, ProviderEvidenceRecord,
    };
    use crate::routing::{CapabilityName, CapabilityProvenance};
    use std::time::{Duration, Instant};

    let _environment = lock_environment();
    let settings = crate::test_support::TempDir::with_prefix("rejentt-auto-fallback-stream-");
    let xdg_config_home = settings.path().join("config");
    let _restore_xdg_config = RestoreEnvironmentVariable::set("XDG_CONFIG_HOME", &xdg_config_home);
    let _restore_project_config = RestoreEnvironmentVariable::remove("REJENTT_CONFIG");
    let _restore_api_key =
        RestoreEnvironmentVariable::set("OPENAI_API_KEY", "fixture-token-not-sent");

    let proxy = TcpListener::bind(("127.0.0.1", 0)).expect("bind provider proxy probe");
    proxy
        .set_nonblocking(true)
        .expect("make provider proxy probe nonblocking");
    let proxy_address = proxy.local_addr().expect("read provider proxy address");
    let proxy_url = format!("http://{proxy_address}");
    let _restore_http_proxy = RestoreEnvironmentVariable::set("HTTP_PROXY", &proxy_url);
    let _restore_http_proxy_lower = RestoreEnvironmentVariable::set("http_proxy", &proxy_url);
    let _restore_https_proxy = RestoreEnvironmentVariable::set("HTTPS_PROXY", &proxy_url);
    let _restore_https_proxy_lower = RestoreEnvironmentVariable::set("https_proxy", &proxy_url);
    let _restore_all_proxy = RestoreEnvironmentVariable::set("ALL_PROXY", &proxy_url);
    let _restore_all_proxy_lower = RestoreEnvironmentVariable::set("all_proxy", &proxy_url);
    let _restore_no_proxy = RestoreEnvironmentVariable::set("NO_PROXY", "127.0.0.1,localhost,::1");
    let _restore_no_proxy_lower =
        RestoreEnvironmentVariable::set("no_proxy", "127.0.0.1,localhost,::1");

    let proxy_request = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            match proxy.accept() {
                Ok((mut stream, _)) => {
                    let mut request = [0; 1024];
                    let count = stream.read(&mut request).unwrap_or(0);
                    let _ = stream.write_all(
                        b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return Some(String::from_utf8_lossy(&request[..count]).into_owned());
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("accept provider proxy request: {error}"),
            }
        }
    });

    let paths = super::super::super::settings::user_settings_paths()
        .expect("temporary per-user settings path");
    let model = "gpt-4.1";
    let catalog_payload = br#"{
        "openai": {
            "name": "OpenAI",
            "doc": "https://platform.openai.com/docs",
            "models": {
                "gpt-4.1": {
                    "name": "GPT-4.1",
                    "tool_call": true,
                    "limit": {"context": 1047576, "output": 32768},
                    "cost": {"input": 2, "output": 8}
                }
            }
        }
    }"#;
    crate::catalog_sources::import_catalog_payload(
        &super::super::super::model_catalog::cache_path_for_user_settings(&paths.model),
        &crate::catalog_sources::ModelsDevSource,
        catalog_payload,
        now_unix_secs(),
    )
    .expect("persist temporary catalog pricing for automatic fallback");
    let provider = crate::brain::provider_descriptor_by_selector("openai")
        .copied()
        .expect("OpenAI provider descriptor");
    let credentials = super::super::super::settings::CredentialStore::empty();
    let (revision, configured) =
        super::super::super::setup_probe::configuration_revision_for_provider(
            &paths,
            provider,
            model,
            &credentials,
        )
        .expect("create the temporary provider configuration revision");
    assert!(configured);
    let mut evidence = ProviderEvidenceRecord::new(
        "openai",
        model,
        &revision,
        ProviderEvidenceObservation {
            observed_at_unix_secs: now_unix_secs(),
            health: EvidenceHealth::Healthy,
            latency_ms: 12,
            rate_limit_status: None,
            retry_after_secs: None,
            failure_code: None,
            usage: None,
        },
    )
    .expect("valid successful probe evidence");
    evidence
        .add_capability_fact(
            CapabilityName::DecisionRequest,
            Some(true),
            CapabilityProvenance::Verified,
        )
        .expect("record a verified decision request");
    super::super::super::model_evidence::record_probe(&paths, evidence)
        .expect("persist temporary successful probe evidence");

    let workspace = TempWorkspace::new();
    let arguments = [
        OsString::from("--goal"),
        OsString::from("Create the requested output"),
        OsString::from("--max-actions"),
        OsString::from("1"),
        OsString::from("--workspace"),
        workspace.path().as_os_str().to_owned(),
        OsString::from("--json"),
        OsString::from("--stream-text-jsonl"),
    ];
    let mut defaults = Some(super::super::super::config::ModelDefaults {
        model: model.to_owned(),
        provider: Some("openai".to_owned()),
        routing_mode: super::super::super::config::RoutingMode::Automatic,
        allow_cross_provider_data_transfer: false,
        fallback_budget_micro_usd: Some(1_000_000_000),
        path: paths.model,
    });
    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let mut error = Vec::new();

    let code = run_task_with_selection_loader(
        &arguments,
        &mut input,
        &mut output,
        &mut error,
        SocketAddr::from(([127, 0, 0, 1], 0)),
        true,
        |_| Ok(defaults.take()),
    )
    .expect("automatic fallback is rejected as a usage error");

    let proxy_request = proxy_request.join().expect("proxy probe completed");
    assert_eq!(code, 2);
    assert!(output.is_empty());
    let error = String::from_utf8_lossy(&error);
    assert!(
        error.contains("--stream-text-jsonl is not supported with automatic fallback"),
        "{error}"
    );
    assert_eq!(proxy_request, None);
}

#[test]
fn task_text_stream_preflight_rejects_verified_and_automatic_fallback_modes() {
    assert_eq!(
        super::stream_text_preflight_error(true, true, false, Some(true)),
        Some("--stream-text-jsonl is not supported with --verified")
    );
    assert_eq!(
        super::stream_text_preflight_error(true, false, true, Some(true)),
        Some("--stream-text-jsonl is not supported with automatic fallback")
    );
}
