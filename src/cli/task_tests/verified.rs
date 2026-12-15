use super::*;

#[test]
fn verified_cli_passes_task_session_file_evidence_without_correction() {
    let fixture = TempWorkspace::new();
    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"expected.txt","contents":"verified"}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete artifact ready\n",
        address,
    );
    assert_eq!(code, 0, "{error}");
    assert!(output.contains("Task outcome: succeeded"));
    assert!(output.contains("Verification: Passed"));
    assert!(output.contains("Correction: not needed; checks passed"));
    assert!(output.contains("Actions: 2/2"));
    assert_eq!(
        fs::read(fixture.path().join("expected.txt")).unwrap(),
        b"verified"
    );
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_accepts_registered_patch_evidence_for_the_exact_file() {
    let fixture = TempWorkspace::new();
    fs::write(fixture.path().join("expected.txt"), "old\n").expect("write initial file");
    let patch = "--- a/expected.txt\n+++ b/expected.txt\n@@ -1 +1 @@\n-old\n+new\n";
    let (address, server) = mock_server(vec![model_tool(
        "apply_patch",
        json!({"path":"expected.txt", "patch":patch}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete patched file\n",
        address,
    );

    assert_eq!(code, 0, "{error}");
    assert!(output.contains("Verification: Passed"));
    assert_eq!(
        fs::read(fixture.path().join("expected.txt")).unwrap(),
        b"new\n"
    );
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_accepts_successful_read_evidence_for_the_exact_file() {
    let fixture = TempWorkspace::new();
    fs::write(fixture.path().join("expected.txt"), "readable").expect("write file");
    let (address, server) = mock_server(vec![model_tool(
        "read_file",
        json!({"path":"expected.txt"}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete read verified\n",
        address,
    );

    assert_eq!(code, 0, "{error}");
    assert!(output.contains("Task outcome: succeeded"));
    assert!(output.contains("Verification: Passed"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_accepts_successful_range_read_evidence_for_the_exact_file() {
    let fixture = TempWorkspace::new();
    fs::write(fixture.path().join("expected.txt"), "first\nsecond\n").expect("write file");
    let (address, server) = mock_server(vec![model_tool(
        "read_range",
        json!({"path":"expected.txt","start_line":1,"max_lines":2}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete range read verified\n",
        address,
    );

    assert_eq!(code, 0, "{error}");
    assert!(output.contains("Task outcome: succeeded"));
    assert!(output.contains("Verification: Passed"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_guides_rejected_replacements_without_disclosing_plan_data() {
    let hint = "match unique text or use a patch with exact surrounding context";
    for machine in [false, true] {
        let fixture = TempWorkspace::new();
        let path = fixture.path().join("private-target.txt");
        let before = "PRIVATE_MATCH twice PRIVATE_MATCH";
        fs::write(&path, before).unwrap();
        let (address, server) = mock_server(vec![model_tool(
            "replace_text",
            json!({
                "path":"private-target.txt",
                "match_text":"PRIVATE_MATCH",
                "replacement_text":"PRIVATE_REPLACEMENT"
            }),
        )]);
        let mut args = verified_args(fixture.path(), "4", "expected.txt");
        if machine {
            args.push("--json".into());
        }
        let (code, output, error) = run(&args, "complete must_not_run\n", address);

        assert_eq!(code, 1);
        assert_eq!(server.join().unwrap().len(), 1);
        assert_eq!(fs::read_to_string(path).unwrap(), before);
        assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
        for private in [
            "private-target.txt",
            "PRIVATE_MATCH",
            "PRIVATE_REPLACEMENT",
            "must_not_run",
        ] {
            assert!(!output.contains(private) && !error.contains(private));
        }
        let report = if machine { &error } else { &output };
        assert!(report.contains("Task outcome: failed"));
        assert!(report.contains("workspace plan contained an invalid operation"));
        assert!(report.contains("Actions: 1/4"));
        assert!(!error.contains(hint));
        if machine {
            assert!(!output.contains(hint));
            for line in output.lines() {
                serde_json::from_str::<Value>(line).expect("only structured events on stdout");
            }
        } else {
            assert_eq!(output.matches(hint).count(), 1);
        }
    }
}

#[test]
fn verified_cli_accepts_successful_replace_evidence_for_the_exact_file() {
    let fixture = TempWorkspace::new();
    let path = fixture.path().join("expected.txt");
    fs::write(&path, "old text").expect("write file");
    let (address, server) = mock_server(vec![model_tool(
        "replace_text",
        json!({
            "path":"expected.txt",
            "match_text":"old text",
            "replacement_text":"new text"
        }),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete replacement verified\n",
        address,
    );

    assert_eq!(code, 0, "{error}");
    assert!(output.contains("Task outcome: succeeded"));
    assert!(output.contains("Verification: Passed"));
    assert_eq!(fs::read(path).unwrap(), b"new text");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_corrects_unknown_file_evidence_once_within_the_original_budget() {
    let fixture = TempWorkspace::new();
    let (address, server) = mock_server(vec![
        model_tool(
            "create_file",
            json!({"path":"wrong.txt","contents":"not the requested output"}),
        ),
        model_text("The expected output file is missing; create it."),
        model_tool(
            "create_file",
            json!({"path":"expected.txt","contents":"corrected"}),
        ),
    ]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "7", "expected.txt"),
        "complete initial plan\ncomplete corrected plan\n",
        address,
    );
    assert_eq!(code, 0, "{error}");
    assert!(output.contains("Verification: Passed"));
    assert!(output.contains("Correction: attempted once"));
    assert!(output.contains("Actions: 4/7"));
    assert_eq!(
        fs::read(fixture.path().join("expected.txt")).unwrap(),
        b"corrected"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
}

#[test]
fn verified_cli_reports_unknown_when_budget_cannot_fit_a_correction() {
    let fixture = TempWorkspace::new();
    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"wrong.txt","contents":"not the requested output"}),
    )]);

    let (code, output, _error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete initial plan\n",
        address,
    );
    assert_eq!(code, 1);
    assert!(output.contains("Task outcome: failed"));
    assert!(output.contains("Verification: Unknown"));
    assert!(output.contains("Correction: skipped; insufficient remaining action budget"));
    assert!(output.contains("Actions remaining: 0"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_reports_failed_file_evidence_without_retrying_the_failed_action() {
    let fixture = TempWorkspace::new();
    let (address, server) = mock_server(vec![model_tool(
        "read_file",
        json!({"path":"expected.txt"}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "5", "expected.txt"),
        "",
        address,
    );
    assert_eq!(code, 1);
    assert!(output.contains("Task outcome: failed"));
    assert!(output.contains("Verification: Failed"), "{error}\n{output}");
    assert!(output.contains("Correction: skipped; initial turn did not complete normally"));
    assert!(output.contains("Stop reason: ActionFailed"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_prefers_failed_file_evidence_over_success_in_the_same_turn() {
    let fixture = TempWorkspace::new();
    let path = fixture.path().join("expected.txt");
    fs::write(&path, "existing").expect("write existing file");
    let proposed = model_tools(vec![
        ("read_file", json!({"path":"expected.txt"})),
        (
            "create_file",
            json!({"path":"expected.txt","contents":"replace is not allowed"}),
        ),
    ]);
    let (address, server) = mock_server(vec![proposed.clone(), proposed]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "5", "expected.txt"),
        "",
        address,
    );

    assert_eq!(code, 1, "{error}");
    assert!(output.contains("Verification: Failed"), "{error}\n{output}");
    assert!(output.contains("Stop reason: ActionFailed"));
    assert_eq!(fs::read(path).unwrap(), b"existing");
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn verified_cli_does_not_treat_directory_creation_failure_as_file_evidence() {
    let fixture = TempWorkspace::new();
    fs::write(fixture.path().join("expected.txt"), "existing").expect("write file");
    let (address, server) = mock_server(vec![model_tool(
        "create_directory",
        json!({"path":"expected.txt"}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "5", "expected.txt"),
        "",
        address,
    );

    assert_eq!(code, 1, "{error}");
    assert!(output.contains("Verification: Unknown"));
    assert!(!output.contains("match unique text"));
    assert!(output.contains("Stop reason: ActionFailed"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_does_not_treat_successful_directory_creation_as_file_evidence() {
    let fixture = TempWorkspace::new();
    let path = fixture.path().join("expected.txt");
    let (address, server) = mock_server(vec![model_tool(
        "create_directory",
        json!({"path":"expected.txt"}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "2", "expected.txt"),
        "complete directory created\n",
        address,
    );

    assert_eq!(code, 1, "{error}");
    assert!(output.contains("Verification: Unknown"));
    assert!(path.is_dir());
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_does_not_retry_denied_workspace_operations() {
    let fixture = TempWorkspace::new();
    let outside = fixture.root.join("outside.txt");
    fs::write(&outside, "unchanged").expect("write outside sentinel");
    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"../outside.txt","contents":"must be denied"}),
    )]);

    let (code, output, _) = run(
        &verified_args(fixture.path(), "5", "expected.txt"),
        "",
        address,
    );
    assert_eq!(code, 1);
    assert!(output.contains("Verification: Unknown"));
    assert!(output.contains("Correction: skipped; initial turn did not complete normally"));
    assert!(output.contains("Stop reason: ActionFailed"));
    assert_eq!(fs::read(&outside).unwrap(), b"unchanged");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_preserves_cancellation_and_unknown_evidence() {
    let fixture = TempWorkspace::new();
    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"wrong.txt","contents":"not the requested output"}),
    )]);

    let (code, output, _) = run(
        &verified_args(fixture.path(), "5", "expected.txt"),
        "cancel\n",
        address,
    );
    assert_eq!(code, 130);
    assert!(output.contains("Task outcome: cancelled by caller"));
    assert!(output.contains("Verification: Unknown"));
    assert!(output.contains("Correction: skipped; initial turn did not complete normally"));
    assert!(output.contains("Stop reason: Cancelled"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_resume_requires_fresh_file_observation_and_repeated_options() {
    let fixture = TempWorkspace::new();
    let checkpoint = fixture.root.join("pause.json");
    let (address, server) = mock_server(vec![
        model_tool(
            "create_file",
            json!({"path":"expected.txt","contents":"saved output"}),
        ),
        model_tool("read_file", json!({"path":"expected.txt"})),
    ]);

    let mut first_args = verified_args(fixture.path(), "3", "expected.txt");
    first_args.extend([
        OsString::from("--checkpoint-out"),
        checkpoint.as_os_str().to_owned(),
    ]);
    let (first_code, first_output, first_error) = run(&first_args, "continue\n", address);
    assert_eq!(first_code, 0, "{first_error}\n{first_output}");
    assert!(first_output.contains("Task outcome: paused (still running)"));
    assert!(first_output.contains("Correction: deferred until checkpoint resume"));

    let mut resume_args = vec![
        "--resume",
        checkpoint.to_str().unwrap(),
        "--max-actions",
        "2",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    resume_args.push(fixture.path().as_os_str().to_owned());
    resume_args.extend(
        [
            "--model",
            "fixture-model",
            "--verified",
            "--verify-file",
            "expected.txt",
        ]
        .into_iter()
        .map(OsString::from),
    );
    let (resume_code, resume_output, resume_error) =
        run(&resume_args, "complete resumed task\n", address);
    assert_eq!(resume_code, 0, "{resume_error}");
    assert!(resume_output.contains("Task outcome: succeeded"));
    assert!(resume_output.contains("Verification: Passed"));
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn verified_cli_resume_rechecks_tests_after_a_later_turn_mutates_the_workspace() {
    let fixture = TempWorkspace::new();
    let checkpoint = fixture.root.join("after-passing-test.json");
    let mut session = TaskSession::new_in_workspace(fixture.path()).unwrap();
    let (task_id, turn_id) = {
        let task = session.create_task("Create the requested output");
        task.transition(TaskState::Running).unwrap();
        let task_id = task.id();
        let turn_id = task.create_turn().unwrap();
        task.transition_turn(turn_id, TurnState::Running).unwrap();
        (task_id, turn_id)
    };
    session
        .complete_turn_with_activity(
            task_id,
            turn_id,
            TurnOutcome::Success {
                result: "continued after tests".to_owned(),
            },
            &[
                TurnActivitySummary::ProcessFinished {
                    succeeded: true,
                    output_bytes: 0,
                },
                TurnActivitySummary::OfflineCargoTestFinished {
                    filter_hash: None,
                    passed: true,
                    retry_any_filter: false,
                },
                TurnActivitySummary::Continued,
            ],
        )
        .unwrap();
    fs::write(&checkpoint, session.export_checkpoint().unwrap()).unwrap();

    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"expected.txt","contents":"created after tests"}),
    )]);
    let mut args = vec![
        "--resume",
        checkpoint.to_str().unwrap(),
        "--max-actions",
        "2",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    args.push(fixture.path().as_os_str().to_owned());
    args.extend(
        [
            "--model",
            "fixture-model",
            "--verified",
            "--verify-file",
            "expected.txt",
        ]
        .into_iter()
        .map(OsString::from),
    );

    let (code, output, error) = run(&args, "complete output created\n", address);

    assert_eq!(code, 1, "{error}\n{output}");
    assert!(output.contains("Task outcome: failed"));
    assert!(output.contains("Verification: Passed"));
    assert!(output.contains("Test verification: Failed"));
    assert_eq!(
        fs::read(fixture.path().join("expected.txt")).unwrap(),
        b"created after tests"
    );
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_resume_keeps_failed_test_filter_after_unrelated_pass_and_continue() {
    let fixture = TempWorkspace::new();
    let checkpoint = fixture.root.join("after-filter-mismatch.json");
    let mut session = TaskSession::new_in_workspace(fixture.path()).unwrap();
    let (task_id, turn_id) = {
        let task = session.create_task("Create the requested output");
        task.transition(TaskState::Running).unwrap();
        let task_id = task.id();
        let turn_id = task.create_turn().unwrap();
        task.transition_turn(turn_id, TurnState::Running).unwrap();
        (task_id, turn_id)
    };
    session
        .complete_turn_with_activity(
            task_id,
            turn_id,
            TurnOutcome::Success {
                result: "continued after a mismatched test rerun".to_owned(),
            },
            &[
                TurnActivitySummary::ProcessFinished {
                    succeeded: false,
                    output_bytes: 0,
                },
                TurnActivitySummary::OfflineCargoTestFinished {
                    filter_hash: Some([1; 32]),
                    passed: false,
                    retry_any_filter: false,
                },
                TurnActivitySummary::TextReplaced { bytes_written: 18 },
                TurnActivitySummary::ProcessFinished {
                    succeeded: true,
                    output_bytes: 0,
                },
                TurnActivitySummary::OfflineCargoTestFinished {
                    filter_hash: Some([2; 32]),
                    passed: true,
                    retry_any_filter: false,
                },
                TurnActivitySummary::Continued,
            ],
        )
        .unwrap();
    fs::write(&checkpoint, session.export_checkpoint().unwrap()).unwrap();

    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"expected.txt","contents":"created after mismatch"}),
    )]);
    let mut args = vec![
        "--resume",
        checkpoint.to_str().unwrap(),
        "--max-actions",
        "2",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    args.push(fixture.path().as_os_str().to_owned());
    args.extend(
        [
            "--model",
            "fixture-model",
            "--verified",
            "--verify-file",
            "expected.txt",
        ]
        .into_iter()
        .map(OsString::from),
    );

    let (code, output, error) = run(&args, "complete output created\n", address);

    assert_eq!(code, 1, "{error}\n{output}");
    assert!(output.contains("Task outcome: failed"));
    assert!(output.contains("Verification: Passed"));
    assert!(output.contains("Test verification: Failed"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn verified_cli_checkpoint_after_correction_keeps_the_invocation_allowance_used() {
    let fixture = TempWorkspace::new();
    let checkpoint = fixture.root.join("pause-after-correction.json");
    let (address, server) = mock_server(vec![
        model_tool(
            "create_file",
            json!({"path":"wrong.txt","contents":"not the requested output"}),
        ),
        model_text("The required file is missing; create it."),
        model_tool(
            "create_file",
            json!({"path":"expected.txt","contents":"corrected"}),
        ),
        model_tool("read_file", json!({"path":"expected.txt"})),
    ]);

    let mut first_args = verified_args(fixture.path(), "7", "expected.txt");
    first_args.extend([
        OsString::from("--checkpoint-out"),
        checkpoint.as_os_str().to_owned(),
    ]);
    let (first_code, first_output, first_error) =
        run(&first_args, "complete initial turn\ncontinue\n", address);
    assert_eq!(first_code, 0, "{first_error}\n{first_output}");
    assert!(first_output.contains("Task outcome: paused (still running)"));
    assert!(first_output.contains("Correction: attempted once"));
    assert!(first_output.contains("Checkpoint saved:"));
    assert_eq!(
        fs::read(fixture.path().join("expected.txt")).unwrap(),
        b"corrected"
    );

    let mut resume_args = vec![
        "--resume",
        checkpoint.to_str().unwrap(),
        "--max-actions",
        "2",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    resume_args.push(fixture.path().as_os_str().to_owned());
    resume_args.extend(
        [
            "--model",
            "fixture-model",
            "--verified",
            "--verify-file",
            "expected.txt",
        ]
        .into_iter()
        .map(OsString::from),
    );
    let (resume_code, resume_output, resume_error) =
        run(&resume_args, "complete resumed turn\n", address);
    assert_eq!(resume_code, 0, "{resume_error}");
    assert!(resume_output.contains("Task outcome: succeeded"));
    assert!(resume_output.contains("Verification: Passed"));
    assert_eq!(server.join().unwrap().len(), 4);
}

#[test]
fn verified_json_pause_can_resume_after_observation_delivery_fails() {
    #[derive(Default)]
    struct DisconnectedObservationWriter {
        prior_output: Vec<u8>,
    }

    impl Write for DisconnectedObservationWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.starts_with(b"Observation ")
                && self.prior_output.ends_with(b"continue, or cancel: ")
            {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "verified observation consumer disconnected",
                ));
            }
            self.prior_output.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let fixture = TempWorkspace::new();
    let checkpoint = fixture.root.join("verified-pause.json");
    let path = fixture.path().join("expected.txt");
    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"expected.txt","contents":"first action"}),
    )]);
    let mut args = verified_args(fixture.path(), "3", "expected.txt");
    args.extend([
        OsString::from("--json"),
        OsString::from("--checkpoint-out"),
        checkpoint.as_os_str().to_owned(),
    ]);

    let mut events = Vec::new();
    let error = run_task_with_endpoint(
        &args,
        &mut Cursor::new(b"continue\n"),
        &mut events,
        &mut DisconnectedObservationWriter::default(),
        address,
    )
    .expect_err("broken human-output sink must still be reported");
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(server.join().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), "first action");

    let saved: Value = serde_json::from_slice(&fs::read(&checkpoint).unwrap()).unwrap();
    let task_id = saved["tasks"][0]["id"].as_str().expect("saved task ID");
    let paused_event: Value = serde_json::from_slice(&events).expect("one JSONL event");
    assert_eq!(paused_event["task_id"], task_id);

    // A replay of the first action must not replace the current file.
    fs::write(&path, "changed before resume").unwrap();
    let resume_args = [
        OsString::from("--json"),
        OsString::from("--resume"),
        checkpoint.into_os_string(),
        OsString::from("--workspace"),
        fixture.path().as_os_str().to_owned(),
        OsString::from("--max-actions"),
        OsString::from("3"),
    ];
    let (code, resumed, diagnostics) = run(
        &resume_args,
        "read expected.txt\ncreate next.txt resumed\ncomplete done\n",
        address,
    );
    assert_eq!(code, 0, "{diagnostics}");
    let resumed: Value = serde_json::from_str(&resumed).expect("one resumed JSONL event");
    assert_eq!(resumed["task_id"], task_id);
    assert!(diagnostics.contains("changed before resume"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "changed before resume");
    assert_eq!(
        fs::read_to_string(fixture.path().join("next.txt")).unwrap(),
        "resumed",
    );
}

#[test]
fn verified_cli_rejects_hosted_provider_before_credential_lookup() {
    let fixture = TempWorkspace::new();
    let args = [
        "--goal",
        "Create the requested output",
        "--max-actions",
        "2",
        "--workspace",
        fixture.path().to_str().unwrap(),
        "--model",
        "fixture-model",
        "--provider",
        "cloudflare",
        "--verified",
        "--verify-file",
        "expected.txt",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    let (code, output, error) = run(&args, "", SocketAddr::from(([127, 0, 0, 1], 0)));
    assert_eq!(code, 2);
    assert!(output.is_empty());
    assert!(error.contains("--verified requires the local Ollama provider"));
}

#[test]
fn verified_cli_rejects_configured_hosted_provider_before_credential_lookup() {
    let fixture = TempWorkspace::new();
    let config_path = fixture.root.join("model-config.toml");
    fs::write(
        &config_path,
        "model = \"fixture-model\"\nprovider = \"cloudflare\"\n",
    )
    .expect("write configured model defaults");
    let args = [
        "--goal",
        "Create the requested output",
        "--max-actions",
        "2",
        "--workspace",
        fixture.path().to_str().unwrap(),
        "--verified",
        "--verify-file",
        "expected.txt",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    let mut input = Cursor::new(Vec::new());
    let mut output = Vec::new();
    let mut error = Vec::new();
    let code = run_task_with_selection_loader(
        &args,
        &mut input,
        &mut output,
        &mut error,
        SocketAddr::from(([127, 0, 0, 1], 0)),
        true,
        |stderr| {
            let Some(defaults) = super::super::super::config::load_model_defaults(&config_path)
                .map_err(
                    super::super::super::model_selection::ConfiguredModelSelectionError::Config,
                )?
            else {
                return Ok(None);
            };
            writeln!(
                stderr,
                "using model defaults from {}",
                defaults.path.display()
            )
            .expect("write fixture diagnostic");
            Ok(Some(defaults))
        },
    )
    .expect("run configured provider preflight fixture");

    let error = String::from_utf8(error).unwrap();
    assert_eq!(code, 2);
    assert!(output.is_empty());
    assert!(error.contains("--verified requires the local Ollama provider"));
    assert!(!error.contains("CLOUDFLARE_ACCOUNT_ID"));
}

#[cfg(target_os = "linux")]
#[test]
fn offline_profile_ignores_project_config_and_fails_before_model_selection() {
    let _environment_lock = lock_environment();
    let fixture = TempWorkspace::new();
    let user_config_home = fixture.root.join("user-config");
    fs::create_dir_all(&user_config_home).expect("create separate user config home");
    let _restore_config_home =
        RestoreEnvironmentVariable::set("XDG_CONFIG_HOME", &user_config_home);
    let project_config = fixture.root.join("project-settings.toml");
    fs::write(
        &project_config,
        "model = \"fixture-model\"\nprovider = \"ollama\"\n",
    )
    .expect("write hostile project model config");
    let (toolchain, registry) = create_offline_profile_roots(&fixture.root);
    let project_profile = project_config.with_file_name("offline-process.json");
    fs::write(
        &project_profile,
        serde_json::to_vec(&json!({
            "version": 1,
            "toolchain_root": toolchain,
            "registry_root": registry,
        }))
        .unwrap(),
    )
    .expect("write project-side process settings");
    fs::write(
        fixture.path().join("offline-process.json"),
        fs::read(&project_profile).unwrap(),
    )
    .expect("write workspace process settings");
    let _restore_project_config =
        RestoreEnvironmentVariable::set("REJENTT_CONFIG", project_config.as_os_str());

    let mut arguments = vec![
        "--goal",
        "Check that the host profile stays private",
        "--max-actions",
        "1",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    arguments.push(fixture.path().as_os_str().to_owned());
    arguments.extend(
        ["--sandbox-profile", "offline"]
            .into_iter()
            .map(OsString::from),
    );
    let selection_calls = std::cell::Cell::new(0);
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
        |_| {
            selection_calls.set(selection_calls.get() + 1);
            Err(super::super::super::model_selection::ConfiguredModelSelectionError::ProfileFromOverride)
        },
    )
    .expect("missing host profile should be a CLI usage error");

    assert_eq!(code, 2);
    assert!(String::from_utf8(error)
        .unwrap()
        .contains("the offline sandbox profile is not configured"));
    assert!(output.is_empty());
    assert_eq!(selection_calls.get(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn offline_profile_rejects_a_workspace_that_contains_its_private_settings_file() {
    let _environment_lock = lock_environment();
    let fixture = TempWorkspace::new();
    let _restore_home = RestoreEnvironmentVariable::set("HOME", fixture.path());
    let _restore_config_home = RestoreEnvironmentVariable::remove("XDG_CONFIG_HOME");
    let _restore_project_config = RestoreEnvironmentVariable::remove("REJENTT_CONFIG");
    let (toolchain, registry) = create_offline_profile_roots(&fixture.root);
    let settings_path = fixture.path().join(".config/rejentt/offline-process.json");
    super::super::super::settings::save_offline_process_configuration(
        &settings_path,
        &toolchain,
        &registry,
    )
    .expect("write private offline process settings into workspace");

    let mut arguments = vec![
        "--goal",
        "Reject a workspace that can edit trusted settings",
        "--max-actions",
        "1",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    arguments.push(fixture.path().as_os_str().to_owned());
    arguments.extend(
        ["--sandbox-profile", "offline"]
            .into_iter()
            .map(OsString::from),
    );
    let selection_calls = std::cell::Cell::new(0);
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
        |_| {
            selection_calls.set(selection_calls.get() + 1);
            Err(super::super::super::model_selection::ConfiguredModelSelectionError::ProfileFromOverride)
        },
    )
    .expect("overlapping settings file should be a CLI usage error");

    assert_eq!(code, 2);
    assert!(String::from_utf8(error)
        .unwrap()
        .contains("offline process settings must be outside the task workspace"));
    assert!(output.is_empty());
    assert_eq!(selection_calls.get(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn offline_profile_allows_a_project_under_home_when_user_settings_are_outside_it() {
    let _environment_lock = lock_environment();
    let fixture = TempWorkspace::new();
    let _restore_home = RestoreEnvironmentVariable::set("HOME", &fixture.root);
    let _restore_config_home = RestoreEnvironmentVariable::remove("XDG_CONFIG_HOME");
    let _restore_project_config = RestoreEnvironmentVariable::remove("REJENTT_CONFIG");
    let (toolchain, registry) = create_offline_profile_roots(&fixture.root);
    let settings_path = fixture.root.join(".config/rejentt/offline-process.json");
    super::super::super::settings::save_offline_process_configuration(
        &settings_path,
        &toolchain,
        &registry,
    )
    .expect("write private user settings outside the project");

    let mut arguments = vec![
        "--goal",
        "Complete a nested project task",
        "--max-actions",
        "1",
        "--workspace",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    arguments.push(fixture.path().as_os_str().to_owned());
    arguments.extend(
        ["--sandbox-profile", "offline"]
            .into_iter()
            .map(OsString::from),
    );
    let mut input = Cursor::new(b"complete task safely\n".to_vec());
    let mut output = Vec::new();
    let mut error = Vec::new();
    let code = run_task_with_selection_loader(
        &arguments,
        &mut input,
        &mut output,
        &mut error,
        SocketAddr::from(([127, 0, 0, 1], 0)),
        false,
        |_| panic!("caller-directed task must not select a model"),
    )
    .expect("nested project should not overlap user settings");

    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&error));
    assert!(String::from_utf8(output)
        .unwrap()
        .contains("Task outcome: succeeded"));
}

#[test]
fn verified_cli_skips_correction_when_only_two_action_slots_remain() {
    let fixture = TempWorkspace::new();
    let (address, server) = mock_server(vec![model_tool(
        "create_file",
        json!({"path":"wrong.txt", "contents":"not the requested output"}),
    )]);

    let (code, output, error) = run(
        &verified_args(fixture.path(), "4", "expected.txt"),
        "complete initial plan\n",
        address,
    );

    assert_eq!(code, 1, "{error}");
    assert!(output.contains("Verification: Unknown"));
    assert!(output.contains("Correction: skipped; insufficient remaining action budget"));
    assert!(output.contains("Actions: 2/4"));
    assert!(output.contains("Actions remaining: 2"));
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn task_help_documents_verified_mode_and_file_checks() {
    let (code, output, error) = run(
        &[OsString::from("--help")],
        "",
        SocketAddr::from(([127, 0, 0, 1], 0)),
    );
    assert_eq!(code, 0, "{error}");
    assert!(output.contains("--verified"));
    assert!(output.contains("--verify-file PATH"));
    assert!(output.contains("--stream-events-jsonl"));
    assert!(output.contains("enter complete, continue, or cancel"));
    assert!(output.contains("AGENTS.md guidance"));
}

#[test]
fn verified_cli_rejects_workspace_escape_and_duplicate_check_paths() {
    let fixture = TempWorkspace::new();
    for (files, expected) in [
        (vec!["../outside.txt"], "must not escape the task workspace"),
        (
            vec!["expected.txt", "./expected.txt"],
            "each --verify-file path may be provided only once",
        ),
    ] {
        let mut args = verified_args(fixture.path(), "2", files[0]);
        if files.len() == 2 {
            args.extend(["--verify-file", files[1]].into_iter().map(OsString::from));
        }
        let (code, _, error) = run(&args, "", SocketAddr::from(([127, 0, 0, 1], 0)));
        assert_eq!(code, 2);
        assert!(error.contains(expected), "{error}");
    }

    let long_path = "a".repeat(193);
    for (path, expected) in [
        ("", "must not be empty"),
        ("bad\0path", "must not contain control characters"),
        ("/absolute/path", "must be relative to the task workspace"),
        (long_path.as_str(), "must not exceed 192 UTF-8 bytes"),
    ] {
        let args = verified_args(fixture.path(), "2", path);
        let (code, _, error) = run(&args, "", SocketAddr::from(([127, 0, 0, 1], 0)));
        assert_eq!(code, 2);
        assert!(error.contains(expected), "{error}");
    }

    let mut too_many_paths = verified_args(fixture.path(), "40", "file-0.txt");
    for index in 1..33 {
        too_many_paths.push(OsString::from("--verify-file"));
        too_many_paths.push(OsString::from(format!("file-{index}.txt")));
    }
    let (code, _, error) = run(&too_many_paths, "", SocketAddr::from(([127, 0, 0, 1], 0)));
    assert_eq!(code, 2);
    assert!(error.contains("at most 32 --verify-file paths may be provided"));
}

#[cfg(unix)]
#[test]
fn verified_cli_rejects_non_utf8_verification_paths_before_model_request() {
    use std::os::unix::ffi::OsStringExt;

    let fixture = TempWorkspace::new();
    let mut args = verified_args(fixture.path(), "2", "placeholder.txt");
    args.pop();
    args.push(OsString::from_vec(vec![b'f', b'i', b'l', b'e', 0xff]));

    let (code, _, error) = run(&args, "", SocketAddr::from(([127, 0, 0, 1], 0)));
    assert_eq!(code, 2);
    assert!(error.contains("verification file paths must be valid UTF-8"));
}
