use super::*;

#[test]
fn running_owned_turn_reads_a_workspace_file() {
    let temp = TempDir::new();
    fs::write(temp.path().join("note.txt"), "private task context").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());

    let contents = with_current_dir(temp.path(), || {
        session.read_workspace_file(task_id, turn_id, Path::new("note.txt"))
    });

    assert_eq!(contents, Ok("private task context".to_owned()));
}

#[test]
fn running_owned_turn_search_returns_only_matching_locations_without_history_changes() {
    let temp = TempDir::new();
    fs::write(temp.path().join(".hidden"), "skip\nneedle secret\n").unwrap();
    fs::write(temp.path().join("note.txt"), "needle private text\n").unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let before = lifecycle_snapshot(&session);

    let result = with_current_dir(temp.path(), || {
        session.search_workspace_text(task_id, turn_id, Path::new("."), "needle")
    });

    assert_eq!(
        result,
        Ok(vec![
            WorkspaceSearchLocation {
                path: PathBuf::from(".hidden"),
                line: 2,
            },
            WorkspaceSearchLocation {
                path: PathBuf::from("note.txt"),
                line: 1,
            },
        ])
    );
    assert_eq!(lifecycle_snapshot(&session), before);
    assert!(!format!("{result:?}").contains("needle"));
    assert!(!format!("{result:?}").contains("private text"));
    assert!(!format!("{result:?}").contains("secret"));
}

#[test]
fn running_owned_turn_tree_search_returns_nested_locations_without_history_changes() {
    let temp = TempDir::new();
    fs::create_dir_all(temp.path().join("nested/.hidden-dir")).unwrap();
    fs::write(temp.path().join(".hidden"), "needle hidden\n").unwrap();
    fs::write(
        temp.path().join("nested/.hidden-dir/note.txt"),
        "skip\nneedle private text\n",
    )
    .unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let before = lifecycle_snapshot(&session);

    let result = with_current_dir(temp.path(), || {
        session.search_workspace_tree_text(task_id, turn_id, Path::new("."), "needle")
    });
    let no_match = with_current_dir(temp.path(), || {
        session.search_workspace_tree_text(task_id, turn_id, Path::new("nested"), "absent")
    });
    let selected_subtree = with_current_dir(temp.path(), || {
        session.search_workspace_tree_text(task_id, turn_id, Path::new("nested"), "needle")
    });

    assert_eq!(
        result,
        Ok(vec![
            WorkspaceSearchLocation {
                path: PathBuf::from(".hidden"),
                line: 1,
            },
            WorkspaceSearchLocation {
                path: PathBuf::from("nested/.hidden-dir/note.txt"),
                line: 2,
            },
        ])
    );
    assert_eq!(no_match, Ok(Vec::new()));
    assert_eq!(
        selected_subtree,
        Ok(vec![WorkspaceSearchLocation {
            path: PathBuf::from("nested/.hidden-dir/note.txt"),
            line: 2,
        }])
    );
    assert_eq!(lifecycle_snapshot(&session), before);
    assert!(!format!("{result:?}").contains("needle"));
    assert!(!format!("{result:?}").contains("private text"));
}

#[test]
fn workspace_read_requires_an_existing_task_owned_running_turn() {
    let temp = TempDir::new();
    fs::write(temp.path().join("note.txt"), "context").unwrap();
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
            session.read_workspace_file(missing_task_id, turn_id, Path::new("note.txt")),
            Err(WorkspaceReadError::TaskNotFound { task_id }) if task_id == missing_task_id
        ));
        assert!(matches!(
            session.read_workspace_file(task_id, foreign_turn_id, Path::new("note.txt")),
            Err(WorkspaceReadError::ForeignTurn {
                task_id: requested_task_id,
                turn_id,
                owner_task_id,
            }) if requested_task_id == task_id
                && turn_id == foreign_turn_id
                && owner_task_id == foreign_task_id
        ));
        assert!(matches!(
            session.read_workspace_file(task_id, missing_turn_id, Path::new("note.txt")),
            Err(WorkspaceReadError::TurnNotFound {
                task_id: actual_task_id,
                turn_id,
            }) if actual_task_id == task_id && turn_id == missing_turn_id
        ));
        assert!(matches!(
            session.read_workspace_file(task_id, pending_turn_id, Path::new("note.txt")),
            Err(WorkspaceReadError::TurnNotRunning {
                turn_id,
                state: TurnState::Pending
            }) if turn_id == pending_turn_id
        ));
        assert_eq!(lifecycle_snapshot(&session), before);
    });
}

