//! Explicit, read-only discovery. A listing never grants provider access.
use crate::brain::{model_agent, validate_model_name, OLLAMA_ADDRESS};
use serde::Deserialize;
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

const MAX_BYTES: u64 = 512 * 1024;
const MAX_ROWS: usize = 512;

#[derive(Clone, Copy)]
enum Runtime {
    Ollama,
    LmStudio,
}

impl Runtime {
    fn address(self) -> SocketAddr {
        match self {
            Self::Ollama => OLLAMA_ADDRESS,
            Self::LmStudio => (Ipv4Addr::LOCALHOST, 1234).into(),
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Ollama => "/api/tags",
            Self::LmStudio => "/v1/models",
        }
    }
}

#[derive(Debug, PartialEq)]
enum Failure {
    Unavailable,
    Stale,
    Invalid,
}

#[derive(Deserialize)]
struct Tags {
    models: Vec<Tag>,
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    remote_model: Option<String>,
    remote_host: Option<String>,
}

#[derive(Deserialize)]
struct Models {
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

fn decode(runtime: Runtime, bytes: &[u8]) -> Result<Vec<String>, Failure> {
    let mut names: Vec<String> = match runtime {
        Runtime::Ollama => {
            let tags: Tags = serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)?;
            if tags.models.len() > MAX_ROWS {
                return Err(Failure::Invalid);
            }
            tags.models
                .into_iter()
                .filter(|tag| tag.remote_host.is_none() && tag.remote_model.is_none())
                .map(|tag| tag.name)
                .collect()
        }
        Runtime::LmStudio => {
            let models: Models = serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)?;
            models.data.into_iter().map(|row| row.id).collect()
        }
    };
    if names.len() > MAX_ROWS
        || names.iter().any(|name| {
            validate_model_name(name).is_err() || !name.is_ascii() || name.contains("://")
        })
    {
        return Err(Failure::Invalid);
    }
    if matches!(runtime, Runtime::Ollama) {
        names.retain(|name| super::input::validate_model("ollama", name).is_ok());
    }
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

fn fetch(runtime: Runtime, address: SocketAddr) -> Result<Vec<String>, Failure> {
    if address.ip() != Ipv4Addr::LOCALHOST {
        return Err(Failure::Invalid);
    }
    let mut response = model_agent()
        .get(format!("http://{address}{}", runtime.path()))
        .header("Cache-Control", "no-cache, no-store")
        .config()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .call()
        .map_err(|_| Failure::Unavailable)?;
    if response.status() != 200 {
        return Err(Failure::Unavailable);
    }
    if response.headers().get_all("Age").iter().any(|v| v != "0")
        || response.headers().contains_key("Warning")
    {
        return Err(Failure::Stale);
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .map_err(|_| Failure::Invalid)?;
    decode(runtime, &bytes)
}

pub(super) fn list(
    name: &std::ffi::OsStr,
    output: &mut dyn Write,
    error: &mut dyn Write,
) -> io::Result<i32> {
    let runtime = match name.to_str() {
        Some("ollama") => Runtime::Ollama,
        Some("lmstudio") => Runtime::LmStudio,
        _ => {
            return crate::cli::help::usage_error(error, Some("setup"), "choose ollama or lmstudio")
        }
    };
    match fetch(runtime, runtime.address()) {
        Ok(models) => {
            if models.is_empty() {
                writeln!(output, "No eligible local models listed.")?;
            } else {
                writeln!(
                    output,
                    "Listed model IDs (access and capabilities not verified):"
                )?;
                for model in models {
                    writeln!(output, "  {model}")?;
                }
            }
            Ok(0)
        }
        Err(reason) => {
            writeln!(
                error,
                "{}",
                match reason {
                    Failure::Unavailable => "Local model list unavailable.",
                    Failure::Stale => "Local model list may be stale. Retry against the runtime.",
                    Failure::Invalid => "Invalid or oversized local model list.",
                }
            )?;
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    fn fixture(
        runtime: Runtime,
        status: &str,
        headers: &str,
        body: &str,
    ) -> Result<Vec<String>, Failure> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let thread = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("fixture accept failed: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {} HTTP/1.1", runtime.path())
            );
            for line in lines {
                let header = line.unwrap().to_ascii_lowercase();
                if header.is_empty() {
                    break;
                }
                assert!(!header.contains("authorization:") && !header.starts_with("cookie:"));
            }
            let _ = socket.write_all(response.as_bytes());
        });
        let result = fetch(runtime, addr);
        thread.join().unwrap();
        result
    }

    #[test]
    fn lists_each_protocol_without_granting_access_or_fetching_remote_models() {
        let tags = r#"{"models":[{"name":"z:q4"},{"name":"a"},{"name":"a"},{"name":"skip:CLOUD"},{"name":"hosted","remote_host":"example"}]}"#;
        assert_eq!(
            fixture(Runtime::Ollama, "200 OK", "", tags).unwrap(),
            ["a", "z:q4"]
        );
        let models = r#"{"data":[{"id":"org/q4"}]}"#;
        assert_eq!(
            fixture(Runtime::LmStudio, "200 OK", "", models).unwrap(),
            ["org/q4"]
        );
        assert!(decode(Runtime::Ollama, models.as_bytes()).is_err());
        assert!(decode(Runtime::LmStudio, tags.as_bytes()).is_err());
    }

    #[test]
    fn empty_is_not_stale_unavailable_or_invalid() {
        let body = r#"{"models":[]}"#;
        assert!(fixture(Runtime::Ollama, "200 OK", "", body)
            .unwrap()
            .is_empty());
        assert_eq!(
            fixture(Runtime::Ollama, "200 OK", "Age: 9\r\n", body),
            Err(Failure::Stale)
        );
        let target = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        target.set_nonblocking(true).unwrap();
        let location = format!(
            "Location: http://{}/other\r\n",
            target.local_addr().unwrap()
        );
        assert_eq!(
            fixture(Runtime::Ollama, "302 Found", &location, body),
            Err(Failure::Unavailable)
        );
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(
            fixture(Runtime::Ollama, "503 Busy", "", "private"),
            Err(Failure::Unavailable)
        );
        assert_eq!(
            fetch(Runtime::Ollama, ([192, 0, 2, 1], 80).into()),
            Err(Failure::Invalid)
        );
    }

    #[test]
    fn rejects_valid_json_only_when_it_exceeds_the_response_limit() {
        let body = r#"{"models":[]}"#;
        let mut padded = format!("{body}{}", " ".repeat(MAX_BYTES as usize - body.len()));
        assert_eq!(fixture(Runtime::Ollama, "200 OK", "", &padded), Ok(vec![]));
        padded.push(' ');
        assert_eq!(
            fixture(Runtime::Ollama, "200 OK", "", &padded),
            Err(Failure::Invalid)
        );
    }

    #[test]
    fn refuses_untrusted_identifiers_and_excess_rows_before_rendering() {
        for name in ["", "bad\u{1b}m", "https://example.com", "trailing "] {
            let data = serde_json::json!({"data":[{"id":name}]});
            assert_eq!(
                decode(Runtime::LmStudio, data.to_string().as_bytes()),
                Err(Failure::Invalid)
            );
        }
        let data = serde_json::json!({"models":vec![serde_json::json!({"name":"x"}); MAX_ROWS+1]});
        assert_eq!(
            decode(Runtime::Ollama, data.to_string().as_bytes()),
            Err(Failure::Invalid)
        );
    }
}
