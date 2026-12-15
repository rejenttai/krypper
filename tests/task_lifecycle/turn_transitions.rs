use super::*;

#[test]
fn sessions_have_unique_stable_ids_and_start_empty() {
    let first = TaskSession::new();
    let second = TaskSession::new();
    assert_ne!(first.id(), second.id());
    assert_eq!(first.list_tasks().len(), 0);
}

#[test]
fn sessions_create_find_and_list_tasks_in_creation_order() {
    let mut session = TaskSession::new();
    let first_id = session.create_task("First task").id();
    let second_id = session.create_task("Second task").id();
    let first = session.get_task(first_id).unwrap();
    assert_eq!(first.description(), "First task");
    assert_eq!(first.state(), TaskState::Pending);
    assert_eq!(session.list_tasks()[0].id(), first_id);
    assert_eq!(session.list_tasks()[1].id(), second_id);
    assert!(session.get_task(uuid::Uuid::nil()).is_none());
}

#[test]
fn task_lookup_and_events_are_isolated_between_sessions() {
    let mut first_session = TaskSession::new();
    let mut second_session = TaskSession::new();
    let first_id = first_session.create_task("A task").id();
    let second_id = second_session.create_task("A task").id();
    first_session
        .get_task_mut(first_id)
        .unwrap()
        .transition(TaskState::Running)
        .unwrap();

    assert_ne!(first_id, second_id);
    assert!(first_session.get_task(second_id).is_none());
    assert!(second_session.get_task(first_id).is_none());
    assert_eq!(first_session.get_task(first_id).unwrap().events().len(), 1);
    assert!(second_session
        .get_task(second_id)
        .unwrap()
        .events()
        .is_empty());
}

#[test]
fn tasks_create_stable_pending_turns_in_creation_order() {
    let mut first_task = Task::new("First task");
    let mut second_task = Task::new("Second task");
    let first_task_id = first_task.id();
    let second_task_id = second_task.id();

    let first_turn_id = first_task.create_turn().unwrap();
    let second_turn_id = first_task.create_turn().unwrap();
    let other_turn_id = second_task.create_turn().unwrap();

    assert_ne!(first_task_id, second_task_id);
    assert_ne!(first_turn_id, second_turn_id);
    assert_ne!(first_turn_id, other_turn_id);

    let turns = first_task.turns();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].id(), first_turn_id);
    assert_eq!(turns[1].id(), second_turn_id);
    assert_eq!(turns[0].task_id(), first_task_id);
    assert_eq!(turns[1].task_id(), first_task_id);
    assert_eq!(turns[0].state(), TurnState::Pending);
    assert_eq!(turns[1].state(), TurnState::Pending);
    assert!(turns[0].events().is_empty());
    assert!(turns[1].events().is_empty());
    assert_eq!(
        first_task.get_turn(first_turn_id).unwrap().id(),
        first_turn_id
    );
    assert!(first_task.get_turn(other_turn_id).is_none());
    assert_eq!(
        first_task.transition_turn(other_turn_id, TurnState::Running),
        Err(TurnTransitionError::UnknownTurn {
            turn_id: other_turn_id
        })
    );

    first_task.transition(TaskState::Running).unwrap();
    first_task
        .transition_turn(first_turn_id, TurnState::Running)
        .unwrap();
    assert_eq!(first_task.turns()[0].id(), first_turn_id);
    assert_eq!(first_task.turns()[0].state(), TurnState::Running);
}

#[test]
fn pending_turn_cannot_start_until_its_task_is_running() {
    let mut session = TaskSession::new();
    let task = session.create_task("A pending task");
    let task_id = task.id();
    let turn_id = task.create_turn().unwrap();
    let before = lifecycle_snapshot(&session);

    let error = session
        .get_task_mut(task_id)
        .unwrap()
        .transition_turn(turn_id, TurnState::Running)
        .unwrap_err();

    assert_eq!(
        error,
        TurnTransitionError::TaskNotRunning {
            task_id,
            task_state: TaskState::Pending,
            turn_id,
            turn_state: TurnState::Pending,
        }
    );
    assert_eq!(
        error.to_string(),
        format!(
            "cannot start turn '{turn_id}' in state 'pending' while owning task '{task_id}' is 'pending'"
        )
    );
    assert_eq!(lifecycle_snapshot(&session), before);
}

