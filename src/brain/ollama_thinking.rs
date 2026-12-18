//! Capability negotiation for the built-in, fixed loopback Ollama route.
use super::{encode_model_request, validate_model_name, ModelError, OLLAMA_ADDRESS};
use std::io::{self, Read};
use std::time::Duration;

const MAX_SHOW_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct OllamaThinking {
    pub(crate) enable: bool,
    pub(crate) disable: bool,
}

pub(crate) fn probe(model: &str) -> io::Result<OllamaThinking> {
    validate_model_name(model)
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .max_response_header_size(16 * 1024)
        .timeout_connect(Some(Duration::from_secs(1)))
        .timeout_global(Some(Duration::from_secs(3)))
        .build();
    let request =
        serde_json::to_vec(&serde_json::json!({"model": model})).map_err(io::Error::other)?;
    let mut response = ureq::Agent::new_with_config(config)
        .post(format!("http://{OLLAMA_ADDRESS}/api/show"))
        .header("Content-Type", "application/json")
        .send(&request[..])
        .map_err(|_| io::Error::other("Ollama reasoning capabilities unavailable"))?;
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take((MAX_SHOW_BYTES + 1) as u64)
        .read_to_end(&mut body)?;
    if body.len() > MAX_SHOW_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Ollama capability response exceeded limit",
        ));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&body).map_err(io::Error::other)?;
    Ok(capabilities(&metadata))
}

fn capabilities(metadata: &serde_json::Value) -> OllamaThinking {
    let Some(values) = metadata
        .pointer("/thinking/values")
        .and_then(serde_json::Value::as_array)
    else {
        return OllamaThinking::default();
    };
    // Named/mixed effort sets are not boolean controls in this lane. A sole
    // false is documented as no thinking support, not an Off selection.
    if values.is_empty() || values.iter().any(|value| !value.is_boolean()) {
        return OllamaThinking::default();
    }
    let enable = values.iter().any(|value| value.as_bool() == Some(true));
    let disable = enable && values.iter().any(|value| value.as_bool() == Some(false));
    OllamaThinking { enable, disable }
}

pub(super) fn request_override(
    request: Vec<u8>,
    think: Option<bool>,
) -> Result<Vec<u8>, ModelError> {
    let Some(think) = think else {
        return Ok(request);
    };
    let mut body: serde_json::Value =
        serde_json::from_slice(&request).map_err(|_| ModelError::RequestEncoding)?;
    body["think"] = serde_json::Value::Bool(think);
    encode_model_request(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_metadata_backed_boolean_options_are_supported() {
        assert_eq!(
            capabilities(&json!({"thinking":{"values":[false,true],"default":true}})),
            OllamaThinking {
                enable: true,
                disable: true
            }
        );
        assert_eq!(
            capabilities(&json!({"thinking":{"values":[true]}})),
            OllamaThinking {
                enable: true,
                disable: false
            }
        );
        for value in [
            json!([false]),
            json!(["low", "medium", "high"]),
            json!([false, "high"]),
            json!(["true"]),
            json!([]),
        ] {
            assert_eq!(
                capabilities(&json!({"thinking":{"values":value}})),
                OllamaThinking::default()
            );
        }
        assert_eq!(
            capabilities(&json!({"capabilities":["thinking"]})),
            OllamaThinking::default()
        );
    }

    #[test]
    fn default_preserves_exact_legacy_request_and_explicit_think_is_boolean() {
        let bytes = br#"{ "model": "fixture", "stream": true, "tools": [] }"#.to_vec();
        assert_eq!(request_override(bytes.clone(), None).unwrap(), bytes);
        for value in [false, true] {
            let encoded = request_override(bytes.clone(), Some(value)).unwrap();
            let body: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(
                body,
                json!({"model":"fixture","stream":true,"tools":[],"think":value})
            );
        }
    }
}
