use super::*;

#[test]
fn new_task_keeps_description_and_starts_pending_with_empty_read_only_history() {
    let task = Task::new("Review the release notes");
    assert_eq!(task.description(), "Review the release notes");
    assert_eq!(task.state(), TaskState::Pending);
    assert!(task.events().is_empty());
}

#[test]
fn task_completes_a_running_turn_with_a_success_outcome() {
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn(&mut session);
    let outcome = TurnOutcome::Success {
        result: "completed result".to_owned(),
    };

    assert_eq!(
        session
            .get_task_mut(task_id)
            .unwrap()
            .complete_turn(turn_id, outcome.clone()),
        Ok(())
    );

    let task = session.get_task(task_id).unwrap();
    assert_eq!(task.state(), TaskState::Running);
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(turn.state(), TurnState::Succeeded);
    assert_eq!(turn.outcome(), Some(&outcome));
    assert_eq!(
        turn.events().last().unwrap().previous_state(),
        TurnState::Running
    );
    assert_eq!(
        turn.events().last().unwrap().new_state(),
        TurnState::Succeeded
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
fn completed_turn_can_be_followed_by_a_new_turn_on_the_same_running_task() {
    let mut session = TaskSession::new();
    let (task_id, first_turn_id) = running_turn(&mut session);
    session
        .complete_turn(
            task_id,
            first_turn_id,
            TurnOutcome::Success {
                result: "continued".to_owned(),
            },
        )
        .unwrap();

    let task = session.get_task_mut(task_id).unwrap();
    assert_eq!(task.state(), TaskState::Running);
    let second_turn_id = task.create_turn().unwrap();
    task.transition_turn(second_turn_id, TurnState::Running)
        .unwrap();
    task.complete_turn(
        second_turn_id,
        TurnOutcome::Success {
            result: "finished".to_owned(),
        },
    )
    .unwrap();
    task.transition(TaskState::Succeeded).unwrap();

    let task = session.get_task(task_id).unwrap();
    assert_eq!(task.state(), TaskState::Succeeded);
    assert_eq!(task.turns().len(), 2);
    assert_eq!(
        task.get_turn(first_turn_id).unwrap().state(),
        TurnState::Succeeded
    );
    assert_eq!(
        task.get_turn(second_turn_id).unwrap().state(),
        TurnState::Succeeded
    );
    assert_eq!(
        task.history()
            .iter()
            .map(TaskHistoryEvent::transition)
            .collect::<Vec<_>>(),
        [
            TaskHistoryTransition::Task {
                previous_state: TaskState::Pending,
                new_state: TaskState::Running,
            },
            TaskHistoryTransition::TurnCreated {
                turn_id: first_turn_id,
                initial_state: TurnState::Pending,
            },
            TaskHistoryTransition::Turn {
                turn_id: first_turn_id,
                previous_state: TurnState::Pending,
                new_state: TurnState::Running,
            },
            TaskHistoryTransition::Turn {
                turn_id: first_turn_id,
                previous_state: TurnState::Running,
                new_state: TurnState::Succeeded,
            },
            TaskHistoryTransition::TurnCreated {
                turn_id: second_turn_id,
                initial_state: TurnState::Pending,
            },
            TaskHistoryTransition::Turn {
                turn_id: second_turn_id,
                previous_state: TurnState::Pending,
                new_state: TurnState::Running,
            },
            TaskHistoryTransition::Turn {
                turn_id: second_turn_id,
                previous_state: TurnState::Running,
                new_state: TurnState::Succeeded,
            },
            TaskHistoryTransition::Task {
                previous_state: TaskState::Running,
                new_state: TaskState::Succeeded,
            },
        ]
    );
}

#[test]
fn task_session_completes_a_running_turn_with_a_failure_outcome() {
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn(&mut session);
    let outcome = TurnOutcome::Failure {
        detail: "operation failed".to_owned(),
    };

    assert_eq!(
        session.complete_turn(task_id, turn_id, outcome.clone()),
        Ok(())
    );

    let turn = session
        .get_task(task_id)
        .unwrap()
        .get_turn(turn_id)
        .unwrap();
    assert_eq!(turn.state(), TurnState::Failed);
    assert_eq!(turn.outcome(), Some(&outcome));
    assert_eq!(
        turn.events().last().unwrap().previous_state(),
        TurnState::Running
    );
    assert_eq!(turn.events().last().unwrap().new_state(), TurnState::Failed);
}

#[test]
fn invalid_turn_completion_returns_typed_errors_without_mutating_lifecycle_or_outcomes() {
    let mut session = TaskSession::new();
    let (task_id, running_turn_id) = running_turn(&mut session);
    let pending_turn_id = session
        .get_task_mut(task_id)
        .unwrap()
        .create_turn()
        .unwrap();
    let completed_turn_id = session
        .get_task_mut(task_id)
        .unwrap()
        .create_turn()
        .unwrap();
    session
        .get_task_mut(task_id)
        .unwrap()
        .transition_turn(completed_turn_id, TurnState::Running)
        .unwrap();
    session
        .complete_turn(
            task_id,
            completed_turn_id,
            TurnOutcome::Success {
                result: "preserved".to_owned(),
            },
        )
        .unwrap();
    let (foreign_task_id, foreign_turn_id) = running_turn(&mut session);
    let missing_task_id = Uuid::new_v4();
    let missing_turn_id = Uuid::new_v4();
    let before = lifecycle_snapshot(&session);

    assert!(matches!(
        session.complete_turn(
            missing_task_id,
            running_turn_id,
            TurnOutcome::Success {
                result: "unused".to_owned(),
            }
        ),
        Err(TurnCompletionError::TaskNotFound { task_id }) if task_id == missing_task_id
    ));
    assert_eq!(lifecycle_snapshot(&session), before);

    assert!(matches!(
        session.complete_turn(
            task_id,
            missing_turn_id,
            TurnOutcome::Failure {
                detail: "unused".to_owned(),
            }
        ),
        Err(TurnCompletionError::TurnNotFound {
            task_id: actual_task_id,
            turn_id,
        }) if actual_task_id == task_id && turn_id == missing_turn_id
    ));
    assert_eq!(lifecycle_snapshot(&session), before);

    assert!(matches!(
        session.complete_turn(
            task_id,
            foreign_turn_id,
            TurnOutcome::Failure {
                detail: "unused".to_owned(),
            }
        ),
        Err(TurnCompletionError::ForeignTurn {
            task_id: requested_task_id,
            turn_id,
            owner_task_id,
        }) if requested_task_id == task_id
            && turn_id == foreign_turn_id
            && owner_task_id == foreign_task_id
    ));
    assert_eq!(lifecycle_snapshot(&session), before);

    for (turn_id, state) in [
        (pending_turn_id, TurnState::Pending),
        (completed_turn_id, TurnState::Succeeded),
    ] {
        let error = session
            .complete_turn(
                task_id,
                turn_id,
                TurnOutcome::Failure {
                    detail: "unused".to_owned(),
                },
            )
            .unwrap_err();
        assert_eq!(
            error,
            TurnCompletionError::TurnNotRunning { turn_id, state }
        );
        assert!(error.to_string().contains("not running"));
        assert_eq!(lifecycle_snapshot(&session), before);
    }
}

#[test]
fn state_only_terminal_transitions_and_cancellation_do_not_create_outcomes() {
    for terminal_state in [TurnState::Succeeded, TurnState::Failed] {
        let mut task = Task::new("State-only completion");
        task.transition(TaskState::Running).unwrap();
        let turn_id = task.create_turn().unwrap();
        task.transition_turn(turn_id, TurnState::Running).unwrap();

        task.transition_turn(turn_id, terminal_state).unwrap();

        assert_eq!(task.get_turn(turn_id).unwrap().outcome(), None);
    }

    let mut task = Task::new("Cancelled task");
    task.transition(TaskState::Running).unwrap();
    let turn_id = task.create_turn().unwrap();
    task.transition_turn(turn_id, TurnState::Running).unwrap();
    let explicitly_cancelled_turn_id = task.create_turn().unwrap();
    task.transition_turn(explicitly_cancelled_turn_id, TurnState::Cancelled)
        .unwrap();
    task.cancel().unwrap();

    assert_eq!(
        task.get_turn(turn_id).unwrap().state(),
        TurnState::Cancelled
    );
    assert_eq!(task.get_turn(turn_id).unwrap().outcome(), None);
    assert_eq!(
        task.get_turn(explicitly_cancelled_turn_id)
            .unwrap()
            .outcome(),
        None
    );
}

#[test]
fn turn_creation_is_allowed_for_pending_and_running_tasks_in_creation_order() {
    for task_state in [TaskState::Pending, TaskState::Running] {
        let mut task = Task::new("A task");
        if task_state == TaskState::Running {
            task.transition(TaskState::Running).unwrap();
        }
        let task_id = task.id();

        let first_turn_id = task.create_turn().unwrap();
        let second_turn_id = task.create_turn().unwrap();

        assert_eq!(
            task.turns()
                .iter()
                .map(|turn| turn.id())
                .collect::<Vec<_>>(),
            vec![first_turn_id, second_turn_id]
        );
        assert_eq!(
            task.history().len(),
            if task_state == TaskState::Running {
                3
            } else {
                2
            }
        );
        let first_creation_sequence = if task_state == TaskState::Running {
            2
        } else {
            1
        };
        assert_eq!(
            task.history()
                .iter()
                .filter_map(|event| match event.transition() {
                    TaskHistoryTransition::TurnCreated {
                        turn_id,
                        initial_state,
                    } => Some((event.task_id(), event.sequence(), turn_id, initial_state,)),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            vec![
                (
                    task_id,
                    first_creation_sequence,
                    first_turn_id,
                    TurnState::Pending,
                ),
                (
                    task_id,
                    first_creation_sequence + 1,
                    second_turn_id,
                    TurnState::Pending,
                ),
            ]
        );
        for turn in task.turns() {
            assert_eq!(turn.task_id(), task_id);
            assert_eq!(turn.state(), TurnState::Pending);
            assert!(turn.events().is_empty());
        }
    }
}

#[test]
fn turn_creation_rejects_terminal_tasks_without_mutating_state_or_history() {
    for terminal_state in [
        TaskState::Succeeded,
        TaskState::Failed,
        TaskState::Cancelled,
    ] {
        let mut task = Task::new("A task");
        task.transition(TaskState::Running).unwrap();
        let completed_turn_id = task.create_turn().unwrap();
        let cancelled_turn_id = task.create_turn().unwrap();
        task.transition_turn(completed_turn_id, TurnState::Running)
            .unwrap();
        task.transition_turn(completed_turn_id, TurnState::Succeeded)
            .unwrap();
        task.transition_turn(cancelled_turn_id, TurnState::Cancelled)
            .unwrap();
        task.transition(terminal_state).unwrap();

        let task_state_before = task.state();
        let task_events_before = task.events().to_vec();
        let history_before = task.history().to_vec();
        let turns_before = task
            .turns()
            .iter()
            .map(|turn| {
                (
                    turn.id(),
                    turn.task_id(),
                    turn.state(),
                    turn.events().to_vec(),
                )
            })
            .collect::<Vec<_>>();

        let error = task.create_turn().unwrap_err();

        assert_eq!(error.task_state(), terminal_state);
        assert_eq!(
            error.to_string(),
            format!("cannot create a turn for task in terminal state '{terminal_state}'")
        );
        assert_eq!(task.state(), task_state_before);
        assert_eq!(task.events(), task_events_before);
        assert_eq!(task.history(), history_before);
        assert_eq!(task.turns().len(), turns_before.len());
        assert_eq!(
            task.turns()
                .iter()
                .map(|turn| {
                    (
                        turn.id(),
                        turn.task_id(),
                        turn.state(),
                        turn.events().to_vec(),
                    )
                })
                .collect::<Vec<_>>(),
            turns_before
        );
    }
}

#[test]
fn task_ids_are_unique_and_stable() {
    let mut first = Task::new("First task");
    let second = Task::new("Second task");
    let id = first.id();
    first.transition(TaskState::Running).unwrap();
    first.transition(TaskState::Succeeded).unwrap();
    assert_ne!(id, second.id());
    assert_eq!(first.id(), id);
}

#[test]
fn valid_transitions_record_ordered_task_bound_events() {
    let cases = [
        (TaskState::Pending, TaskState::Running),
        (TaskState::Pending, TaskState::Cancelled),
        (TaskState::Running, TaskState::Succeeded),
        (TaskState::Running, TaskState::Failed),
        (TaskState::Running, TaskState::Cancelled),
    ];
    for (initial, next) in cases {
        let mut task = Task::new("A task");
        if initial == TaskState::Running {
            task.transition(TaskState::Running).unwrap();
        }
        let previous = task.state();
        task.transition(next).unwrap();
        let event = task.events().last().unwrap();
        assert_eq!(task.state(), next);
        assert_eq!(
            task.events().len(),
            if initial == TaskState::Running { 2 } else { 1 }
        );
        assert_eq!(event.task_id(), task.id());
        assert_eq!(event.previous_state(), previous);
        assert_eq!(event.new_state(), next);
        assert_eq!(event.sequence(), task.events().len() as u64);
    }
}

#[test]
fn combined_history_records_interleaved_task_and_turn_transitions() {
    let mut task = Task::new("A task");
    let task_id = task.id();
    task.transition(TaskState::Running).unwrap();
    let first_turn_id = task.create_turn().unwrap();
    task.transition_turn(first_turn_id, TurnState::Running)
        .unwrap();

    let second_turn_id = task.create_turn().unwrap();
    task.transition_turn(second_turn_id, TurnState::Cancelled)
        .unwrap();
    task.transition_turn(first_turn_id, TurnState::Succeeded)
        .unwrap();
    task.transition(TaskState::Succeeded).unwrap();

    assert_eq!(task.history().len(), 7);

    assert_eq!(
        task.history()
            .iter()
            .map(|event| (event.task_id(), event.sequence(), event.transition()))
            .collect::<Vec<_>>(),
        vec![
            (
                task_id,
                1,
                TaskHistoryTransition::Task {
                    previous_state: TaskState::Pending,
                    new_state: TaskState::Running,
                },
            ),
            (
                task_id,
                2,
                TaskHistoryTransition::TurnCreated {
                    turn_id: first_turn_id,
                    initial_state: TurnState::Pending,
                },
            ),
            (
                task_id,
                3,
                TaskHistoryTransition::Turn {
                    turn_id: first_turn_id,
                    previous_state: TurnState::Pending,
                    new_state: TurnState::Running,
                },
            ),
            (
                task_id,
                4,
                TaskHistoryTransition::TurnCreated {
                    turn_id: second_turn_id,
                    initial_state: TurnState::Pending,
                },
            ),
            (
                task_id,
                5,
                TaskHistoryTransition::Turn {
                    turn_id: second_turn_id,
                    previous_state: TurnState::Pending,
                    new_state: TurnState::Cancelled,
                },
            ),
            (
                task_id,
                6,
                TaskHistoryTransition::Turn {
                    turn_id: first_turn_id,
                    previous_state: TurnState::Running,
                    new_state: TurnState::Succeeded,
                },
            ),
            (
                task_id,
                7,
                TaskHistoryTransition::Task {
                    previous_state: TaskState::Running,
                    new_state: TaskState::Succeeded,
                },
            ),
        ]
    );

    assert_eq!(task.events()[0].sequence(), 1);
    assert_eq!(task.events()[1].sequence(), 2);
    assert_eq!(
        task.get_turn(first_turn_id).unwrap().events()[1].sequence(),
        2
    );
    assert_eq!(
        task.get_turn(second_turn_id).unwrap().events()[0].sequence(),
        1
    );

    let mut copied_history = task.history().to_vec();
    copied_history.clear();
    assert_eq!(task.history().len(), 7);
}

#[test]
fn invalid_task_and_turn_transitions_leave_every_history_and_state_unchanged() {
    let mut task = Task::new("A task");
    task.transition(TaskState::Running).unwrap();
    let active_turn_id = task.create_turn().unwrap();
    task.transition_turn(active_turn_id, TurnState::Running)
        .unwrap();

    let task_state = task.state();
    let task_events = task.events().to_vec();
    let history = task.history().to_vec();
    let turns = task
        .turns()
        .iter()
        .map(|turn| (turn.id(), turn.state(), turn.events().to_vec()))
        .collect::<Vec<_>>();

    assert!(task.transition(TaskState::Succeeded).is_err());
    assert_eq!(task.state(), task_state);
    assert_eq!(task.events(), task_events);
    assert_eq!(task.history(), history);
    assert_eq!(
        task.turns()
            .iter()
            .map(|turn| (turn.id(), turn.state(), turn.events().to_vec()))
            .collect::<Vec<_>>(),
        turns
    );

    assert!(task
        .transition_turn(active_turn_id, TurnState::Pending)
        .is_err());
    assert_eq!(task.state(), task_state);
    assert_eq!(task.events(), task_events);
    assert_eq!(task.history(), history);
    assert_eq!(
        task.turns()
            .iter()
            .map(|turn| (turn.id(), turn.state(), turn.events().to_vec()))
            .collect::<Vec<_>>(),
        turns
    );
}

#[test]
fn invalid_transitions_leave_state_and_history_unchanged() {
    let cases = [
        (&[][..], TaskState::Succeeded),
        (&[][..], TaskState::Failed),
        (&[TaskState::Running][..], TaskState::Pending),
        (
            &[TaskState::Running, TaskState::Succeeded][..],
            TaskState::Failed,
        ),
        (
            &[TaskState::Running, TaskState::Failed][..],
            TaskState::Cancelled,
        ),
        (&[TaskState::Cancelled][..], TaskState::Running),
    ];

    for (prefix, invalid) in cases {
        let mut task = Task::new("A task");
        for state in prefix {
            task.transition(*state).unwrap();
        }
        let previous_state = task.state();
        let previous_events = task.events().to_vec();

        assert!(task.transition(invalid).is_err());
        assert_eq!(task.state(), previous_state);
        assert_eq!(task.events(), previous_events);
    }
}

#[test]
fn terminal_task_transitions_reject_active_turns_without_changing_histories() {
    let cases = [
        (TaskState::Pending, TurnState::Pending, TaskState::Cancelled),
        (TaskState::Running, TurnState::Pending, TaskState::Succeeded),
        (TaskState::Running, TurnState::Pending, TaskState::Failed),
        (TaskState::Running, TurnState::Pending, TaskState::Cancelled),
        (TaskState::Running, TurnState::Running, TaskState::Succeeded),
        (TaskState::Running, TurnState::Running, TaskState::Failed),
        (TaskState::Running, TurnState::Running, TaskState::Cancelled),
    ];

    for (task_state, active_turn_state, next) in cases {
        let mut task = Task::new("A task");
        let active_turn_id = task.create_turn().unwrap();
        let completed_turn_id = task.create_turn().unwrap();

        if task_state == TaskState::Running {
            task.transition(TaskState::Running).unwrap();
        }
        if active_turn_state == TurnState::Running {
            task.transition_turn(active_turn_id, TurnState::Running)
                .unwrap();
        }
        if task_state == TaskState::Running {
            task.transition_turn(completed_turn_id, TurnState::Running)
                .unwrap();
            task.transition_turn(completed_turn_id, TurnState::Succeeded)
                .unwrap();
        }

        let previous_task_state = task.state();
        let previous_task_events = task.events().to_vec();
        let previous_turns: Vec<_> = task
            .turns()
            .iter()
            .map(|turn| (turn.state(), turn.events().to_vec()))
            .collect();

        let error = match task.transition(next) {
            Err(error) => error,
            Ok(()) => panic!("task transitioned to {next} while a turn was active"),
        };

        assert_eq!(error.from(), task_state);
        assert_eq!(error.to(), next);
        assert_eq!(
            error.blocking_turn(),
            Some((active_turn_id, active_turn_state))
        );
        let message = error.to_string();
        assert!(message.contains(active_turn_state.as_str()), "{message}");
        assert!(message.contains(&active_turn_id.to_string()), "{message}");
        assert_eq!(task.state(), previous_task_state);
        assert_eq!(task.events(), previous_task_events);
        let current_turns: Vec<_> = task
            .turns()
            .iter()
            .map(|turn| (turn.state(), turn.events().to_vec()))
            .collect();
        assert_eq!(current_turns, previous_turns);
    }
}

#[test]
fn terminal_task_transitions_succeed_after_all_turns_finish() {
    for next in [
        TaskState::Succeeded,
        TaskState::Failed,
        TaskState::Cancelled,
    ] {
        let mut task = Task::new("A task");
        task.transition(TaskState::Running).unwrap();

        let succeeded_turn = task.create_turn().unwrap();
        task.transition_turn(succeeded_turn, TurnState::Running)
            .unwrap();
        task.transition_turn(succeeded_turn, TurnState::Succeeded)
            .unwrap();

        let failed_turn = task.create_turn().unwrap();
        task.transition_turn(failed_turn, TurnState::Running)
            .unwrap();
        task.transition_turn(failed_turn, TurnState::Failed)
            .unwrap();

        let cancelled_turn = task.create_turn().unwrap();
        task.transition_turn(cancelled_turn, TurnState::Cancelled)
            .unwrap();

        task.transition(next).unwrap();
        assert_eq!(task.state(), next);
        assert_eq!(task.events().last().unwrap().new_state(), next);
    }
}

#[test]
fn separate_tasks_keep_events_isolated() {
    let mut first = Task::new("First task");
    let mut second = Task::new("Second task");
    first.transition(TaskState::Running).unwrap();
    first.create_turn().unwrap();
    second.create_turn().unwrap();
    assert_eq!(first.events().len(), 1);
    assert!(second.events().is_empty());
    assert_eq!(first.events()[0].task_id(), first.id());
    assert_ne!(first.events()[0].task_id(), second.id());
    assert_eq!(
        first.history()[0].transition(),
        TaskHistoryTransition::Task {
            previous_state: TaskState::Pending,
            new_state: TaskState::Running,
        }
    );
    assert_eq!(first.history()[0].task_id(), first.id());
    assert_eq!(first.history().len(), 2);
    assert_eq!(first.history()[1].task_id(), first.id());
    assert_eq!(
        first.history()[1].transition(),
        TaskHistoryTransition::TurnCreated {
            turn_id: first.turns()[0].id(),
            initial_state: TurnState::Pending,
        }
    );
    assert_eq!(second.history().len(), 1);
    assert_eq!(second.history()[0].task_id(), second.id());
    assert_eq!(
        second.history()[0].transition(),
        TaskHistoryTransition::TurnCreated {
            turn_id: second.turns()[0].id(),
            initial_state: TurnState::Pending,
        }
    );
}