#[test]
fn pending_turn_can_start_after_its_task_starts() {
    let mut task = Task::new("A task");
    let turn_id = task.create_turn().unwrap();

    task.transition(TaskState::Running).unwrap();
    task.transition_turn(turn_id, TurnState::Running).unwrap();

    assert_eq!(task.state(), TaskState::Running);
    assert_eq!(task.get_turn(turn_id).unwrap().state(), TurnState::Running);
    assert_eq!(
        task.get_turn(turn_id).unwrap().events()[0].previous_state(),
        TurnState::Pending
    );
}

#[test]
fn pending_turn_can_be_cancelled_while_its_task_is_pending() {
    let mut task = Task::new("A pending task");
    let turn_id = task.create_turn().unwrap();

    task.transition_turn(turn_id, TurnState::Cancelled).unwrap();

    assert_eq!(task.state(), TaskState::Pending);
    assert_eq!(
        task.get_turn(turn_id).unwrap().state(),
        TurnState::Cancelled
    );
    assert_eq!(
        task.get_turn(turn_id).unwrap().events()[0].previous_state(),
        TurnState::Pending
    );
}

#[test]
fn valid_turn_transitions_record_ordered_immutable_events() {
    let cases = [
        (vec![], TurnState::Running),
        (vec![], TurnState::Cancelled),
        (vec![TurnState::Running], TurnState::Succeeded),
        (vec![TurnState::Running], TurnState::Failed),
        (vec![TurnState::Running], TurnState::Cancelled),
    ];

    for (prefix, next) in cases {
        let mut task = Task::new("A task");
        task.transition(TaskState::Running).unwrap();
        let task_id = task.id();
        let turn_id = task.create_turn().unwrap();
        let mut expected_states = prefix;
        expected_states.push(next);

        for state in &expected_states {
            task.transition_turn(turn_id, *state).unwrap();
        }

        let turn = task.get_turn(turn_id).unwrap();
        let events = turn.events();
        assert_eq!(events.len(), expected_states.len());
        let mut previous_state = TurnState::Pending;
        for (index, (event, new_state)) in events
            .iter()
            .zip(expected_states.iter().copied())
            .enumerate()
        {
            assert_eq!(event.task_id(), task_id);
            assert_eq!(event.turn_id(), turn_id);
            assert_eq!(event.sequence(), index as u64 + 1);
            assert_eq!(event.previous_state(), previous_state);
            assert_eq!(event.new_state(), new_state);
            previous_state = new_state;
        }
        assert_eq!(turn.state(), next);

        let mut copied_history = turn.events().to_vec();
        copied_history.clear();
        assert_eq!(turn.events().len(), expected_states.len());
    }
}

