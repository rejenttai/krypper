#![cfg(windows)]

use std::process::Command;

#[test]
fn danger_full_access_without_a_console_stops_before_provider_startup() {
    let output = Command::new(env!("CARGO_BIN_EXE_rejentt"))
        .args([
            "task",
            "--no-config",
            "--provider",
            "ollama",
            "--model",
            "llama3",
            "--goal",
            "print a harmless line",
            "--max-actions",
            "1",
            "--sandbox-mode",
            "danger-full-access",
        ])
        .output()
        .expect("start Rejentt CLI");

    assert!(!output.status.success());
    let output = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.contains("no controlling terminal is available"),
        "expected a closed terminal-confirmation failure, got: {output}"
    );
    assert!(
        !output.contains("connection refused"),
        "provider startup must not happen before the trusted confirmation"
    );
}
