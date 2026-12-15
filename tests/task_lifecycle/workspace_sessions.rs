use super::*;

#[test]
fn explicit_workspace_session_uses_the_selected_root_without_changing_current_directory() {
    let _lock = test_support::lock_current_dir();
    let temporary = TempDir::new();
    let workspace = temporary.path().join("selected workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join("brief.txt"), "selected workspace contents").unwrap();
    let original_directory = std::env::current_dir().unwrap();
    assert_ne!(fs::canonicalize(&workspace).unwrap(), original_directory);

    let mut session = TaskSession::new_in_workspace(&workspace).unwrap();
    let (task_id, turn_id) = running_turn(&mut session);
    let contents = session.read_workspace_file(task_id, turn_id, Path::new("brief.txt"));

    assert_eq!(contents, Ok("selected workspace contents".to_owned()));
    assert_eq!(std::env::current_dir().unwrap(), original_directory);
}

#[test]
fn task_session_snapshot_is_empty_for_a_new_session() {
    let session = TaskSession::new();

    let snapshot = session.snapshot();

    assert_eq!(snapshot.id(), session.id());
    assert!(snapshot.tasks().is_empty());
    assert_eq!(snapshot, session.snapshot());
}

#[test]
fn task_session_snapshot_tracks_ids_states_and_independent_sequence_high_waters() {
    let mut session = TaskSession::new();
    let first_task = session.create_task("first task");
    let first_task_id = first_task.id();
    let first_turn_id = first_task.create_turn().unwrap();
    first_task.transition(TaskState::Running).unwrap();
    first_task
        .transition_turn(first_turn_id, TurnState::Running)
        .unwrap();
    let second_turn_id = first_task.create_turn().unwrap();
    first_task
        .transition_turn(second_turn_id, TurnState::Running)
        .unwrap();
    session
        .cancel_turn_with_activity(
            first_task_id,
            first_turn_id,
            &[
                TurnActivitySummary::FileCreated { bytes_written: 4 },
                TurnActivitySummary::DirectoryCreated,
            ],
        )
        .unwrap();

    let second_task = session.create_task("second task");
    let second_task_id = second_task.id();
    let pending_turn_id = second_task.create_turn().unwrap();
    let empty_task_id = session.create_task("task without turns").id();

    let first_history = session.get_task(first_task_id).unwrap().history().to_vec();
    let first_activity = session
        .get_task(first_task_id)
        .unwrap()
        .activity_history()
        .to_vec();
    let snapshot = session.snapshot();

    assert_eq!(snapshot.id(), session.id());
    assert_eq!(snapshot.tasks().len(), 3);
    let first = &snapshot.tasks()[0];
    assert_eq!(first.id(), first_task_id);
    assert_eq!(first.state(), TaskState::Cancelled);
    assert_eq!(first.lifecycle_sequence_high_water(), 8);
    assert_eq!(first.activity_sequence_high_water(), 2);
    assert_eq!(first.turns().len(), 2);
    assert_eq!(first.turns()[0].id(), first_turn_id);
    assert_eq!(first.turns()[0].state(), TurnState::Cancelled);
    assert_eq!(first.turns()[1].id(), second_turn_id);
    assert_eq!(first.turns()[1].state(), TurnState::Cancelled);

    let second = &snapshot.tasks()[1];
    assert_eq!(second.id(), second_task_id);
    assert_eq!(second.state(), TaskState::Pending);
    assert_eq!(second.lifecycle_sequence_high_water(), 1);
    assert_eq!(second.activity_sequence_high_water(), 0);
    assert_eq!(second.turns().len(), 1);
    assert_eq!(second.turns()[0].id(), pending_turn_id);
    assert_eq!(second.turns()[0].state(), TurnState::Pending);

    let empty = &snapshot.tasks()[2];
    assert_eq!(empty.id(), empty_task_id);
    assert_eq!(empty.lifecycle_sequence_high_water(), 0);
    assert_eq!(empty.activity_sequence_high_water(), 0);
    assert!(empty.turns().is_empty());

    assert_eq!(
        session.get_task(first_task_id).unwrap().history(),
        first_history
    );
    assert_eq!(
        session.get_task(first_task_id).unwrap().activity_history(),
        first_activity
    );
    assert_eq!(snapshot, session.snapshot());
}

#[test]
fn task_session_snapshot_omits_task_outcome_and_workspace_sentinels() {
    let temporary = TempDir::new();
    let workspace = temporary.path().join("workspace-path-secret-sentinel");
    fs::create_dir(&workspace).unwrap();
    fs::write(
        workspace.join("private.txt"),
        "workspace-content-secret-sentinel model-provider-secret-sentinel credential-secret-sentinel",
    )
    .unwrap();
    let mut session = TaskSession::new_in_workspace(&workspace).unwrap();
    let task_id = session
        .create_task("task-description-secret-sentinel prompt-secret-sentinel")
        .id();
    let task = session.get_task_mut(task_id).unwrap();
    task.transition(TaskState::Running).unwrap();
    let successful_turn_id = task.create_turn().unwrap();
    task.transition_turn(successful_turn_id, TurnState::Running)
        .unwrap();
    session
        .complete_turn(
            task_id,
            successful_turn_id,
            TurnOutcome::Success {
                result: "successful-outcome-secret-sentinel".to_owned(),
            },
        )
        .unwrap();
    session
        .get_task_mut(task_id)
        .unwrap()
        .transition(TaskState::Succeeded)
        .unwrap();

    let failed_task_id = session
        .create_task("another-task-description-secret-sentinel")
        .id();
    let failed_task = session.get_task_mut(failed_task_id).unwrap();
    failed_task.transition(TaskState::Running).unwrap();
    let failed_turn_id = failed_task.create_turn().unwrap();
    failed_task
        .transition_turn(failed_turn_id, TurnState::Running)
        .unwrap();
    session
        .complete_turn(
            failed_task_id,
            failed_turn_id,
            TurnOutcome::Failure {
                detail: "failure-outcome-secret-sentinel".to_owned(),
            },
        )
        .unwrap();
    session
        .get_task_mut(failed_task_id)
        .unwrap()
        .transition(TaskState::Failed)
        .unwrap();

    let snapshot = session.snapshot();
    let representation = format!("{snapshot:?}");
    for sentinel in [
        "task-description-secret-sentinel",
        "another-task-description-secret-sentinel",
        "prompt-secret-sentinel",
        "model-provider-secret-sentinel",
        "credential-secret-sentinel",
        "successful-outcome-secret-sentinel",
        "failure-outcome-secret-sentinel",
        "workspace-path-secret-sentinel",
        "workspace-content-secret-sentinel",
    ] {
        assert!(
            !representation.contains(sentinel),
            "snapshot exposed sensitive sentinel {sentinel}"
        );
    }
}

#[test]
fn explicit_workspace_session_keeps_its_root_for_bounded_turns_after_directory_changes() {
    let current_directory = CurrentDirGuard::hold();
    let temporary = TempDir::new();
    let workspace = temporary.path().join("selected workspace");
    let other_directory = temporary.path().join("other directory");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&other_directory).unwrap();
    let original_directory = std::env::current_dir().unwrap();
    let mut session = TaskSession::new_in_workspace(&workspace).unwrap();
    let (task_id, turn_id) = running_turn(&mut session);
    let mut actions = [
        WorkspaceAction::CreateFile {
            path: PathBuf::from("result.txt"),
            contents: "written to the selected workspace".to_owned(),
        },
        WorkspaceAction::Complete {
            result: "created result.txt".to_owned(),
        },
    ]
    .into_iter();
    let mut decisions =
        |_: &str, _: &[WorkspaceObservation]| actions.next().expect("two decisions are available");

    current_directory.set(&other_directory);
    let result = run_goal_turn_with_budget(
        &mut session,
        task_id,
        turn_id,
        "Create result.txt in the selected workspace",
        2,
        &mut decisions,
    )
    .unwrap();
    drop(current_directory);

    assert_eq!(result.stop_reason(), GoalTurnStopReason::Completed);
    assert_eq!(
        fs::read_to_string(workspace.join("result.txt")).unwrap(),
        "written to the selected workspace"
    );
    assert!(!other_directory.join("result.txt").exists());
    let _lock = test_support::lock_current_dir();
    assert_eq!(std::env::current_dir().unwrap(), original_directory);
}

