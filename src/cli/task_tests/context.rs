use super::*;

#[test]
fn repository_context_json_loader_accepts_context_and_rejects_unbounded_input() {
    let fixture = TempWorkspace::new();
    let path = fixture.root.join("context.json");
    let entries = json!([{"name":"slug","declared_in":"src/lib.rs"}]);
    let entry_bytes = serde_json::to_vec(&entries).expect("encode entries").len();
    let valid = json!({"bytes":entry_bytes,"modules":entries});
    fs::write(&path, serde_json::to_vec(&valid).expect("encode context"))
        .expect("write context fixture");
    assert_eq!(
        read_repository_context_json(&path).expect("read context"),
        valid
    );

    fs::write(&path, json!({"bytes":4097,"modules":[]}).to_string())
        .expect("write over-budget context");
    assert!(read_repository_context_json(&path)
        .expect_err("reject over-budget context")
        .to_string()
        .contains("byte count must not exceed"));

    let oversized_entries = json!([{"excerpt":"x".repeat(
        crate::harness::context::MAX_REPOSITORY_CONTEXT_BYTES
    )}]);
    let oversized_context = json!({"bytes":0,"snippets":oversized_entries});
    fs::write(
        &path,
        serde_json::to_vec(&oversized_context).expect("encode oversized entries"),
    )
    .expect("write oversized entries");
    assert!(read_repository_context_json(&path)
        .expect_err("reject entries over the actual byte budget")
        .to_string()
        .contains("entries must not exceed"));

    fs::write(&path, r#"{"bytes":1,"modules":[]}"#).expect("write mismatched byte count");
    assert!(read_repository_context_json(&path)
        .expect_err("reject mismatched byte count")
        .to_string()
        .contains("does not match its entries"));

    fs::write(
        &path,
        vec![b'x'; crate::harness::context::MAX_REPOSITORY_CONTEXT_JSON_BYTES + 1],
    )
    .expect("write oversized context file");
    assert!(read_repository_context_json(&path)
        .expect_err("reject oversized file")
        .to_string()
        .contains("must not exceed"));
}

#[test]
fn repository_context_json_measures_the_only_declared_entries_slot() {
    use super::RepositoryContextReadError;

    let fixture = TempWorkspace::new();
    let path = fixture.root.join("context.json");
    for (selected, other) in [("snippets", "modules"), ("modules", "snippets")] {
        let mut value = json!({"bytes": 2, "source": "local-export"});
        value[selected] = json!([]);
        fs::write(&path, value.to_string()).unwrap();
        assert_eq!(read_repository_context_json(&path).unwrap(), value);

        for unexpected in [
            serde_json::Value::Null,
            json!({}),
            json!([]),
            json!("synthetic-marker"),
        ] {
            value[other] = unexpected;
            fs::write(&path, value.to_string()).unwrap();
            let error = read_repository_context_json(&path).unwrap_err();
            assert!(matches!(error, RepositoryContextReadError::ExpectedEntries));
            assert!(!error.to_string().contains("synthetic-marker"));
        }
    }
    for invalid in [json!({"bytes":2}), json!({"bytes":2, "snippets":null})] {
        fs::write(&path, invalid.to_string()).unwrap();
        assert!(matches!(
            read_repository_context_json(&path),
            Err(RepositoryContextReadError::ExpectedEntries)
        ));
    }
}

#[test]
fn repository_context_json_errors_preserve_io_and_redact_invalid_input() {
    use super::RepositoryContextReadError;
    use std::error::Error;

    let fixture = TempWorkspace::new();
    let path = fixture.root.join("context.json");
    let error = read_repository_context_json(&path).unwrap_err();
    assert!(matches!(error, RepositoryContextReadError::Read(_, _)));
    let cause = error.source().unwrap().downcast_ref::<io::Error>().unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::NotFound);

    fs::write(&path, b"private-marker").unwrap();
    let error = read_repository_context_json(&path).unwrap_err();
    assert!(matches!(error, RepositoryContextReadError::InvalidJson));
    assert_eq!(
        error.to_string(),
        "repository context file must contain valid JSON"
    );
    assert!(!format!("{error:?}").contains("private-marker"));
    assert!(error.source().is_none());
}

