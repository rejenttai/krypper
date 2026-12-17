//! Ordered, frontend-neutral input for one submitted turn.
//!
//! The owning host supplies thread and model/connection identity separately.
//! Attachment references are descriptions only, not permission to read or fetch.

use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InputPart<'a> {
    Text(&'a str),
    Image { url: &'a str },
    LocalImage { path: &'a Path },
}

/// Admission failure, before a task or provider request is started.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InputError {
    Empty,
    InvalidText,
    MultiplePartsUnsupported,
    UnsupportedImage,
    UnsupportedLocalImage,
    IncompatibleTextToolModel,
}

impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty | Self::InvalidText => "expected a bounded model goal",
            Self::MultiplePartsUnsupported => "this host accepts one text part per turn",
            Self::UnsupportedImage => "image inputs are not supported by this host",
            Self::UnsupportedLocalImage => "local image inputs are not supported by this host",
            Self::IncompatibleTextToolModel => {
                "catalog model does not support a text-and-tool session"
            }
        })
    }
}

impl std::error::Error for InputError {}

/// The current task driver can consume exactly one validated text goal.
/// Never drop siblings, concatenate distinct messages, or resolve an asset.
pub fn prepare_text_input<'a>(parts: &[InputPart<'a>]) -> Result<&'a str, InputError> {
    let text = match parts {
        [] => return Err(InputError::Empty),
        [InputPart::Text(text)] => *text,
        [InputPart::Image { .. }] => return Err(InputError::UnsupportedImage),
        [InputPart::LocalImage { .. }] => return Err(InputError::UnsupportedLocalImage),
        _ => return Err(InputError::MultiplePartsUnsupported),
    };
    if text.trim().is_empty() {
        return Err(InputError::Empty);
    }
    if text.len() > 4096
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err(InputError::InvalidText);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stays_exact_and_within_current_byte_and_control_bounds() {
        let text = "  สวัสดี\n\t`literal`  ";
        assert_eq!(prepare_text_input(&[InputPart::Text(text)]), Ok(text));
        assert_eq!(prepare_text_input(&[]), Err(InputError::Empty));
        assert_eq!(
            prepare_text_input(&[InputPart::Text(" \n")]),
            Err(InputError::Empty)
        );
        let bounded = "a".repeat(4096);
        assert_eq!(
            prepare_text_input(&[InputPart::Text(&bounded)]),
            Ok(bounded.as_str())
        );
        let over = format!("{bounded}ก");
        assert_eq!(
            prepare_text_input(&[InputPart::Text(&over)]),
            Err(InputError::InvalidText)
        );
        assert_eq!(
            prepare_text_input(&[InputPart::Text("a\rb")]),
            Err(InputError::InvalidText)
        );
    }

    #[test]
    fn all_non_executable_shapes_are_rejected_without_resolving_references() {
        let image = InputPart::Image { url: "not a URL" };
        let local = InputPart::LocalImage {
            path: Path::new("nonexistent-fixture.png"),
        };
        assert_eq!(
            prepare_text_input(&[image]),
            Err(InputError::UnsupportedImage)
        );
        assert_eq!(
            prepare_text_input(&[local]),
            Err(InputError::UnsupportedLocalImage)
        );
        for parts in [
            [InputPart::Text("first"), image],
            [local, InputPart::Text("second")],
            [InputPart::Text("first"), InputPart::Text("second")],
        ] {
            assert_eq!(
                prepare_text_input(&parts),
                Err(InputError::MultiplePartsUnsupported)
            );
        }
    }
}
