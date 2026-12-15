use super::*;

#[test]
fn running_owned_turn_creates_directories_for_existing_file_actions() {
    let temp = TempDir::new();
    fs::create_dir(temp.path().join("existing-parent")).unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());

    session
        .create_workspace_directory(task_id, turn_id, Path::new("root-child"))
        .unwrap();
    session
        .create_workspace_directory(task_id, turn_id, Path::new("existing-parent/nested-child"))
        .unwrap();
    session
        .create_workspace_file(
            task_id,
            turn_id,
            Path::new("existing-parent/nested-child/note.txt"),
            "file action still works",
        )
        .unwrap();

    assert!(temp.path().join("root-child").is_dir());
    assert!(temp.path().join("existing-parent/nested-child").is_dir());
    assert_eq!(
        fs::read_to_string(temp.path().join("existing-parent/nested-child/note.txt")).unwrap(),
        "file action still works"
    );
    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert!(task.activity_history().is_empty());
    assert!(turn.activity_history().is_empty());
}

#[test]
#[cfg(unix)]
fn running_owned_turn_directory_creation_rejects_unsafe_or_existing_targets() {
    use std::os::unix::fs::symlink;

    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(workspace.join("file-parent"), "not a directory").unwrap();
    fs::write(workspace.join("existing-file"), "preserve this file").unwrap();
    fs::create_dir(workspace.join("existing-directory")).unwrap();
    symlink(&outside, workspace.join("linked-parent")).unwrap();
    symlink(&outside, workspace.join("linked-target")).unwrap();

    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);
    let absolute_target = temp.path().join("absolute-target");
    let paths = [
        PathBuf::from("../outside/escaped"),
        absolute_target.clone(),
        PathBuf::from("missing-parent/child"),
        PathBuf::from("file-parent/child"),
        PathBuf::from("linked-parent/child"),
        PathBuf::from("linked-target"),
        PathBuf::from("existing-file"),
        PathBuf::from("existing-directory"),
    ];

    for path in &paths {
        let result = session.create_workspace_directory(task_id, turn_id, path);
        assert!(result.is_err(), "accepted unsafe directory target {path:?}");
    }

    assert!(!outside.join("escaped").exists());
    assert!(!outside.join("child").exists());
    assert!(!absolute_target.exists());
    assert!(!workspace.join("missing-parent").exists());
    assert_eq!(
        fs::read_to_string(workspace.join("existing-file")).unwrap(),
        "preserve this file"
    );
}

#[test]
fn running_owned_turn_creates_a_workspace_file_without_changing_lifecycle_history() {
    let temp = TempDir::new();
    fs::create_dir(temp.path().join("notes")).unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let before = lifecycle_snapshot(&session);

    let result = with_current_dir(temp.path(), || {
        session.create_workspace_file(task_id, turn_id, Path::new("notes/context.txt"), "résumé")
    });

    assert_eq!(result, Ok(()));
    assert_eq!(
        fs::read_to_string(temp.path().join("notes/context.txt")).unwrap(),
        "résumé"
    );
    assert_eq!(lifecycle_snapshot(&session), before);
}

#[test]
fn running_owned_turn_replaces_one_exact_workspace_match_without_history_changes() {
    let temp = TempDir::new();
    fs::write(temp.path().join("note.txt"), "before exact match after").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let before = lifecycle_snapshot(&session);

    let result = session.replace_workspace_text(
        task_id,
        turn_id,
        Path::new("note.txt"),
        "exact match",
        "new text",
    );

    assert_eq!(result, Ok("before new text after".len()));
    assert_eq!(
        fs::read_to_string(temp.path().join("note.txt")).unwrap(),
        "before new text after"
    );
    assert_eq!(lifecycle_snapshot(&session), before);
}