#[test]
#[cfg(unix)]
fn workspace_read_follows_only_symlinks_that_stay_inside_the_workspace() {
    use std::os::unix::fs::symlink;

    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    let other_directory = temp.path().join("other");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&other_directory).unwrap();
    fs::write(workspace.join("note.txt"), "inside").unwrap();
    fs::write(outside.join("note.txt"), "outside").unwrap();
    symlink("note.txt", workspace.join("inside-link")).unwrap();
    symlink(
        workspace.join("note.txt"),
        workspace.join("inside-absolute-link"),
    )
    .unwrap();
    symlink(outside.join("note.txt"), workspace.join("outside-link")).unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);

    with_current_dir(&other_directory, || {
        assert_eq!(
            session.read_workspace_file(task_id, turn_id, Path::new("inside-link")),
            Ok("inside".to_owned())
        );
        assert_eq!(
            session.read_workspace_file(task_id, turn_id, Path::new("inside-absolute-link")),
            Ok("inside".to_owned())
        );
        let outside_link = session
            .read_workspace_file(task_id, turn_id, Path::new("outside-link"))
            .unwrap_err();
        assert!(outside_link
            .to_string()
            .contains("path must stay inside the current directory"));
        let traversal = session
            .read_workspace_file(task_id, turn_id, Path::new("../outside/note.txt"))
            .unwrap_err();
        assert!(traversal
            .to_string()
            .contains("path must stay inside the current directory"));
        let absolute = session
            .read_workspace_file(task_id, turn_id, &workspace.join("note.txt"))
            .unwrap_err();
        assert!(absolute
            .to_string()
            .contains("absolute paths are not allowed"));
    });
}

#[test]
fn failed_workspace_reads_report_file_errors_without_changing_lifecycle_history() {
    let temp = TempDir::new();
    fs::create_dir(temp.path().join("directory")).unwrap();
    fs::write(temp.path().join("invalid.txt"), [0xff]).unwrap();
    fs::write(temp.path().join("large.txt"), vec![b'x'; 1024 * 1024 + 1]).unwrap();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let paths_and_messages = [
        ("missing.txt", "file not found"),
        ("directory", "not a regular file"),
        ("invalid.txt", "file is not valid UTF-8"),
        ("large.txt", "file exceeds 1 MiB"),
    ];

    with_current_dir(temp.path(), || {
        for (path, message) in paths_and_messages {
            let before = lifecycle_snapshot(&session);
            let error = session
                .read_workspace_file(task_id, turn_id, Path::new(path))
                .unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            assert_eq!(lifecycle_snapshot(&session), before);
        }
    });
}

#[test]
#[cfg(unix)]
fn running_owned_turn_lists_immediate_entries_as_native_names_in_cli_order() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::symlink;

    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::create_dir(workspace.join("nested")).unwrap();
    fs::write(workspace.join(".hidden"), "hidden").unwrap();
    fs::write(workspace.join("a"), "a").unwrap();
    fs::write(workspace.join("z"), "z").unwrap();
    fs::write(workspace.join("nested/child-only"), "child").unwrap();
    fs::write(outside.join("outside-only"), "outside").unwrap();
    let non_utf8 = OsString::from_vec(b"bad-\xff".to_vec());
    let has_non_utf8_name = match fs::write(workspace.join(&non_utf8), "native name") {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => false,
        Err(error) => panic!("create non-UTF-8 filename: {error}"),
    };
    symlink("nested", workspace.join("entry-link")).unwrap();
    symlink(&outside, workspace.join("outside-link")).unwrap();

    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);
    let before = lifecycle_snapshot(&session);

    let entries = with_current_dir(&workspace, || {
        session.list_workspace_directory(task_id, turn_id, Path::new("."))
    });

    let mut expected = vec![
        OsString::from(".hidden"),
        OsString::from("a"),
        OsString::from("entry-link"),
        OsString::from("nested"),
        OsString::from("outside-link"),
        OsString::from("z"),
    ];
    if has_non_utf8_name {
        expected.insert(2, non_utf8);
    }
    assert_eq!(entries, Ok(expected.clone()));
    assert!(expected.iter().all(|name| workspace.join(name).exists()));
    assert!(!expected.contains(&OsString::from(".")));
    assert!(!expected.contains(&OsString::from("..")));
    assert!(!expected.contains(&OsString::from("child-only")));
    assert!(!expected.contains(&OsString::from("outside-only")));
    assert_eq!(lifecycle_snapshot(&session), before);
}

#[test]
fn running_owned_turn_lists_all_1024_immediate_entries() {
    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    fs::write(workspace.join(".hidden"), "hidden").unwrap();
    for index in 0..1023 {
        fs::write(workspace.join(format!("entry-{index:04}")), "").unwrap();
    }

    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);
    let entries = with_current_dir(&workspace, || {
        session.list_workspace_directory(task_id, turn_id, Path::new("."))
    })
    .unwrap();

    assert_eq!(entries.len(), 1024);
    assert!(entries.contains(&".hidden".into()));
    assert!(entries.contains(&"entry-0000".into()));
    assert!(entries.contains(&"entry-1022".into()));
    assert!(!entries.contains(&".".into()));
    assert!(!entries.contains(&"..".into()));
}