#[test]
fn invalid_turn_transitions_leave_state_and_history_unchanged() {
    let cases: &[(&[TurnState], TurnState)] = &[
        (&[], TurnState::Pending),
        (&[], TurnState::Succeeded),
        (&[], TurnState::Failed),
        (&[TurnState::Running], TurnState::Pending),
        (&[TurnState::Running], TurnState::Running),
        (
            &[TurnState::Running, TurnState::Succeeded],
            TurnState::Pending,
        ),
        (
            &[TurnState::Running, TurnState::Succeeded],
            TurnState::Running,
        ),
        (
            &[TurnState::Running, TurnState::Succeeded],
            TurnState::Succeeded,
        ),
        (
            &[TurnState::Running, TurnState::Succeeded],
            TurnState::Failed,
        ),
        (
            &[TurnState::Running, TurnState::Succeeded],
            TurnState::Cancelled,
        ),
        (&[TurnState::Running, TurnState::Failed], TurnState::Pending),
        (&[TurnState::Running, TurnState::Failed], TurnState::Running),
        (
            &[TurnState::Running, TurnState::Failed],
            TurnState::Succeeded,
        ),
        (&[TurnState::Running, TurnState::Failed], TurnState::Failed),
        (
            &[TurnState::Running, TurnState::Failed],
            TurnState::Cancelled,
        ),
        (&[TurnState::Cancelled], TurnState::Pending),
        (&[TurnState::Cancelled], TurnState::Running),
        (&[TurnState::Cancelled], TurnState::Succeeded),
        (&[TurnState::Cancelled], TurnState::Failed),
        (&[TurnState::Cancelled], TurnState::Cancelled),
    ];

    for (prefix, invalid) in cases {
        let mut task = Task::new("A task");
        task.transition(TaskState::Running).unwrap();
        let turn_id = task.create_turn().unwrap();
        for state in *prefix {
            task.transition_turn(turn_id, *state).unwrap();
        }
        let turn = task.get_turn(turn_id).unwrap();
        let previous_state = turn.state();
        let previous_events = turn.events().to_vec();

        let error = task.transition_turn(turn_id, *invalid).unwrap_err();
        assert_eq!(
            error,
            TurnTransitionError::InvalidTransition {
                from: previous_state,
                to: *invalid,
            }
        );
        let turn = task.get_turn(turn_id).unwrap();
        assert_eq!(turn.state(), previous_state);
        assert_eq!(turn.events(), previous_events);
    }
}

#[test]
fn turns_keep_state_and_history_isolated_between_tasks() {
    let mut first_task = Task::new("First task");
    let mut second_task = Task::new("Second task");
    let first_task_id = first_task.id();
    let second_task_id = second_task.id();
    let first_turn_id = first_task.create_turn().unwrap();
    first_task.create_turn().unwrap();
    let other_turn_id = second_task.create_turn().unwrap();

    first_task.transition(TaskState::Running).unwrap();
    first_task
        .transition_turn(first_turn_id, TurnState::Running)
        .unwrap();

    assert_eq!(first_task.turns()[0].events()[0].task_id(), first_task_id);
    assert_eq!(first_task.turns()[0].events()[0].turn_id(), first_turn_id);
    assert!(first_task.turns()[1].events().is_empty());
    assert!(second_task.turns()[0].events().is_empty());
    assert!(first_task.get_turn(other_turn_id).is_none());
    assert!(second_task.get_turn(first_turn_id).is_none());
    assert_eq!(second_task.turns()[0].task_id(), second_task_id);
    assert_eq!(second_task.turns()[0].id(), other_turn_id);
}