#[test]
fn failed_workspace_text_replacements_preserve_the_file_and_lifecycle_history() {
    let temp = TempDir::new();
    let replacement_text = "PRIVATE_REPLACEMENT_83";
    fs::write(temp.path().join("note.txt"), "aaaa").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let before = lifecycle_snapshot(&session);

    for (match_text, expected_error) in [
        ("missing", "match text was not found"),
        ("aa", "match text is ambiguous"),
    ] {
        let error = session
            .replace_workspace_text(
                task_id,
                turn_id,
                Path::new("note.txt"),
                match_text,
                replacement_text,
            )
            .unwrap_err();
        assert!(matches!(error, WorkspaceReplaceError::File { .. }));
        assert!(error.to_string().contains(expected_error));
        assert!(!error.to_string().contains(match_text));
        assert!(!error.to_string().contains(replacement_text));
        assert_eq!(
            fs::read_to_string(temp.path().join("note.txt")).unwrap(),
            "aaaa"
        );
        assert_eq!(lifecycle_snapshot(&session), before);
    }
}

#[test]
fn workspace_text_replacement_requires_a_task_owned_running_turn() {
    let temp = TempDir::new();
    fs::write(temp.path().join("note.txt"), "original").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let (foreign_task_id, foreign_turn_id) = with_current_dir(temp.path(), || {
        let task = session.create_task("Foreign task");
        task.transition(TaskState::Running).unwrap();
        let task_id = task.id();
        let turn_id = task.create_turn().unwrap();
        task.transition_turn(turn_id, TurnState::Running).unwrap();
        (task_id, turn_id)
    });
    let pending_turn_id = session
        .get_task_mut(task_id)
        .unwrap()
        .create_turn()
        .unwrap();
    let missing_task_id = Uuid::new_v4();
    let missing_turn_id = Uuid::new_v4();
    let before = lifecycle_snapshot(&session);

    assert!(matches!(
        session.replace_workspace_text(
            missing_task_id,
            turn_id,
            Path::new("note.txt"),
            "original",
            "changed"
        ),
        Err(WorkspaceReplaceError::TaskTurn(WorkspaceReadError::TaskNotFound { task_id }))
            if task_id == missing_task_id
    ));
    assert!(matches!(
        session.replace_workspace_text(
            task_id,
            foreign_turn_id,
            Path::new("note.txt"),
            "original",
            "changed"
        ),
        Err(WorkspaceReplaceError::TaskTurn(WorkspaceReadError::ForeignTurn {
            task_id: requested_task_id,
            turn_id,
            owner_task_id,
        })) if requested_task_id == task_id
            && turn_id == foreign_turn_id
            && owner_task_id == foreign_task_id
    ));
    assert!(matches!(
        session.replace_workspace_text(
            task_id,
            missing_turn_id,
            Path::new("note.txt"),
            "original",
            "changed"
        ),
        Err(WorkspaceReplaceError::TaskTurn(WorkspaceReadError::TurnNotFound {
            task_id: actual_task_id,
            turn_id,
        })) if actual_task_id == task_id && turn_id == missing_turn_id
    ));
    assert!(matches!(
        session.replace_workspace_text(
            task_id,
            pending_turn_id,
            Path::new("note.txt"),
            "original",
            "changed"
        ),
        Err(WorkspaceReplaceError::TaskTurn(WorkspaceReadError::TurnNotRunning {
            turn_id,
            state: TurnState::Pending
        })) if turn_id == pending_turn_id
    ));
    assert_eq!(lifecycle_snapshot(&session), before);
    assert_eq!(
        fs::read_to_string(temp.path().join("note.txt")).unwrap(),
        "original"
    );
}

