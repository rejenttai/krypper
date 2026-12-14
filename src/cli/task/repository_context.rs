use crate::harness::context::{MAX_REPOSITORY_CONTEXT_BYTES, MAX_REPOSITORY_CONTEXT_JSON_BYTES};
use serde::de::{MapAccess, Visitor};
use serde::Deserializer;
use serde_json::Value;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(super) enum RepositoryContextReadError {
    Read(PathBuf, io::Error),
    FileTooLarge,
    InvalidJson,
    ExpectedObject,
    ExpectedEntries,
    MissingByteCount,
    ByteCountTooLarge,
    EncodeEntries,
    EntriesTooLarge,
    ByteCountMismatch,
}

impl std::fmt::Display for RepositoryContextReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(path, cause) => write!(
                formatter,
                "cannot read repository context file '{}': {cause}",
                path.display()
            ),
            Self::FileTooLarge => write!(
                formatter,
                "repository context JSON must not exceed {MAX_REPOSITORY_CONTEXT_JSON_BYTES} bytes"
            ),
            Self::InvalidJson => {
                formatter.write_str("repository context file must contain valid JSON")
            }
            Self::ExpectedObject => {
                formatter.write_str("repository context JSON must be an object")
            }
            Self::ExpectedEntries => formatter.write_str(
                "repository context JSON must contain exactly one snippets or modules array",
            ),
            Self::MissingByteCount => {
                formatter.write_str("repository context JSON must include a byte count")
            }
            Self::ByteCountTooLarge => write!(
                formatter,
                "repository context byte count must not exceed {MAX_REPOSITORY_CONTEXT_BYTES}"
            ),
            Self::EncodeEntries => {
                formatter.write_str("repository context entries could not be encoded")
            }
            Self::EntriesTooLarge => write!(
                formatter,
                "repository context entries must not exceed {MAX_REPOSITORY_CONTEXT_BYTES} bytes"
            ),
            Self::ByteCountMismatch => {
                formatter.write_str("repository context byte count does not match its entries")
            }
        }
    }
}

impl std::error::Error for RepositoryContextReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read(_, cause) => Some(cause),
            _ => None,
        }
    }
}

// Decode the three accounting fields before a generic map can merge them.
// Additional metadata and nested values retain their normal JSON semantics.
struct ContextObject;

impl<'de> Visitor<'de> for ContextObject {
    type Value = Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a repository context object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<Value, M::Error> {
        let mut object = serde_json::Map::new();
        while let Some(name) = fields.next_key::<String>()? {
            if matches!(name.as_str(), "snippets" | "modules" | "bytes")
                && object.contains_key(&name)
            {
                return Err(serde::de::Error::custom(
                    "repeated context accounting field",
                ));
            }
            object.insert(name, fields.next_value()?);
        }
        Ok(Value::Object(object))
    }
}

fn decode_context(bytes: &[u8]) -> Result<Value, RepositoryContextReadError> {
    // Keep syntax errors distinct from well-formed, non-object JSON.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        serde_json::from_slice::<Value>(bytes)
            .map_err(|_| RepositoryContextReadError::InvalidJson)?;
        return Err(RepositoryContextReadError::ExpectedObject);
    }
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let context = decoder
        .deserialize_map(ContextObject)
        .map_err(|_| RepositoryContextReadError::InvalidJson)?;
    decoder
        .end()
        .map_err(|_| RepositoryContextReadError::InvalidJson)?;
    Ok(context)
}

pub(super) fn read_repository_context_json(
    path: &Path,
) -> Result<Value, RepositoryContextReadError> {
    let file = std::fs::File::open(path)
        .map_err(|cause| RepositoryContextReadError::Read(path.to_owned(), cause))?;
    let mut bytes = Vec::new();
    file.take((MAX_REPOSITORY_CONTEXT_JSON_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|cause| RepositoryContextReadError::Read(path.to_owned(), cause))?;
    if bytes.len() > MAX_REPOSITORY_CONTEXT_JSON_BYTES {
        return Err(RepositoryContextReadError::FileTooLarge);
    }

    let context = decode_context(&bytes)?;
    // Test presence before shape: a second declared slot would otherwise
    // survive in the forwarded object without being included in the count.
    let context_entries = match (context.get("snippets"), context.get("modules")) {
        (Some(entries), None) | (None, Some(entries)) if entries.is_array() => entries,
        _ => return Err(RepositoryContextReadError::ExpectedEntries),
    };
    let Some(context_bytes) = context.get("bytes").and_then(Value::as_u64) else {
        return Err(RepositoryContextReadError::MissingByteCount);
    };
    if context_bytes > MAX_REPOSITORY_CONTEXT_BYTES as u64 {
        return Err(RepositoryContextReadError::ByteCountTooLarge);
    }
    let measured_bytes = serde_json::to_vec(context_entries)
        .map_err(|_| RepositoryContextReadError::EncodeEntries)?
        .len();
    if measured_bytes > MAX_REPOSITORY_CONTEXT_BYTES {
        return Err(RepositoryContextReadError::EntriesTooLarge);
    }
    if context_bytes != measured_bytes as u64 {
        return Err(RepositoryContextReadError::ByteCountMismatch);
    }
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::value::{Error, MapDeserializer};

    #[test]
    fn accounting_fields_are_single_assignment() {
        for name in ["snippets", "modules", "bytes"] {
            let fields = MapDeserializer::<_, Error>::new([(name, 1u8), (name, 2u8)].into_iter());
            assert!(ContextObject.visit_map(fields).is_err());
        }
    }

    #[test]
    fn ordinary_metadata_survives_the_object_boundary() {
        let value = serde_json::json!({
            "modules": [], "bytes": 2, "metadata": {"bytes": 12, "tags": ["local"]},
            "truncated": false, "optional": null
        });
        let formatted = format!("  {}  ", serde_json::to_string_pretty(&value).unwrap());
        assert_eq!(decode_context(formatted.as_bytes()).unwrap(), value);
        assert!(matches!(
            decode_context(b"[]"),
            Err(RepositoryContextReadError::ExpectedObject)
        ));
    }
}