#[test]
fn repository_context_json_rejects_local_provider_before_network_access() {
    let fixture = TempWorkspace::new();
    let context_path = fixture.root.join("context.json");
    fs::write(&context_path, r#"{"bytes":2,"modules":[]}"#).expect("write context fixture");
    let args = [
        OsString::from("--goal"),
        OsString::from("Read the brief"),
        OsString::from("--max-actions"),
        OsString::from("1"),
        OsString::from("--workspace"),
        fixture.workspace.as_os_str().to_owned(),
        OsString::from("--model"),
        OsString::from("qwen3"),
        OsString::from("--no-config"),
        OsString::from("--repository-context-json"),
        context_path.into_os_string(),
    ];
    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let mut error = Vec::new();
    let code = run_task_with_endpoint(
        &args,
        &mut input,
        &mut output,
        &mut error,
        SocketAddr::from(([127, 0, 0, 1], 0)),
    )
    .expect("reject unsupported context provider");

    assert_eq!(code, 2);
    assert!(String::from_utf8_lossy(&error)
        .contains("--repository-context-json is supported by OpenAI-compatible providers"));
    assert!(output.is_empty());
}

#[test]
fn task_observation_context_compaction_is_opt_in_and_emits_safe_accounting() {
    let fixture = TempWorkspace::new();
    let large_text = format!(
        "beginning evidence\n{}\nending evidence",
        "older detail\n".repeat(4_000)
    );
    fs::write(fixture.path().join("large.txt"), &large_text).expect("write large fixture");
    let (address, server) = mock_server(vec![
        model_tool("read_file", json!({"path":"large.txt"})),
        model_tool("complete_task", json!({"result":"read complete"})),
    ]);
    let args = vec![
        OsString::from("--goal"),
        OsString::from("Read the large fixture and finish"),
        OsString::from("--max-actions"),
        OsString::from("2"),
        OsString::from("--workspace"),
        fixture.path().as_os_str().to_owned(),
        OsString::from("--model"),
        OsString::from("fixture-model"),
        OsString::from("--no-config"),
        OsString::from("--observation-context-budget-bytes"),
        OsString::from("1024"),
    ];

    let (code, output, error) = run(&args, "", address);

    assert_eq!(code, 0, "{error}\n{output}");
    let requests = server.join().expect("mock model requests complete");
    assert_eq!(requests.len(), 2);
    let second_request = String::from_utf8_lossy(&requests[1]);
    assert!(second_request.contains("large.txt"));
    assert!(second_request.contains("Rejentt context note: text compacted"));
    assert!(second_request.contains("sha256="));
    assert!(error.contains("REJENTT_CONTEXT_COMPACTION"));
    assert!(error.contains("\"original_bytes\":"));
    assert!(error.contains("\"sent_bytes\":"));
    assert!(output.contains("beginning evidence"));
    assert!(output.contains("ending evidence"));
}

#[test]
fn observation_context_budget_argument_rejects_invalid_and_inapplicable_values() {
    let fixture = TempWorkspace::new();
    for value in ["0", "2097153", "not-a-number"] {
        let args = [
            OsString::from("--goal"),
            OsString::from("Read the fixture"),
            OsString::from("--max-actions"),
            OsString::from("1"),
            OsString::from("--observation-context-budget-bytes"),
            OsString::from(value),
        ];
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut output = Vec::new();
        let mut error = Vec::new();
        let code = super::run_task_with_endpoint(
            &args,
            &mut input,
            &mut output,
            &mut error,
            SocketAddr::from(([127, 0, 0, 1], 0)),
        )
        .expect("reject an invalid budget before running a task");
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&error).contains("observation context budget"));
        assert!(output.is_empty());
    }

    let args = [
        OsString::from("--goal"),
        OsString::from("Read the fixture"),
        OsString::from("--max-actions"),
        OsString::from("1"),
        OsString::from("--observation-context-budget-bytes"),
        OsString::from("1024"),
    ];
    let mut input = Cursor::new(Vec::<u8>::new());
    let mut output = Vec::new();
    let mut error = Vec::new();
    let code = super::run_task_with_endpoint(
        &args,
        &mut input,
        &mut output,
        &mut error,
        SocketAddr::from(([127, 0, 0, 1], 0)),
    )
    .expect("reject the option without contacting a model");
    assert_eq!(code, 2);
    assert!(String::from_utf8_lossy(&error).contains("requires a model-backed task"));
    assert!(output.is_empty());
    assert!(fixture.path().is_dir());
}
