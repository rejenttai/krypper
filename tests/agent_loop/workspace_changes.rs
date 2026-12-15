use super::*;

#[test]
fn bounded_goal_turn_creates_a_file_with_metadata_and_ordered_observations() {
    let workspace = TempDir::new();
    fs::write(workspace.path().join("first.txt"), "first").unwrap();
    let contents = "created café 🔒";
    let bytes_written = contents.len();
    let goal = "Read a note, create a file, and finish";
    let mut session = TaskSession::new();
    let (task_id, turn_id) =
        with_current_dir(workspace.path(), || running_turn(&mut session, goal));
    let mut decision_inputs = Vec::new();
    let mut decisions = |received_goal: &str, observations: &[WorkspaceObservation]| {
        decision_inputs.push((received_goal.to_owned(), observations.to_vec()));
        match observations.len() {
            0 => WorkspaceAction::ReadFile {
                path: PathBuf::from("first.txt"),
            },
            1 => WorkspaceAction::CreateFile {
                path: PathBuf::from("created.txt"),
                contents: contents.to_owned(),
            },
            _ => WorkspaceAction::Complete {
                result: "file created".to_owned(),
            },
        }
    };

    let result =
        run_goal_turn_with_budget(&mut session, task_id, turn_id, goal, 3, &mut decisions).unwrap();

    assert_eq!(decision_inputs.len(), 3);
    assert!(decision_inputs
        .iter()
        .all(|(received_goal, _)| received_goal == goal));
    assert!(decision_inputs[0].1.is_empty());
    assert_eq!(decision_inputs[1].1, result.observations()[..1]);
    assert_eq!(decision_inputs[2].1, result.observations());
    assert_eq!(result.actions_taken(), 3);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::Completed);
    assert_eq!(
        result.observations(),
        &[
            WorkspaceObservation::FileRead {
                path: PathBuf::from("first.txt"),
                contents: "first".to_owned(),
            },
            WorkspaceObservation::FileCreated {
                path: PathBuf::from("created.txt"),
                bytes_written,
            },
        ]
    );
    assert_eq!(result.read_result(), "first");
    assert_eq!(
        fs::read_to_string(workspace.path().join("created.txt")).unwrap(),
        contents
    );

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Succeeded);
    assert_eq!(turn.outcome(), result.outcome());
    assert_eq!(
        turn.activity_history(),
        [
            TurnActivitySummary::FileRead { bytes_read: 5 },
            TurnActivitySummary::FileCreated { bytes_written },
            TurnActivitySummary::Completed,
        ]
    );
    assert!(!format!("{:?}", turn.activity_history()).contains(contents));
    assert_eq!(
        task.activity_history()
            .iter()
            .map(|event| event.summary())
            .collect::<Vec<_>>(),
        turn.activity_history()
    );
    assert_eq!(
        task.history().last().unwrap().transition(),
        TaskHistoryTransition::Turn {
            turn_id,
            previous_state: TurnState::Running,
            new_state: TurnState::Succeeded,
        }
    );
}

#[test]
fn bounded_goal_turn_creates_directory_then_uses_existing_file_action() {
    let workspace = TempDir::new();
    let directory = PathBuf::from("private directory");
    let contents = "private caller payload";
    let goal = "Create a workspace directory and file";
    let mut session = TaskSession::new();
    let (task_id, turn_id) =
        with_current_dir(workspace.path(), || running_turn(&mut session, goal));
    let mut decisions = [
        WorkspaceAction::CreateDirectory {
            path: directory.clone(),
        },
        WorkspaceAction::CreateFile {
            path: directory.join("note.txt"),
            contents: contents.to_owned(),
        },
        WorkspaceAction::Complete {
            result: "finished".to_owned(),
        },
    ]
    .into_iter();
    let mut decision_count = 0;
    let mut source = |_: &str, _: &[WorkspaceObservation]| {
        decision_count += 1;
        decisions.next().unwrap()
    };

    let result =
        run_goal_turn_with_budget(&mut session, task_id, turn_id, goal, 3, &mut source).unwrap();

    assert_eq!(decision_count, 3);
    assert_eq!(result.actions_taken(), 3);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::Completed);
    assert_eq!(
        result.observations(),
        [
            WorkspaceObservation::DirectoryCreated {
                path: directory.clone(),
            },
            WorkspaceObservation::FileCreated {
                path: directory.join("note.txt"),
                bytes_written: contents.len(),
            },
        ]
    );
    assert_eq!(
        fs::read_to_string(workspace.path().join(&directory).join("note.txt")).unwrap(),
        contents
    );

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Succeeded);
    assert_eq!(turn.outcome(), result.outcome());
    assert_eq!(
        turn.activity_history(),
        [
            TurnActivitySummary::DirectoryCreated,
            TurnActivitySummary::FileCreated {
                bytes_written: contents.len(),
            },
            TurnActivitySummary::Completed,
        ]
    );
    let retained = format!("{:?} {:?}", task.activity_history(), task.history());
    assert!(!retained.contains("private directory"));
    assert!(!retained.contains(contents));
}

