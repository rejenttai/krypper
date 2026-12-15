//! Validates, reads and scans bounded module-map source candidates.

use super::super::context::{is_oversized_error, revision_of, RepositoryContextError};
use super::lexical::{outer_attribute_prefix, top_level_module_lines};
use super::{
    RepositoryModuleEntry, MAX_REPOSITORY_MAP_FILES, MAX_REPOSITORY_MAP_SOURCE_BYTES, QUERY,
};
use crate::task_lifecycle::WorkspaceSearchLocation;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const RUST_RESERVED_KEYWORDS: [&str; 49] = [
    "abstract", "as", "become", "box", "break", "const", "continue", "crate", "do", "else", "enum",
    "extern", "false", "final", "fn", "for", "if", "impl", "in", "let", "loop", "macro", "match",
    "mod", "move", "mut", "override", "priv", "pub", "ref", "return", "Self", "self", "static",
    "struct", "super", "trait", "true", "try", "type", "typeof", "union", "unsafe", "unsized",
    "use", "virtual", "where", "while", "yield",
];

#[derive(Default)]
pub(super) struct SourceScan {
    pub(super) entries: Vec<RepositoryModuleEntry>,
    pub(super) files_examined: usize,
    pub(super) source_bytes_read: usize,
    pub(super) stale_skipped: usize,
    pub(super) oversized_skipped: usize,
    pub(super) truncated: bool,
}

pub(super) fn collect_sources<F>(
    locations: Vec<WorkspaceSearchLocation>,
    mut read: F,
) -> Result<SourceScan, RepositoryContextError>
where
    F: FnMut(&Path) -> Result<String, RepositoryContextError>,
{
    let mut scan = SourceScan::default();
    let mut locations_by_path = BTreeMap::<PathBuf, (String, Vec<usize>)>::new();
    for location in locations {
        if location.path.is_absolute()
            || location.path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
            || location
                .path
                .extension()
                .and_then(|extension| extension.to_str())
                != Some("rs")
        {
            scan.stale_skipped += 1;
            continue;
        }
        match locations_by_path.entry(location.path) {
            Entry::Vacant(entry) => {
                let Some(display_path) = entry.key().to_str().map(str::to_owned) else {
                    scan.stale_skipped += 1;
                    continue;
                };
                entry.insert((display_path, vec![location.line]));
            }
            Entry::Occupied(mut entry) => entry.get_mut().1.push(location.line),
        }
    }
    // Preserve native order unless the file cap would omit some sources.
    // Above the cap, try conventional root names first, then shallower other
    // paths that may declare child modules. Keep native order among ties.
    let mut sources: Vec<_> = locations_by_path.into_iter().collect();
    if sources.len() > MAX_REPOSITORY_MAP_FILES {
        scan.truncated = true;
        sources.sort_by_cached_key(|(path, _)| {
            if matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some("lib.rs" | "main.rs")
            ) {
                (false, 0)
            } else {
                (true, path.components().count())
            }
        });
    }
    let mut source_bytes = 0_usize;
    for (path, (display_path, matched_lines)) in sources.into_iter().take(MAX_REPOSITORY_MAP_FILES)
    {
        scan.files_examined += 1;
        let contents = match read(&path) {
            Ok(contents) => contents,
            Err(RepositoryContextError::TaskUnavailable) => {
                return Err(RepositoryContextError::TaskUnavailable);
            }
            Err(RepositoryContextError::SearchFailed(message)) if is_oversized_error(&message) => {
                scan.oversized_skipped += 1;
                scan.truncated = true;
                continue;
            }
            Err(_) => {
                scan.stale_skipped += 1;
                continue;
            }
        };
        let bytes_after_read = source_bytes.saturating_add(contents.len());
        scan.source_bytes_read = bytes_after_read;
        if bytes_after_read > MAX_REPOSITORY_MAP_SOURCE_BYTES {
            scan.truncated = true;
            break;
        }
        source_bytes = bytes_after_read;

        let lines = top_level_module_lines(&contents);
        let current_matches = matched_lines
            .into_iter()
            .filter(|line| {
                line.checked_sub(1)
                    .and_then(|index| lines.get(index))
                    .is_some_and(|contents| contents.contains(QUERY))
            })
            .collect::<BTreeSet<_>>();
        if current_matches.is_empty() {
            scan.stale_skipped += 1;
            continue;
        }

        let revision = revision_of(&contents);
        let mut custom_path_attribute = false;
        let mut attribute_depth = 0_usize;
        let mut attribute = String::new();
        for (index, line) in lines.iter().enumerate() {
            let line_number = index + 1;
            let mut rest = line.trim_start();
            if rest.is_empty() || rest.starts_with("//") {
                continue;
            }
            while !rest.is_empty() && (attribute_depth > 0 || rest.starts_with("#[")) {
                let (end, remaining) = outer_attribute_prefix(rest, attribute_depth);
                attribute.push_str(&rest[..end]);
                attribute.push(' ');
                attribute_depth = remaining;
                if attribute_depth == 0 {
                    custom_path_attribute |= attribute_may_override_module_path(&attribute);
                    attribute.clear();
                }
                rest = rest[end..].trim_start();
            }
            if rest.is_empty() {
                continue;
            }
            if let Some(name) = parse_module_declaration(rest) {
                if current_matches.contains(&line_number) {
                    scan.entries.push(RepositoryModuleEntry {
                        name: name.clone(),
                        declared_in: display_path.clone(),
                        line: line_number,
                        revision: revision.clone(),
                        conventional_path_candidates: if custom_path_attribute {
                            None
                        } else {
                            Some(conventional_module_paths(&path, &name))
                        },
                    });
                }
                custom_path_attribute = false;
                continue;
            }
            custom_path_attribute = false;
        }
    }

    Ok(scan)
}

