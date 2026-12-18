#![cfg(all(
    feature = "runtime-host",
    any(target_os = "linux", target_os = "macos")
))]

use rejentt::task_lifecycle::{TaskSession, TaskState};
use std::fs;
use std::process::Command;

#[test]
fn native_shell_inspects_a_saved_checkpoint_without_rendering_or_resuming() {
    let workspace = tempfile::tempdir().unwrap();
    let mut session = TaskSession::new_in_workspace(workspace.path()).unwrap();
    let task = session.create_task("do not expose the goal");
    task.transition(TaskState::Running).unwrap();
    let task_id = task.id();
    let file = workspace.path().join("saved task.json");
    let data = session.export_checkpoint().unwrap();
    fs::write(&file, &data).unwrap();
    let binary = env!("CARGO_BIN_EXE_rejentt-opentui-shell");
    let output = Command::new(binary)
        .current_dir(workspace.path())
        .args(["--inspect-checkpoint", "saved task.json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        format!(
            "Session ID: {}\nTask ID: {task_id}\nRecorded state: running (saved; not resumed)\n",
            session.id()
        )
        .as_bytes()
    );
    assert_eq!(fs::read(&file).unwrap(), data);
    let foreign = tempfile::tempdir().unwrap();
    let denied = Command::new(binary)
        .current_dir(foreign.path())
        .arg("--inspect-checkpoint")
        .arg(&file)
        .output()
        .unwrap();
    assert!(!denied.status.success() && denied.stdout.is_empty());
    assert_eq!(fs::read(&file).unwrap(), data);
}