#[test]
fn task_cancel_cancels_active_turns_before_task_and_preserves_terminal_turns() {
    let mut task = Task::new("A task");
    task.transition(TaskState::Running).unwrap();

    let pending_turn_id = task.create_turn().unwrap();
    let running_turn_id = task.create_turn().unwrap();
    let succeeded_turn_id = task.create_turn().unwrap();
    let failed_turn_id = task.create_turn().unwrap();
    let cancelled_turn_id = task.create_turn().unwrap();

    task.transition_turn(running_turn_id, TurnState::Running)
        .unwrap();
    task.transition_turn(succeeded_turn_id, TurnState::Running)
        .unwrap();
    task.transition_turn(succeeded_turn_id, TurnState::Succeeded)
        .unwrap();
    task.transition_turn(failed_turn_id, TurnState::Running)
        .unwrap();
    task.transition_turn(failed_turn_id, TurnState::Failed)
        .unwrap();
    task.transition_turn(cancelled_turn_id, TurnState::Cancelled)
        .unwrap();

    let task_events_before = task.events().to_vec();
    let succeeded_events_before = task.get_turn(succeeded_turn_id).unwrap().events().to_vec();
    let failed_events_before = task.get_turn(failed_turn_id).unwrap().events().to_vec();
    let cancelled_events_before = task.get_turn(cancelled_turn_id).unwrap().events().to_vec();

    task.cancel().unwrap();

    assert_eq!(task.state(), TaskState::Cancelled);
    assert_eq!(task.history().len(), 15);
    assert_eq!(
        task.history()[12].transition(),
        TaskHistoryTransition::Turn {
            turn_id: pending_turn_id,
            previous_state: TurnState::Pending,
            new_state: TurnState::Cancelled,
        }
    );
    assert_eq!(
        task.history()[13].transition(),
        TaskHistoryTransition::Turn {
            turn_id: running_turn_id,
            previous_state: TurnState::Running,
            new_state: TurnState::Cancelled,
        }
    );
    assert_eq!(
        task.history()[14].transition(),
        TaskHistoryTransition::Task {
            previous_state: TaskState::Running,
            new_state: TaskState::Cancelled,
        }
    );
    assert_eq!(task.history()[12].sequence(), 13);
    assert_eq!(task.history()[13].sequence(), 14);
    assert_eq!(task.history()[14].sequence(), 15);
    assert_eq!(task.events().len(), task_events_before.len() + 1);
    let task_event = task.events().last().unwrap();
    assert_eq!(task_event.task_id(), task.id());
    assert_eq!(task_event.sequence(), task_events_before.len() as u64 + 1);
    assert_eq!(task_event.previous_state(), TaskState::Running);
    assert_eq!(task_event.new_state(), TaskState::Cancelled);

    assert_eq!(
        task.turns()
            .iter()
            .map(|turn| turn.id())
            .collect::<Vec<_>>(),
        vec![
            pending_turn_id,
            running_turn_id,
            succeeded_turn_id,
            failed_turn_id,
            cancelled_turn_id,
        ]
    );
    for (turn_id, previous_state, previous_event_count) in [
        (pending_turn_id, TurnState::Pending, 0),
        (running_turn_id, TurnState::Running, 1),
    ] {
        let turn = task.get_turn(turn_id).unwrap();
        assert_eq!(turn.state(), TurnState::Cancelled);
        let event = turn.events().last().unwrap();
        assert_eq!(event.task_id(), task.id());
        assert_eq!(event.turn_id(), turn_id);
        assert_eq!(event.sequence(), previous_event_count + 1);
        assert_eq!(event.previous_state(), previous_state);
        assert_eq!(event.new_state(), TurnState::Cancelled);
    }

    assert_eq!(
        task.get_turn(succeeded_turn_id).unwrap().state(),
        TurnState::Succeeded
    );
    assert_eq!(
        task.get_turn(succeeded_turn_id).unwrap().events(),
        succeeded_events_before
    );
    assert_eq!(
        task.get_turn(failed_turn_id).unwrap().state(),
        TurnState::Failed
    );
    assert_eq!(
        task.get_turn(failed_turn_id).unwrap().events(),
        failed_events_before
    );
    assert_eq!(
        task.get_turn(cancelled_turn_id).unwrap().state(),
        TurnState::Cancelled
    );
    assert_eq!(
        task.get_turn(cancelled_turn_id).unwrap().events(),
        cancelled_events_before
    );
}

#[test]
fn session_cancellation_records_metadata_before_consistent_terminal_history() {
    let mut session = TaskSession::new();
    let (task_id, turn_id) = running_turn(&mut session);
    let activity = [
        TurnActivitySummary::FileRead { bytes_read: 16 },
        TurnActivitySummary::FileCreated { bytes_written: 15 },
        TurnActivitySummary::Cancelled,
    ];

    session
        .cancel_turn_with_activity(task_id, turn_id, &activity)
        .unwrap();

    let task = session.get_task(task_id).unwrap();
    let turn = task.get_turn(turn_id).unwrap();
    assert_eq!(task.state(), TaskState::Cancelled);
    assert_eq!(turn.state(), TurnState::Cancelled);
    assert_eq!(turn.outcome(), None);
    assert_eq!(turn.activity_history(), activity);
    assert_eq!(
        task.activity_history()
            .iter()
            .map(|event| event.summary())
            .collect::<Vec<_>>(),
        activity
    );
    assert_eq!(
        task.history()[task.history().len() - 2].transition(),
        TaskHistoryTransition::Turn {
            turn_id,
            previous_state: TurnState::Running,
            new_state: TurnState::Cancelled,
        }
    );
    assert_eq!(
        task.history().last().unwrap().transition(),
        TaskHistoryTransition::Task {
            previous_state: TaskState::Running,
            new_state: TaskState::Cancelled,
        }
    );
}