#[test]
fn failed_directory_action_records_one_failure_and_stops_deciding() {
    let workspace = TempDir::new();
    let goal = "Reject a directory escape";
    let mut session = TaskSession::new();
    let (task_id, turn_id) =
        with_current_dir(workspace.path(), || running_turn(&mut session, goal));
    let mut decision_count = 0;
    let mut source = |_: &str, _: &[WorkspaceObservation]| {
        decision_count += 1;
        WorkspaceAction::CreateDirectory {
            path: PathBuf::from("../must-not-exist"),
        }
    };

    let result =
        run_goal_turn_with_budget(&mut session, task_id, turn_id, goal, 2, &mut source).unwrap();

    assert_eq!(decision_count, 1);
    assert_eq!(result.actions_taken(), 1);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::ActionFailed);
    assert!(matches!(
        result.outcome(),
        Some(TurnOutcome::Failure { detail })
            if detail.contains("path must stay inside the current directory")
    ));
    assert!(matches!(
        result.observations(),
        [WorkspaceObservation::DirectoryCreationFailed { path, .. }]
            if path == Path::new("../must-not-exist")
    ));
    assert!(!workspace
        .path()
        .parent()
        .unwrap()
        .join("must-not-exist")
        .exists());

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(turn.outcome(), result.outcome());
    assert_eq!(
        turn.activity_history(),
        [TurnActivitySummary::ActionFailed {
            action: TurnActivityAction::CreateDirectory,
        }]
    );
    assert_eq!(
        task.activity_history()[0].summary(),
        turn.activity_history()[0]
    );
    assert!(!format!("{:?}", task.activity_history()).contains("must-not-exist"));
}

#[test]
fn single_action_directory_failure_returns_failed_observation_and_outcome() {
    let workspace = TempDir::new();
    let goal = "Reject a directory with a missing parent";
    let mut session = TaskSession::new();
    let (task_id, turn_id) =
        with_current_dir(workspace.path(), || running_turn(&mut session, goal));
    let mut decision_count = 0;
    let mut decisions = |_: &str| {
        decision_count += 1;
        WorkspaceAction::CreateDirectory {
            path: PathBuf::from("missing-parent/private-directory"),
        }
    };

    let result = with_current_dir(workspace.path(), || {
        run_goal_turn(&mut session, task_id, turn_id, goal, &mut decisions)
    });

    assert!(
        result.is_ok(),
        "expected a failed turn result, got {result:?}"
    );
    let result = result.unwrap();
    assert_eq!(decision_count, 1);
    assert_eq!(result.actions_taken(), 1);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::ActionFailed);
    let [WorkspaceObservation::DirectoryCreationFailed { path, error }] = result.observations()
    else {
        panic!("expected one failed directory observation");
    };
    assert_eq!(path, Path::new("missing-parent/private-directory"));
    let Some(TurnOutcome::Failure { detail }) = result.outcome() else {
        panic!("expected a failed turn outcome");
    };
    assert_eq!(detail, &error.to_string());
    assert!(!workspace
        .path()
        .join("missing-parent/private-directory")
        .exists());

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(turn.outcome(), result.outcome());
    assert_eq!(
        turn.activity_history(),
        [TurnActivitySummary::ActionFailed {
            action: TurnActivityAction::CreateDirectory,
        }]
    );
    assert!(!format!("{:?}", task.activity_history()).contains("private-directory"));
    assert!(!format!("{:?}", task.history()).contains("missing-parent"));
}

