use super::help::{
    contains_help_before_terminator, starts_with_option, unrecognized_arguments, usage_error,
    write_context_help,
};
use crate::harness::context::{collect_repository_context, MAX_REPOSITORY_CONTEXT_BYTES};
use crate::harness::repository_map::collect_repository_module_map;
use crate::task_lifecycle::{TaskSession, TaskState, TurnState};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;

// An allowlist rather than a filtered copy of the full context. Entry bytes
// describe the advisory JSON array, not a prompt or a model token window.
#[derive(serde::Serialize)]
struct ContextSummary {
    kind: &'static str,
    entries: usize,
    entry_bytes: usize,
    entry_byte_limit: usize,
    stale_skipped: usize,
    oversized_skipped: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    neutralized_lines: Option<usize>,
    model_window_occupancy: &'static str,
}

pub(super) fn run(
    arguments: &[OsString],
    output: &mut dyn Write,
    error: &mut dyn Write,
) -> io::Result<i32> {
    if contains_help_before_terminator(arguments) {
        write_context_help(output)?;
        return Ok(0);
    }

    // Detect summary before parsing: ordinary diagnostics may include a path
    // or the rest of an unrecognized command line, even before the flag.
    let mut options = arguments.iter();
    let mut summarize = false;
    while let Some(option) = options.next() {
        if option == "--" {
            break;
        }
        if option == "--goal" || option == "--workspace" {
            // Values are literal, even if they look like a switch.
            options.next();
        } else if option == "--summary" {
            summarize = true;
            break;
        }
    }
    if summarize {
        return match collect(arguments, output, &mut io::sink()) {
            Ok(0) => Ok(0),
            Ok(_) => usage_error(
                error,
                Some("context"),
                "cannot summarize repository context",
            ),
            Err(_) => Err(io::Error::other(
                "cannot produce repository context summary",
            )),
        };
    }
    collect(arguments, output, error)
}

fn collect(
    arguments: &[OsString],
    output: &mut dyn Write,
    error: &mut dyn Write,
) -> io::Result<i32> {
    let mut summary = false;
    let mut goal = None;
    let mut workspace = None;
    let mut repository_map = false;
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].to_string_lossy();
        match argument.as_ref() {
            "--" => {
                index += 1;
                break;
            }
            "--goal" | "--workspace" => {
                let Some(value) = arguments.get(index + 1) else {
                    return usage_error(
                        error,
                        Some("context"),
                        &format!("the following argument is required: {argument}"),
                    );
                };
                let value = value.to_string_lossy().into_owned();
                if argument == "--goal" {
                    if goal.replace(value).is_some() {
                        return usage_error(
                            error,
                            Some("context"),
                            "--goal may be provided only once",
                        );
                    }
                } else if workspace.replace(PathBuf::from(value)).is_some() {
                    return usage_error(
                        error,
                        Some("context"),
                        "--workspace may be provided only once",
                    );
                }
                index += 2;
            }
            "--summary" => {
                if std::mem::replace(&mut summary, true) {
                    return usage_error(
                        error,
                        Some("context"),
                        "--summary may be provided only once",
                    );
                }
                index += 1;
            }
            "--repository-map" => {
                if std::mem::replace(&mut repository_map, true) {
                    return usage_error(
                        error,
                        Some("context"),
                        "--repository-map may be provided only once",
                    );
                }
                index += 1;
            }
            _ if starts_with_option(&arguments[index]) => {
                return usage_error(
                    error,
                    Some("context"),
                    &unrecognized_arguments(arguments, index),
                );
            }
            _ => {
                return usage_error(
                    error,
                    Some("context"),
                    &unrecognized_arguments(arguments, index),
                );
            }
        }
    }
    if index < arguments.len() {
        return usage_error(
            error,
            Some("context"),
            &unrecognized_arguments(arguments, index),
        );
    }
    let Some(goal) = goal else {
        return usage_error(
            error,
            Some("context"),
            "the following argument is required: --goal",
        );
    };

    let mut session = match workspace {
        Some(path) => match TaskSession::new_in_workspace(&path) {
            Ok(session) => session,
            Err(cause) => {
                return usage_error(
                    error,
                    Some("context"),
                    &format!("invalid workspace path '{}': {cause}", path.display()),
                );
            }
        },
        None => TaskSession::new(),
    };
    let task_id = session.create_task(goal.clone()).id();
    let turn_id = {
        let task = session
            .get_task_mut(task_id)
            .ok_or_else(|| io::Error::other("task was not found in its session"))?;
        task.transition(TaskState::Running)
            .map_err(io::Error::other)?;
        let turn_id = task.create_turn().map_err(io::Error::other)?;
        task.transition_turn(turn_id, TurnState::Running)
            .map_err(io::Error::other)?;
        turn_id
    };

    let encoded = if repository_map {
        let context = match collect_repository_module_map(&session, task_id, turn_id, &goal) {
            Ok(context) => context,
            Err(cause) => return usage_error(error, Some("context"), &cause.to_string()),
        };
        if summary {
            serde_json::to_string_pretty(&ContextSummary {
                kind: "module_map",
                entries: context.modules.len(),
                entry_bytes: context.bytes,
                entry_byte_limit: MAX_REPOSITORY_CONTEXT_BYTES,
                stale_skipped: context.stale_skipped,
                oversized_skipped: context.oversized_skipped,
                truncated: context.truncated,
                neutralized_lines: None,
                model_window_occupancy: "unknown",
            })
        } else {
            serde_json::to_string_pretty(&context)
        }
    } else {
        let context = match collect_repository_context(&session, task_id, turn_id, &goal) {
            Ok(context) => context,
            Err(cause) => return usage_error(error, Some("context"), &cause.to_string()),
        };
        if summary {
            serde_json::to_string_pretty(&ContextSummary {
                kind: "bounded_search",
                entries: context.snippets.len(),
                entry_bytes: context.bytes,
                entry_byte_limit: MAX_REPOSITORY_CONTEXT_BYTES,
                stale_skipped: context.stale_skipped,
                oversized_skipped: context.oversized_skipped,
                truncated: context.truncated,
                neutralized_lines: Some(context.neutralized_lines),
                model_window_occupancy: "unknown",
            })
        } else {
            serde_json::to_string_pretty(&context)
        }
    }
    .map_err(|cause| io::Error::other(format!("encode repository context: {cause}")))?;
    writeln!(output, "{encoded}")?;
    Ok(0)
}