#[test]
fn workspace_listing_requires_an_existing_owned_running_turn() {
    let temp = TempDir::new();
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, temp.path());
    let pending_turn_id = session
        .get_task_mut(task_id)
        .unwrap()
        .create_turn()
        .unwrap();
    let failed_turn_id = {
        let task = session.get_task_mut(task_id).unwrap();
        let turn_id = task.create_turn().unwrap();
        task.transition_turn(turn_id, TurnState::Running).unwrap();
        task.transition_turn(turn_id, TurnState::Failed).unwrap();
        turn_id
    };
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
    let missing_task_id = Uuid::new_v4();
    let missing_turn_id = Uuid::new_v4();
    let before = lifecycle_snapshot(&session);

    with_current_dir(temp.path(), || {
        assert!(matches!(
            session.list_workspace_directory(missing_task_id, turn_id, Path::new(".")),
            Err(WorkspaceListError::TaskNotFound { task_id }) if task_id == missing_task_id
        ));
        assert!(matches!(
            session.list_workspace_directory(task_id, foreign_turn_id, Path::new(".")),
            Err(WorkspaceListError::ForeignTurn {
                task_id: requested_task_id,
                turn_id,
                owner_task_id,
            }) if requested_task_id == task_id
                && turn_id == foreign_turn_id
                && owner_task_id == foreign_task_id
        ));
        assert!(matches!(
            session.list_workspace_directory(task_id, missing_turn_id, Path::new(".")),
            Err(WorkspaceListError::TurnNotFound {
                task_id: actual_task_id,
                turn_id,
            }) if actual_task_id == task_id && turn_id == missing_turn_id
        ));
        for (turn_id, state) in [
            (pending_turn_id, TurnState::Pending),
            (failed_turn_id, TurnState::Failed),
        ] {
            assert!(matches!(
                session.list_workspace_directory(task_id, turn_id, Path::new(".")),
                Err(WorkspaceListError::TurnNotRunning {
                    turn_id: actual_turn_id,
                    state: actual_state,
                }) if actual_turn_id == turn_id && actual_state == state
            ));
        }
        assert_eq!(lifecycle_snapshot(&session), before);
    });
}

#[test]
#[cfg(unix)]
fn workspace_listing_uses_task_workspace_resolution_and_preserves_history_on_failure() {
    use std::os::unix::fs::symlink;

    let temp = TempDir::new();
    let workspace = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    let other_directory = temp.path().join("other");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&other_directory).unwrap();
    fs::create_dir(workspace.join("nested")).unwrap();
    fs::write(workspace.join("nested/entry"), "inside").unwrap();
    fs::write(workspace.join("file"), "not a directory").unwrap();
    fs::write(outside.join("entry"), "outside").unwrap();
    symlink("nested", workspace.join("inside-link")).unwrap();
    symlink(&outside, workspace.join("outside-link")).unwrap();

    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn_in(&mut session, &workspace);
    let inside_entries = with_current_dir(&other_directory, || {
        session.list_workspace_directory(task_id, turn_id, Path::new("inside-link"))
    });
    assert_eq!(inside_entries, Ok(vec!["entry".into()]));

    let invalid_paths = [
        (PathBuf::from("missing"), "file not found"),
        (PathBuf::from("file"), "not a directory"),
        (
            PathBuf::from("../outside"),
            "path must stay inside the current directory",
        ),
        (
            PathBuf::from("outside-link"),
            "path must stay inside the current directory",
        ),
        (workspace.clone(), "absolute paths are not allowed"),
    ];
    with_current_dir(&other_directory, || {
        for (path, message) in invalid_paths {
            let before = lifecycle_snapshot(&session);
            let error = session
                .list_workspace_directory(task_id, turn_id, &path)
                .unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            assert_eq!(lifecycle_snapshot(&session), before);
        }
    });
}

#[test]
fn range_read_activity_history_contains_only_range_and_byte_metadata() {
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn(&mut session);
    let activity = [
        TurnActivitySummary::FileRangeRead {
            start_line: 4,
            end_line: 6,
            bytes_returned: 27,
        },
        TurnActivitySummary::Cancelled,
    ];

    session
        .cancel_turn_with_activity(task_id, turn_id, &activity)
        .unwrap();

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.activity_history(), activity);
    assert_eq!(
        task.activity_history()
            .iter()
            .map(|event| event.summary())
            .collect::<Vec<_>>(),
        activity
    );
    assert!(format!("{:?}", turn.activity_history()).contains("bytes_returned: 27"));
    assert!(!format!("{:?}", task.activity_history()).contains("excerpt"));
}
