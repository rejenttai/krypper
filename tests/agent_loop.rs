use rejentt::agent_loop::{
    run_goal_turn, run_goal_turn_with_budget, BoundedDecisionSource, DecisionFailureCode,
    GoalTurnError, GoalTurnStopReason, WorkspaceAction, WorkspaceObservation,
};
use rejentt::task_lifecycle::{
    TaskHistoryTransition, TaskSession, TaskState, TurnActivityAction, TurnActivitySummary,
    TurnOutcome, TurnState, WorkspaceReadError, WorkspaceSearchLocation, WorkspaceWriteError,
};
#[path = "../src/test_support.rs"]
mod test_support;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use test_support::{with_current_dir, TempDir};
use uuid::Uuid;

const MAX_FILE_SIZE: usize = 1024 * 1024;

fn running_turn(session: &mut TaskSession, goal: &str) -> (Uuid, Uuid) {
    let task = session.create_task(goal);
    task.transition(TaskState::Running).unwrap();
    let task_id = task.id();
    let turn_id = task.create_turn().unwrap();
    task.transition_turn(turn_id, TurnState::Running).unwrap();
    (task_id, turn_id)
}

fn run_single_action(
    workspace: &Path,
    action: WorkspaceAction,
) -> (
    Result<rejentt::agent_loop::GoalTurnResult, GoalTurnError>,
    TaskSession,
    Uuid,
    Uuid,
) {
    let mut session = TaskSession::new();
    let (task_id, turn_id) = with_current_dir(workspace, || {
        running_turn(&mut session, "Test a workspace action")
    });
    let mut decisions = move |_: &str| action.clone();
    let result = with_current_dir(workspace, || {
        run_goal_turn(
            &mut session,
            task_id,
            turn_id,
            "Test a workspace action",
            &mut decisions,
        )
    });
    (result, session, task_id, turn_id)
}

#[path = "agent_loop/composition.rs"]
mod composition;
#[path = "agent_loop/reads.rs"]
mod reads;
#[path = "agent_loop/search.rs"]
mod search;
#[path = "agent_loop/turn_control.rs"]
mod turn_control;
#[path = "agent_loop/workspace_changes.rs"]
mod workspace_changes;
