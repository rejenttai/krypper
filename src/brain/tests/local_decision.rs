//! Cancellation must interrupt an in-flight local decision without a replay.
use super::*;
use crate::agent_loop::{BoundedDecisionSource, WorkspaceAction};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const WAIT: Duration = Duration::from_secs(3);

fn accept(listener: &TcpListener) -> TcpStream {
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(WAIT)).unwrap();
                stream.set_write_timeout(Some(WAIT)).unwrap();
                let request = read_request(&mut stream);
                assert!(request.starts_with(b"POST /api/chat HTTP/1.1\r\n"));
                return stream;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < WAIT => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("waiting for local decision: {e}"),
        }
    }
}

#[derive(Clone, Copy)]
enum Reply {
    StallHeaders,
    StallBody,
    Slow,
    Failure,
    Healthy,
}

fn exercise(streaming: bool, reply: Reply) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let mut source = if streaming {
        OllamaDecisionSource::with_streaming_endpoint("fixture", 2, address)
    } else {
        OllamaDecisionSource::with_endpoint("fixture", 2, address)
    };
    let response = || {
        let mut value: Value =
            serde_json::from_str(&tool_response("complete_task", json!({"result":"done"})))
                .unwrap();
        value["done"] = json!(true);
        ok(format!("{value}\n"))
    };
    for case in [reply, Reply::Healthy] {
        let flag = AtomicBool::new(false);
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut stream = accept(&listener);
                match case {
                    Reply::StallHeaders | Reply::StallBody => {
                        if matches!(case, Reply::StallBody) {
                            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{").unwrap();
                        }
                        // Withhold the response until the client closes its own socket.
                        thread::sleep(Duration::from_millis(40));
                        flag.store(true, Ordering::SeqCst);
                        match stream.read(&mut [0]) {
                            Ok(0) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                            other => panic!("client did not interrupt blocked I/O: {other:?}"),
                        }
                    }
                    Reply::Failure => write_mock_response(&mut stream, &MockResponse { status: 503, body: String::new() }),
                    Reply::Slow | Reply::Healthy => {
                        if matches!(case, Reply::Slow) {
                            thread::sleep(Duration::from_millis(390));
                        }
                        write_mock_response(&mut stream, &response());
                    }
                }
            });
            let selected = source.choose_action_with_metadata("fixture", &[], None, Some(&flag));
            server.join().unwrap();
            match case {
                Reply::StallHeaders | Reply::StallBody => {
                    assert!(matches!(selected.action, WorkspaceAction::Cancel));
                    assert!(source.take_token_usage().is_none());
                }
                Reply::Failure => assert!(matches!(
                    selected.action,
                    WorkspaceAction::Unsupported { .. }
                )),
                _ => assert!(
                    matches!(selected.action, WorkspaceAction::Complete {ref result} if result == "done")
                ),
            }
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });
    }
}

#[test]
fn local_decision_interrupts_header_wait() {
    for streaming in [false, true] {
        exercise(streaming, Reply::StallHeaders);
    }
}

#[test]
fn local_decision_interrupts_partial_body() {
    for streaming in [false, true] {
        exercise(streaming, Reply::StallBody);
    }
}

#[test]
fn local_decision_preserves_delayed_headers_and_errors() {
    for streaming in [false, true] {
        exercise(streaming, Reply::Slow);
        exercise(streaming, Reply::Failure);
    }
}

#[test]
fn cancelled_local_chat_summary_interrupts_a_stalled_response() {
    use crate::brain::thread_title::MetadataKind;

    for headers_sent in [false, true] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let source =
            OllamaDecisionSource::with_endpoint("fixture", 1, listener.local_addr().unwrap());
        let flag = AtomicBool::new(false);
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut stream = accept(&listener);
                if headers_sent {
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{",
                        )
                        .unwrap();
                }
                thread::sleep(Duration::from_millis(40));
                flag.store(true, Ordering::SeqCst);
                match stream.read(&mut [0]) {
                    Ok(0) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                    other => panic!("client did not interrupt blocked summary I/O: {other:?}"),
                }
            });
            let result = source.summarize_chat_cancellable(
                "summarize fixture",
                MetadataKind::Compaction { max_bytes: 1024 },
                Some(&flag),
            );
            assert!(result.is_err());
            server.join().unwrap();
        });
    }
}
