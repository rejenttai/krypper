#[path = "task_lifecycle/checkpoint.rs"]
mod checkpoint;
#[path = "task_lifecycle/task_transitions.rs"]
mod task_transitions;
#[path = "task_lifecycle/turn_transitions.rs"]
mod turn_transitions;
#[path = "task_lifecycle/workspace_access.rs"]
mod workspace_access;
#[path = "task_lifecycle/workspace_mutations.rs"]
mod workspace_mutations;
#[path = "task_lifecycle/workspace_sessions.rs"]
mod workspace_sessions;

use rejentt::agent_loop::{
    run_goal_turn_with_budget, GoalTurnStopReason, WorkspaceAction, WorkspaceObservation,
};
use rejentt::task_lifecycle::{
    Task, TaskEvent, TaskHistoryEvent, TaskHistoryTransition, TaskSession,
    TaskSessionWorkspaceErrorKind, TaskState, TurnActivitySummary, TurnCompletionError, TurnEvent,
    TurnOutcome, TurnState, TurnTransitionError, WorkspaceListError, WorkspaceReadError,
    WorkspaceReplaceError, WorkspaceSearchLocation, WorkspaceWriteError,
};
#[path = "../src/test_support.rs"]
mod test_support;
use std::fs;
use std::path::{Path, PathBuf};
use test_support::{with_current_dir, CurrentDirGuard, TempDir};
use uuid::Uuid;

fn running_turn(session: &mut TaskSession) -> (Uuid, Uuid) {
    let task = session.create_task("Read a workspace file");
    task.transition(TaskState::Running).unwrap();
    let task_id = task.id();
    let turn_id = task.create_turn().unwrap();
    task.transition_turn(turn_id, TurnState::Running).unwrap();
    (task_id, turn_id)
}

fn running_turn_in(session: &mut TaskSession, workspace: &Path) -> (Uuid, Uuid) {
    with_current_dir(workspace, || running_turn(session))
}

type TurnSnapshot = (Uuid, TurnState, Option<TurnOutcome>, Vec<TurnEvent>);
type TaskSnapshot = (
    Uuid,
    TaskState,
    Vec<TaskEvent>,
    Vec<TaskHistoryEvent>,
    Vec<TurnSnapshot>,
);

fn lifecycle_snapshot(session: &TaskSession) -> Vec<TaskSnapshot> {
    session
        .list_tasks()
        .iter()
        .map(|task| {
            (
                task.id(),
                task.state(),
                task.events().to_vec(),
                task.history().to_vec(),
                task.turns()
                    .iter()
                    .map(|turn| {
                        (
                            turn.id(),
                            turn.state(),
                            turn.outcome().cloned(),
                            turn.events().to_vec(),
                        )
                    })
                    .collect(),
            )
        })
        .collect()
}
