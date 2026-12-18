use std::io::{self, IsTerminal};

fn main() {
    #[cfg(all(
        feature = "opentui-launcher",
        any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )
    ))]
    {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let viewer = args
            .first()
            .is_some_and(|arg| arg == "--inspect-checkpoint")
            || (args.first().is_some_and(|arg| arg == "--take-terminal")
                && args.get(1).is_some_and(|arg| {
                    arg == "--view-events-fd"
                        || arg == "--follow-events-fd"
                        || arg == "--read-local"
                        || arg == "--chat"
                        || arg == "--pick-model"
                }));
        if viewer {
            if let Err(error) = launch_chat("rejentt-tui", &args, None) {
                eprintln!("rejentt: {error}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args_os().len() == 1
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal()
    {
        if let Err(error) = open_chat() {
            eprintln!("rejentt: {error}");
            std::process::exit(if error.kind() == io::ErrorKind::Unsupported {
                2
            } else {
                1
            });
        }
    }
    std::process::exit(rejentt::cli::run());
}

#[cfg(all(
    feature = "opentui-launcher",
    any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )
))]
fn open_chat() -> io::Result<()> {
    launch_chat("rejentt-tui", &["--runtime-chat"], None)
}

#[cfg(all(
    feature = "tui",
    any(target_os = "linux", target_os = "macos"),
    not(all(
        feature = "opentui-launcher",
        any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )
    ))
))]
fn open_chat() -> io::Result<()> {
    launch_chat(
        "rejentt-tui",
        &["--take-terminal", "--chat"],
        Some(std::env::current_dir()?),
    )
}

#[cfg(any(
    all(feature = "tui", any(target_os = "linux", target_os = "macos")),
    all(
        feature = "opentui-launcher",
        any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )
    )
))]
fn launch_chat(
    binary: &str,
    args: &[impl AsRef<std::ffi::OsStr>],
    workspace: Option<std::path::PathBuf>,
) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    let exe = std::env::current_exe()?;
    let tui = exe.with_file_name(binary);
    // Only the installed sibling is eligible. Never look for a program in
    // PATH or in the workspace, and retain the native process/signal lifecycle.
    let mut command = Command::new(tui);
    command.args(args);
    if let Some(workspace) = workspace {
        command.arg(workspace);
    }
    let error = command.exec();
    Err(io::Error::new(
        error.kind(),
        format!("could not open interactive chat with the installed {binary}: {error}"),
    ))
}

#[cfg(all(
    not(feature = "tui"),
    any(target_os = "linux", target_os = "macos"),
    not(all(
        feature = "opentui-launcher",
        any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )
    ))
))]
fn open_chat() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this build has no interactive chat; install a CLI/TUI bundle or use rejentt --help",
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_chat() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "interactive chat is not available on this platform; use rejentt --help",
    ))
}