#[test]
fn workspace_file_creation_requires_an_existing_task_owned_running_turn() {
    let temp = TempDir::new();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn(&mut session);
    let (foreign_task_id, foreign_turn_id) = {
        let foreign_task = session.create_task("Foreign task");
        foreign_task.transition(TaskState::Running).unwrap();
        let task_id = foreign_task.id();
        let turn_id = foreign_task.create_turn().unwrap();
        foreign_task
            .transition_turn(turn_id, TurnState::Running)
            .unwrap();
        (task_id, turn_id)
    };
    let pending_turn_id = session
        .get_task_mut(task_id)
        .unwrap()
        .create_turn()
        .unwrap();
    let missing_task_id = Uuid::new_v4();
    let missing_turn_id = Uuid::new_v4();

    with_current_dir(temp.path(), || {
        let before = lifecycle_snapshot(&session);
        assert!(matches!(
            session.create_workspace_file(
                missing_task_id,
                turn_id,
                Path::new("missing.txt"),
                "text"
            ),
            Err(WorkspaceWriteError::TaskNotFound { task_id }) if task_id == missing_task_id
        ));
        assert!(matches!(
            session.create_workspace_file(
                task_id,
                foreign_turn_id,
                Path::new("foreign.txt"),
                "text"
            ),
            Err(WorkspaceWriteError::ForeignTurn {
                task_id: requested_task_id,
                turn_id,
                owner_task_id,
            }) if requested_task_id == task_id
                && turn_id == foreign_turn_id
                && owner_task_id == foreign_task_id
        ));
        assert!(matches!(
            session.create_workspace_file(
                task_id,
                missing_turn_id,
                Path::new("missing-turn.txt"),
                "text"
            ),
            Err(WorkspaceWriteError::TurnNotFound {
                task_id: actual_task_id,
                turn_id,
            }) if actual_task_id == task_id && turn_id == missing_turn_id
        ));
        assert!(matches!(
            session.create_workspace_file(
                task_id,
                pending_turn_id,
                Path::new("pending.txt"),
                "text"
            ),
            Err(WorkspaceWriteError::TurnNotRunning {
                turn_id,
                state: TurnState::Pending
            }) if turn_id == pending_turn_id
        ));
        assert_eq!(lifecycle_snapshot(&session), before);
        assert!(!temp.path().join("missing.txt").exists());
        assert!(!temp.path().join("foreign.txt").exists());
        assert!(!temp.path().join("missing-turn.txt").exists());
        assert!(!temp.path().join("pending.txt").exists());
    });
}

#[test]
#[cfg(unix)]
fn failed_workspace_file_creations_preserve_files_and_lifecycle_history() {
    use std::os::unix::fs::symlink;

    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    let other_directory = temp.path().join("other");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&other_directory).unwrap();
    fs::write(workspace.join("existing.txt"), "keep this").unwrap();
    fs::write(workspace.join("not-a-directory"), "file").unwrap();
    fs::write(outside.join("sentinel.txt"), "outside stays unchanged").unwrap();
    symlink(&outside, workspace.join("outside-link")).unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);
    let oversized = "x".repeat(1024 * 1024 + 1);
    let absolute_path = workspace.join("absolute.txt");

    with_current_dir(&other_directory, || {
        let before = lifecycle_snapshot(&session);
        let failures = [
            (
                Path::new("../outside/sentinel.txt"),
                "text",
                "path must stay inside the current directory",
            ),
            (
                absolute_path.as_path(),
                "text",
                "absolute paths are not allowed",
            ),
            (
                Path::new("outside-link/created.txt"),
                "text",
                "symlink paths are not allowed",
            ),
            (
                Path::new("missing-parent/created.txt"),
                "text",
                "parent directory not found",
            ),
            (
                Path::new("not-a-directory/created.txt"),
                "text",
                "parent is not a directory",
            ),
            (
                Path::new("existing.txt"),
                "replacement",
                "file already exists",
            ),
            (
                Path::new("oversized.txt"),
                oversized.as_str(),
                "text exceeds 1 MiB",
            ),
        ];

        for (path, text, message) in failures {
            let error = session
                .create_workspace_file(task_id, turn_id, path, text)
                .unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            assert_eq!(lifecycle_snapshot(&session), before);
        }
    });

    assert_eq!(
        fs::read_to_string(workspace.join("existing.txt")).unwrap(),
        "keep this"
    );
    assert_eq!(
        fs::read_to_string(outside.join("sentinel.txt")).unwrap(),
        "outside stays unchanged"
    );
    assert!(!outside.join("created.txt").exists());
    assert!(!workspace.join("missing-parent/created.txt").exists());
    assert!(!workspace.join("not-a-directory/created.txt").exists());
    assert!(!workspace.join("oversized.txt").exists());
}