#[test]
fn task_cancel_cancels_pending_turns_of_a_pending_task() {
    let mut task = Task::new("A pending task");
    let first_turn_id = task.create_turn().unwrap();
    let second_turn_id = task.create_turn().unwrap();
    let task_id = task.id();

    task.cancel().unwrap();

    assert_eq!(task.state(), TaskState::Cancelled);
    assert_eq!(task.events().len(), 1);
    assert_eq!(task.events()[0].task_id(), task_id);
    assert_eq!(task.events()[0].sequence(), 1);
    assert_eq!(task.events()[0].previous_state(), TaskState::Pending);
    assert_eq!(task.events()[0].new_state(), TaskState::Cancelled);
    assert_eq!(task.turns()[0].id(), first_turn_id);
    assert_eq!(task.turns()[1].id(), second_turn_id);
    for (sequence, turn_id) in [(1, first_turn_id), (1, second_turn_id)] {
        let turn = task.get_turn(turn_id).unwrap();
        assert_eq!(turn.state(), TurnState::Cancelled);
        assert_eq!(turn.events().len(), 1);
        assert_eq!(turn.events()[0].task_id(), task_id);
        assert_eq!(turn.events()[0].turn_id(), turn_id);
        assert_eq!(turn.events()[0].sequence(), sequence);
        assert_eq!(turn.events()[0].previous_state(), TurnState::Pending);
        assert_eq!(turn.events()[0].new_state(), TurnState::Cancelled);
    }
}

#[test]
fn task_cancel_succeeds_for_tasks_without_turns() {
    for initial_state in [TaskState::Pending, TaskState::Running] {
        let mut task = Task::new("A task without turns");
        if initial_state == TaskState::Running {
            task.transition(TaskState::Running).unwrap();
        }

        task.cancel().unwrap();

        assert_eq!(task.state(), TaskState::Cancelled);
        assert_eq!(
            task.events().last().unwrap().previous_state(),
            initial_state
        );
        assert_eq!(
            task.events().last().unwrap().new_state(),
            TaskState::Cancelled
        );
        assert!(task.turns().is_empty());
    }
}

#[test]
fn task_cancel_rejects_terminal_tasks_without_mutating_task_or_turn_history() {
    for (terminal_state, turn_terminal_state) in [
        (TaskState::Succeeded, TurnState::Succeeded),
        (TaskState::Failed, TurnState::Failed),
        (TaskState::Cancelled, TurnState::Cancelled),
    ] {
        let mut task = Task::new("A terminal task");
        let active_turn_id = task.create_turn().unwrap();
        if terminal_state == TaskState::Cancelled {
            task.cancel().unwrap();
        } else {
            task.transition(TaskState::Running).unwrap();
            task.transition_turn(active_turn_id, TurnState::Running)
                .unwrap();
            task.transition_turn(active_turn_id, turn_terminal_state)
                .unwrap();
            task.transition(terminal_state).unwrap();
        }

        let task_state_before = task.state();
        let task_events_before = task.events().to_vec();
        let turn_state_before = task.get_turn(active_turn_id).unwrap().state();
        let turn_events_before = task.get_turn(active_turn_id).unwrap().events().to_vec();

        let error = task.cancel().unwrap_err();

        assert_eq!(error.from(), terminal_state);
        assert_eq!(error.to(), TaskState::Cancelled);
        assert_eq!(error.blocking_turn(), None);
        assert!(error.to_string().contains("cannot transition task"));
        assert_eq!(task.state(), task_state_before);
        assert_eq!(task.events(), task_events_before);
        let turn = task.get_turn(active_turn_id).unwrap();
        assert_eq!(turn.state(), turn_state_before);
        assert_eq!(turn.events(), turn_events_before);
    }
}