#[test]
fn explicit_workspace_session_rejects_missing_and_non_directory_paths() {
    let temporary = TempDir::new();
    let missing = temporary.path().join("missing workspace");
    let file = temporary.path().join("workspace file");
    fs::write(&file, "not a directory").unwrap();

    let missing_error = TaskSession::new_in_workspace(&missing).unwrap_err();
    let file_error = TaskSession::new_in_workspace(&file).unwrap_err();

    assert!(missing_error.to_string().contains("workspace path"));
    assert!(file_error.to_string().contains("workspace path"));
    assert_eq!(
        missing_error.kind(),
        TaskSessionWorkspaceErrorKind::CaptureFailed
    );
    assert_eq!(
        file_error.kind(),
        TaskSessionWorkspaceErrorKind::CaptureFailed
    );
    assert!(!missing.exists());
    assert_eq!(fs::read_to_string(file).unwrap(), "not a directory");
}

#[cfg(windows)]
#[test]
fn unsupported_workspace_capture_has_a_typed_platform_error() {
    let _lock = test_support::lock_current_dir();
    let error = TaskSession::new_in_workspace(std::env::current_dir().unwrap()).unwrap_err();
    assert_eq!(
        error.kind(),
        TaskSessionWorkspaceErrorKind::PlatformUnavailable
    );
}