#[test]
fn bounded_goal_turn_replaces_unique_text_and_retains_only_metadata() {
    let workspace = TempDir::new();
    let match_text = "PRIVATE_MATCH_71";
    let replacement_text = "PRIVATE_REPLACEMENT_83";
    fs::write(
        workspace.path().join("note.txt"),
        format!("before {match_text} after"),
    )
    .unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(workspace.path(), || {
        running_turn(&mut session, "Replace one exact phrase")
    });
    let mut decisions_called = 0;
    let mut decisions = |_goal: &str, observations: &[WorkspaceObservation]| {
        decisions_called += 1;
        if observations.is_empty() {
            WorkspaceAction::ReplaceText {
                path: PathBuf::from("note.txt"),
                match_text: match_text.to_owned(),
                replacement_text: replacement_text.to_owned(),
            }
        } else {
            WorkspaceAction::Complete {
                result: "replacement finished".to_owned(),
            }
        }
    };

    let result = run_goal_turn_with_budget(
        &mut session,
        task_id,
        turn_id,
        "Replace one exact phrase",
        3,
        &mut decisions,
    )
    .unwrap();

    assert_eq!(decisions_called, 2);
    assert_eq!(result.actions_taken(), 2);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::Completed);
    assert_eq!(
        fs::read_to_string(workspace.path().join("note.txt")).unwrap(),
        format!("before {replacement_text} after")
    );
    assert_eq!(
        result.observations(),
        &[WorkspaceObservation::TextReplaced {
            path: PathBuf::from("note.txt"),
            bytes_written: format!("before {replacement_text} after").len(),
        }]
    );
    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    let activity = [
        TurnActivitySummary::TextReplaced {
            bytes_written: format!("before {replacement_text} after").len(),
        },
        TurnActivitySummary::Completed,
    ];
    assert_eq!(turn.activity_history(), activity);
    assert_eq!(
        task.activity_history()
            .iter()
            .map(|event| event.summary())
            .collect::<Vec<_>>(),
        activity
    );
    let retained = format!(
        "{:?} {:?} {:?}",
        result.observations(),
        result.outcome(),
        turn.activity_history()
    );
    assert!(!retained.contains(match_text));
    assert!(!retained.contains(replacement_text));
}

#[test]
fn failed_replacement_consumes_one_action_records_metadata_and_stops_decisions() {
    let workspace = TempDir::new();
    let match_text = "PRIVATE_MATCH_92";
    let replacement_text = "PRIVATE_REPLACEMENT_47";
    fs::write(
        workspace.path().join("note.txt"),
        format!("{match_text} {match_text}"),
    )
    .unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(workspace.path(), || {
        running_turn(&mut session, "Reject an ambiguous replacement")
    });
    let mut decisions_called = 0;
    let mut decisions = |_goal: &str, _observations: &[WorkspaceObservation]| {
        decisions_called += 1;
        WorkspaceAction::ReplaceText {
            path: PathBuf::from("note.txt"),
            match_text: match_text.to_owned(),
            replacement_text: replacement_text.to_owned(),
        }
    };

    let result = run_goal_turn_with_budget(
        &mut session,
        task_id,
        turn_id,
        "Reject an ambiguous replacement",
        3,
        &mut decisions,
    )
    .unwrap();

    assert_eq!(decisions_called, 1);
    assert_eq!(result.actions_taken(), 1);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::ActionFailed);
    assert!(matches!(
        result.observations(),
        [WorkspaceObservation::TextReplacementFailed {
            path,
            error: GoalTurnError::WorkspaceReplace(
                rejentt::task_lifecycle::WorkspaceReplaceError::File { message }
            ),
        }] if path == &PathBuf::from("note.txt")
            && message.contains("match text is ambiguous")
    ));
    let retained = format!(
        "{:?} {:?} {:?}",
        result.observations(),
        result.outcome(),
        session.get_task(task_id).unwrap().activity_history()
    );
    assert!(!retained.contains(match_text));
    assert!(!retained.contains(replacement_text));
    assert_eq!(
        fs::read_to_string(workspace.path().join("note.txt")).unwrap(),
        format!("{match_text} {match_text}")
    );
    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(
        turn.activity_history(),
        [TurnActivitySummary::ActionFailed {
            action: TurnActivityAction::ReplaceText,
        }]
    );
    assert_eq!(
        task.activity_history()[0].summary(),
        turn.activity_history()[0]
    );
}