fn parse_module_declaration(line: &str) -> Option<String> {
    let mut declaration = line.trim();
    declaration = declaration
        .split_once("//")
        .map_or(declaration, |(head, _)| head)
        .trim();
    if let Some(rest) = declaration
        .strip_prefix("pub")
        .filter(|rest| rest.starts_with([' ', '\t', '(']))
    {
        let rest = rest.trim_start_matches([' ', '\t']);
        declaration = if let Some(rest) = rest.strip_prefix('(') {
            let (scope, after_scope) = rest.split_once(')')?;
            let scope = scope.trim();
            // Recognize the scope shape, without resolving paths or editions.
            let explicit_path = scope.strip_prefix("in").is_some_and(|path| {
                (path.starts_with(char::is_whitespace) || path.starts_with("::"))
                    && !path.trim().is_empty()
            });
            if !matches!(scope, "crate" | "self" | "super") && !explicit_path {
                return None;
            }
            after_scope.trim_start()
        } else {
            rest
        };
    }
    let (name, trailing) = declaration.strip_prefix("mod ")?.split_once(';')?;
    if !trailing.trim().is_empty() {
        return None;
    }
    let name = name.trim();
    let raw_identifier = name.strip_prefix("r#");
    let identifier = raw_identifier.unwrap_or(name);
    if matches!(identifier, "_" | "crate" | "self" | "Self" | "super")
        || (raw_identifier.is_none() && RUST_RESERVED_KEYWORDS.contains(&identifier))
    {
        return None;
    }
    let mut characters = identifier.chars();
    let first = characters.next()?;
    if !(first == '_' || first.is_ascii_alphabetic())
        || !characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(identifier.to_owned())
}

// Examine masked attribute tokens only; never parse a path string or evaluate a cfg.
fn attribute_may_override_module_path(attribute: &str) -> bool {
    let identifier = |c: char| c.is_alphanumeric() || c == '_';
    let attribute = attribute
        .strip_prefix("#[")
        .unwrap_or_default()
        .trim_start();
    let kind = attribute.split(|c: char| !identifier(c)).next();
    match kind {
        Some("path") => true,
        Some("cfg_attr") => attribute.match_indices("path").any(|(offset, name)| {
            !attribute[..offset]
                .chars()
                .next_back()
                .is_some_and(identifier)
                && attribute[offset + name.len()..]
                    .trim_start()
                    .starts_with('=')
        }),
        _ => false,
    }
}

fn conventional_module_paths(declared_in: &Path, name: &str) -> Vec<String> {
    let parent = declared_in.parent().unwrap_or_else(|| Path::new("."));
    let file_name = declared_in.file_name().and_then(|name| name.to_str());
    let base = if matches!(file_name, Some("lib.rs" | "main.rs" | "mod.rs")) {
        parent.to_path_buf()
    } else {
        parent.join(declared_in.file_stem().unwrap_or_default())
    };
    [
        base.join(format!("{name}.rs")),
        base.join(name).join("mod.rs"),
    ]
    .into_iter()
    .filter_map(|path| path.into_os_string().into_string().ok())
    .collect()
}