#[test]
fn default_session_keeps_capturing_the_current_directory_when_each_task_is_created() {
    let temporary = TempDir::new();
    fs::write(
        temporary.path().join("note.txt"),
        "default workspace contents",
    )
    .unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(temporary.path(), || running_turn(&mut session));

    let contents = session.read_workspace_file(task_id, turn_id, Path::new("note.txt"));

    assert_eq!(contents, Ok("default workspace contents".to_owned()));
}

#[test]
fn running_owned_turn_workspace_operations_stay_bound_after_chdir() {
    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    let other_directory = temp.path().join("other");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&other_directory).unwrap();
    fs::write(workspace.join("note.txt"), "task workspace").unwrap();
    fs::write(other_directory.join("note.txt"), "process workspace").unwrap();
    fs::write(other_directory.join("other.txt"), "other").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);

    let (read, entries, create) = with_current_dir(&other_directory, || {
        (
            session.read_workspace_file(task_id, turn_id, Path::new("note.txt")),
            session.list_workspace_directory(task_id, turn_id, Path::new(".")),
            session.create_workspace_file(task_id, turn_id, Path::new("created.txt"), "bound"),
        )
    });

    assert_eq!(read, Ok("task workspace".to_owned()));
    assert_eq!(entries, Ok(vec!["note.txt".into()]));
    assert_eq!(create, Ok(()));
    assert_eq!(
        fs::read_to_string(workspace.join("created.txt")).unwrap(),
        "bound"
    );
    assert!(!other_directory.join("created.txt").exists());
}

#[test]
fn tasks_created_in_different_directories_use_isolated_workspaces() {
    let temp = TempDir::new();
    let first_workspace = temp.path().join("first");
    let second_workspace = temp.path().join("second");
    let other_directory = temp.path().join("other");
    fs::create_dir(&first_workspace).unwrap();
    fs::create_dir(&second_workspace).unwrap();
    fs::create_dir(&other_directory).unwrap();
    fs::write(first_workspace.join("identity.txt"), "first").unwrap();
    fs::write(second_workspace.join("identity.txt"), "second").unwrap();
    fs::write(other_directory.join("identity.txt"), "other").unwrap();
    let mut session = TaskSession::new();
    let (first_task, first_turn) = running_turn_in(&mut session, &first_workspace);
    let (second_task, second_turn) = running_turn_in(&mut session, &second_workspace);

    let results = with_current_dir(&other_directory, || {
        (
            session.read_workspace_file(first_task, first_turn, Path::new("identity.txt")),
            session.read_workspace_file(second_task, second_turn, Path::new("identity.txt")),
            session.list_workspace_directory(first_task, first_turn, Path::new(".")),
            session.list_workspace_directory(second_task, second_turn, Path::new(".")),
            session.create_workspace_file(
                first_task,
                first_turn,
                Path::new("created.txt"),
                "first",
            ),
            session.create_workspace_file(
                second_task,
                second_turn,
                Path::new("created.txt"),
                "second",
            ),
        )
    });

    assert_eq!(results.0, Ok("first".to_owned()));
    assert_eq!(results.1, Ok("second".to_owned()));
    assert_eq!(results.2, Ok(vec!["identity.txt".into()]));
    assert_eq!(results.3, Ok(vec!["identity.txt".into()]));
    assert_eq!(results.4, Ok(()));
    assert_eq!(results.5, Ok(()));
    assert_eq!(
        fs::read_to_string(first_workspace.join("created.txt")).unwrap(),
        "first"
    );
    assert_eq!(
        fs::read_to_string(second_workspace.join("created.txt")).unwrap(),
        "second"
    );
    assert!(!other_directory.join("created.txt").exists());
}

#[test]
fn workspace_resolution_failures_leave_lifecycle_and_files_unchanged() {
    let temp = TempDir::new();
    let removed_workspace = temp.path().join("removed");
    fs::create_dir(&removed_workspace).unwrap();
    fs::write(temp.path().join("sentinel.txt"), "unchanged").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(&removed_workspace, || {
        fs::remove_dir(&removed_workspace).unwrap();
        running_turn(&mut session)
    });
    let before = lifecycle_snapshot(&session);

    let read = session.read_workspace_file(task_id, turn_id, Path::new("missing.txt"));
    assert!(read.unwrap_err().to_string().contains("task workspace"));
    assert_eq!(lifecycle_snapshot(&session), before);
    let list = session.list_workspace_directory(task_id, turn_id, Path::new("."));
    assert!(list.unwrap_err().to_string().contains("task workspace"));
    assert_eq!(lifecycle_snapshot(&session), before);
    let create = session.create_workspace_file(task_id, turn_id, Path::new("created.txt"), "text");
    assert!(create.unwrap_err().to_string().contains("task workspace"));
    assert_eq!(lifecycle_snapshot(&session), before);
    assert_eq!(
        fs::read_to_string(temp.path().join("sentinel.txt")).unwrap(),
        "unchanged"
    );
    assert!(!temp.path().join("created.txt").exists());
}