#[test]
fn bounded_goal_turn_creation_counts_toward_action_budget() {
    let workspace = TempDir::new();
    let contents = "private file text";
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(workspace.path(), || {
        running_turn(&mut session, "Create one file within the budget")
    });
    let mut decisions = 0;
    let mut decision_source = |_goal: &str, _observations: &[WorkspaceObservation]| {
        decisions += 1;
        WorkspaceAction::CreateFile {
            path: PathBuf::from("created.txt"),
            contents: contents.to_owned(),
        }
    };

    let result = run_goal_turn_with_budget(
        &mut session,
        task_id,
        turn_id,
        "Create one file within the budget",
        1,
        &mut decision_source,
    )
    .unwrap();

    assert_eq!(decisions, 1);
    assert_eq!(result.actions_taken(), 1);
    assert_eq!(
        result.stop_reason(),
        GoalTurnStopReason::ActionBudgetExhausted
    );
    assert_eq!(
        result.observations(),
        &[WorkspaceObservation::FileCreated {
            path: PathBuf::from("created.txt"),
            bytes_written: contents.len(),
        }]
    );
    assert_eq!(
        result.outcome(),
        Some(&TurnOutcome::Failure {
            detail: "action budget exhausted after 1 actions".to_owned(),
        })
    );
    assert_eq!(
        fs::read_to_string(workspace.path().join("created.txt")).unwrap(),
        contents
    );
    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(turn.outcome(), result.outcome());
    assert_eq!(
        turn.activity_history(),
        [
            TurnActivitySummary::FileCreated {
                bytes_written: contents.len(),
            },
            TurnActivitySummary::BudgetExhausted { actions: 1 },
        ]
    );
    assert!(!format!("{:?}", turn.activity_history()).contains(contents));
    assert_eq!(
        task.activity_history()
            .iter()
            .map(|event| event.summary())
            .collect::<Vec<_>>(),
        turn.activity_history()
    );
    assert_eq!(
        task.history().last().unwrap().transition(),
        TaskHistoryTransition::Turn {
            turn_id,
            previous_state: TurnState::Running,
            new_state: TurnState::Failed,
        }
    );
}

#[test]
fn bounded_goal_turn_rejects_unsafe_file_creation_and_records_failure() {
    let root = TempDir::new();
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let outside_file = root.path().join("outside.txt");
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(&workspace, || {
        running_turn(&mut session, "Create a safe file")
    });
    let mut decisions =
        |_goal: &str, _observations: &[WorkspaceObservation]| WorkspaceAction::CreateFile {
            path: PathBuf::from("../outside.txt"),
            contents: "must not be written".to_owned(),
        };

    let result = run_goal_turn_with_budget(
        &mut session,
        task_id,
        turn_id,
        "Create a safe file",
        2,
        &mut decisions,
    )
    .unwrap();

    assert_eq!(result.actions_taken(), 1);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::ActionFailed);
    assert!(matches!(
        result.observations(),
        [WorkspaceObservation::FileCreationFailed {
            path,
            error: rejentt::agent_loop::GoalTurnError::WorkspaceWrite(
                WorkspaceWriteError::File { message }
            ),
        }] if path == &PathBuf::from("../outside.txt")
            && message.contains("path must stay inside the current directory")
    ));
    assert!(!format!("{:?}", result.observations()).contains("must not be written"));
    assert!(!outside_file.exists());

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(turn.outcome(), result.outcome());
    assert!(matches!(
        result.outcome(),
        Some(TurnOutcome::Failure { detail })
            if detail.contains("path must stay inside the current directory")
    ));
    assert_eq!(
        turn.activity_history(),
        [TurnActivitySummary::ActionFailed {
            action: TurnActivityAction::CreateFile,
        }]
    );
    assert_eq!(
        task.activity_history()[0].summary(),
        turn.activity_history()[0]
    );
    assert_eq!(
        task.history().last().unwrap().transition(),
        TaskHistoryTransition::Turn {
            turn_id,
            previous_state: TurnState::Running,
            new_state: TurnState::Failed,
        }
    );
}

#[test]
fn bounded_goal_turn_does_not_overwrite_an_existing_file() {
    let workspace = TempDir::new();
    let path = workspace.path().join("existing.txt");
    fs::write(&path, "original").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(workspace.path(), || {
        running_turn(&mut session, "Do not overwrite the existing file")
    });
    let mut decisions =
        |_goal: &str, _observations: &[WorkspaceObservation]| WorkspaceAction::CreateFile {
            path: PathBuf::from("existing.txt"),
            contents: "replacement".to_owned(),
        };

    let result = run_goal_turn_with_budget(
        &mut session,
        task_id,
        turn_id,
        "Do not overwrite the existing file",
        2,
        &mut decisions,
    )
    .unwrap();

    assert_eq!(result.actions_taken(), 1);
    assert_eq!(result.stop_reason(), GoalTurnStopReason::ActionFailed);
    assert!(matches!(
        result.observations(),
        [WorkspaceObservation::FileCreationFailed {
            path,
            error: rejentt::agent_loop::GoalTurnError::WorkspaceWrite(
                WorkspaceWriteError::File { message }
            ),
        }] if path == &PathBuf::from("existing.txt") && message.contains("already exists")
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), "original");
    let turn = session
        .get_task(task_id)
        .unwrap()
        .get_turn(turn_id)
        .unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(turn.outcome(), result.outcome());
}
