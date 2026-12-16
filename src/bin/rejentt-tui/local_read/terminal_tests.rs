use super::*;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// Exercise the normal session worker without giving the test binary a hosted transport.
// Emit only fixed receipt labels, never the actual draft or configuration.
pub(super) fn capture_session_turn(
    _workspace: &LocalReadWorkspace,
    route: &rejentt::frontend::session_model::SessionModelRoute,
    goal: &str,
    _events: &mut dyn Write,
    _cancellation: &LocalReadCancellation,
) -> io::Result<rejentt::cli::TuiSessionTurn> {
    let receipt = match (route.provider.as_str(), route.model.as_str(), goal) {
        ("openai", "gpt-4.1", "abXcd") => "palette\n",
        ("openai", "gpt-4.1", "X") => "slash\n",
        _ => "unexpected\n",
    };
    io::stderr().write_all(receipt.as_bytes())?;
    Err(io::Error::other("dispatch captured without a provider"))
}

#[test]
#[ignore = "run through the synthetic provider PTY smoke script"]
fn selected_session_dispatch_fixture() {
    let workspace = LocalReadWorkspace::capture(&std::env::current_dir().unwrap()).unwrap();
    assert_eq!(
        crate::run_interactive(Some(crate::EventInput::SessionChat(workspace))).unwrap(),
        std::process::ExitCode::SUCCESS
    );
}

pub(super) const BLOCKED_CHILD: &str = "REJENTT_TEST_LOCAL_READ_BLOCKED_CHILD";
pub(super) const PENDING_PATH: &str = "pending.txt";
const WARMUP_PATHS: [&str; 2] = ["first.txt", "second.txt"];

pub(super) fn release_path(name: &str) -> Option<String> {
    (name == PENDING_PATH || WARMUP_PATHS.contains(&name)).then(|| format!("release-{name}"))
}

#[test]
fn shutdown_restores_pty_while_local_worker_is_pending() {
    exercise_local_control(
        "local_read::terminal_tests::shutdown_restores_pty_while_local_worker_is_pending",
        LocalControl::Signal,
    );
}

#[test]
fn ctrl_c_cancels_one_local_task_and_allows_the_next() {
    exercise_local_control(
        "local_read::terminal_tests::ctrl_c_cancels_one_local_task_and_allows_the_next",
        LocalControl::Cancel,
    );
}

#[test]
fn resize_keeps_local_activity_and_cancel_hint_while_worker_is_pending() {
    exercise_local_control(
        "local_read::terminal_tests::resize_keeps_local_activity_and_cancel_hint_while_worker_is_pending",
        LocalControl::Resize,
    );
}

#[test]
fn local_completion_does_not_pull_a_pinned_reader_to_the_tail() {
    exercise_local_control(
        "local_read::terminal_tests::local_completion_does_not_pull_a_pinned_reader_to_the_tail",
        LocalControl::Scrollback,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalControl {
    Signal,
    Cancel,
    Resize,
    Scrollback,
}

fn exercise_local_control(name: &str, control: LocalControl) {
    let cancel = control == LocalControl::Cancel;
    if std::env::var_os(BLOCKED_CHILD).is_some() {
        let workspace = LocalReadWorkspace::capture(&std::env::current_dir().unwrap()).unwrap();
        let code = crate::run_interactive(Some(crate::EventInput::LocalRead(workspace))).unwrap();
        let expected = if control == LocalControl::Signal {
            std::process::ExitCode::from(143)
        } else {
            std::process::ExitCode::SUCCESS
        };
        std::process::exit(if code == expected { 0 } else { 1 });
    }

    let (mut master_fd, mut slave_fd) = (-1, -1);
    // SAFETY: the descriptor slots are valid and all optional pointers are null.
    let opened = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(opened, 0, "openpty: {}", io::Error::last_os_error());
    // SAFETY: successful openpty returned two distinct, owned descriptors.
    let (mut master, slave) =
        unsafe { (File::from_raw_fd(master_fd), File::from_raw_fd(slave_fd)) };
    for fd in [master_fd, slave_fd] {
        // SAFETY: both descriptors are live for the duration of the test.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
    }
    let (rows, cols) = if control == LocalControl::Scrollback {
        (9, 32)
    } else {
        (24, 80)
    };
    set_pty_size(slave_fd, rows, cols).unwrap();
    let mode = || {
        let mut t = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: tcgetattr writes the initialized termios into writable storage on success.
        unsafe {
            assert_eq!(libc::tcgetattr(slave_fd, t.as_mut_ptr()), 0);
            t.assume_init()
        }
    };
    let before = mode();
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join(PENDING_PATH), "not rendered").unwrap();
    if cancel {
        std::fs::write(temp.path().join("next.txt"), "not rendered either").unwrap();
    }
    if control == LocalControl::Scrollback {
        for name in WARMUP_PATHS {
            std::fs::write(temp.path().join(name), "not rendered either").unwrap();
        }
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--quiet", "--exact", name])
        .current_dir(temp.path())
        .env(
            BLOCKED_CHILD,
            match control {
                LocalControl::Cancel => "cancel-before-bind",
                LocalControl::Scrollback => "release-after-activity",
                LocalControl::Signal | LocalControl::Resize => "after-activity",
            },
        )
        .env("TERM", "xterm-256color")
        .env(
            "REJENTT_TUI_REDUCED_MOTION",
            if matches!(control, LocalControl::Resize | LocalControl::Scrollback) {
                "1"
            } else {
                "0"
            },
        )
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave.try_clone().unwrap()))
        .spawn()
        .unwrap();
    let result = (|| -> io::Result<()> {
        if control == LocalControl::Scrollback {
            exercise_scrollback(&mut master, temp.path())?;
        } else {
            wait_for_bytes(&mut master, b"local")?;
            write!(master, "{PENDING_PATH}\r")?;
        }
        if control != LocalControl::Scrollback && cancel {
            // The worker waits before the task starts. Ctrl+C queues one
            // request; the real host handles it when the TaskSession binds.
            wait_for_markers(&mut master, &[b"starting", b"Ctrl+C:"])?;
            master.write_all(b"\x03")?;
            wait_for_bytes(&mut master, b"cancelled")?;
            // The fixture delays only the first path. The same PTY can
            // submit a real new read, without the first task's cancel flag.
            master.write_all(b"next.txt\r")?;
            wait_for_markers(&mut master, &[b"[Cancelled]", b"[File", b"succeeded"])?;
            master.write_all(b"\x1b")?;
        } else if control == LocalControl::Resize {
            // Reduced motion must keep a real running status and the
            // activity visible without drawing the colored working dot.
            wait_for_markers_without(&mut master, &[b"[File", b"running"], "●".as_bytes())?;
            for (rows, cols, cancel_hint, exit_hint) in [
                (
                    9,
                    32,
                    b"\x1b[9;9Hcancel".as_slice(),
                    b"\x1b[9;18HEsc:".as_slice(),
                ),
                (
                    24,
                    80,
                    b"\x1b[23;10Hcancel".as_slice(),
                    b"\x1b[23;19HEsc:".as_slice(),
                ),
            ] {
                set_pty_size(slave_fd, rows, cols)?;
                // The test child does not own the PTY's foreground process group.
                // SAFETY: the child is live and owned by this test.
                if unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGWINCH) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                // Spaces can be cursor jumps in the backend's output.
                // Require a fresh clear and both hints at the new row,
                // not just words left over in bytes from the prior frame.
                wait_for_markers_without(
                    &mut master,
                    &[
                        b"\x1b[2J",
                        b"[File",
                        b"read]",
                        b"running",
                        cancel_hint,
                        exit_hint,
                    ],
                    "●".as_bytes(),
                )?;
            }
            // The worker is still held before reporting a terminal result.
            // The request belongs on the status row even if its transcript
            // line is not visible, and Escape remains available.
            master.write_all(b"\x03")?;
            // The unchanged 'n' in column 4 is not emitted in a diff.
            wait_for_markers(&mut master, &[b"\x1b[21;2H", b"\x1b[21;5Hcelling"])?;
            master.write_all(b"\x1b")?;
        } else if control == LocalControl::Signal {
            // The real task host read a file, but its sink has not returned.
            // The pilot must still show the activity and remain exitable.
            wait_for_markers(&mut master, &[b"running", b"[File", "●".as_bytes()])?;
            // A later repaint while the same host task is still running
            // changes the dot's appearance without rewriting its label.
            wait_for_bytes(&mut master, "●".as_bytes())?;
            // SAFETY: child is still owned by the test and has installed the handler.
            if unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        wait_for_bytes(&mut master, b"\x1b[?1049l")?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("local pilot child failed"))
                };
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(
                    "local pilot waited for the worker on exit",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.unwrap();
    #[cfg(target_os = "macos")]
    {
        // macOS may set PENDIN until its next empty-input queue inspection.
        let mut available: libc::c_int = -1;
        // SAFETY: live PTY; FIONREAD writes one int without consuming input.
        assert_eq!(
            unsafe { libc::ioctl(slave_fd, libc::FIONREAD, &raw mut available) },
            0
        );
        assert_eq!(available, 0);
    }
    let after = mode();
    assert_eq!(
        (
            after.c_iflag,
            after.c_oflag,
            after.c_cflag,
            after.c_lflag,
            after.c_cc
        ),
        (
            before.c_iflag,
            before.c_oflag,
            before.c_cflag,
            before.c_lflag,
            before.c_cc
        )
    );
}

/// The scroll test observes the painted terminal, not particular byte runs
/// from Ratatui's diff writer. Previously painted text may be retained or
/// patched one cell at a time. Text, geometry, and key behavior stay strict.
fn exercise_scrollback(master: &mut File, workspace: &std::path::Path) -> io::Result<()> {
    let mut screen = ScrollScreen::default();
    screen.wait(master, "startup", |s| s.body_has("Rejentt local read"))?;
    for path in WARMUP_PATHS {
        write!(master, "{path}\r")?;
        screen.wait(master, "warm-up read actually running", |s| {
            s.read_running(path)
        })?;
        std::fs::write(workspace.join(release_path(path).unwrap()), b"")?;
        screen.wait(master, "warm-up completion", |s| s.status_is("succeeded"))?;
    }
    write!(master, "{PENDING_PATH}\r")?;
    screen.wait(master, "pending read actually running", |s| {
        s.read_running(PENDING_PATH)
    })?;
    master.write_all(b"\x1b[1;5H")?;
    screen.wait(master, "pinned first turn", |s| {
        s.row_is(0, "You: first.txt")
    })?;

    std::fs::write(workspace.join(release_path(PENDING_PATH).unwrap()), b"")?;
    screen.wait(master, "local read completion", |s| {
        s.status_is("succeeded")
    })?;
    if !screen.row_is(0, "You: first.txt") {
        return Err(io::Error::other(format!(
            "local completion moved the pinned reader: {:?}",
            screen.rows()
        )));
    }

    master.write_all(b"\x1b[1;5F")?;
    screen.wait(master, "explicitly returned to the latest turn", |s| {
        s.row_is(0, "You: second.txt") && s.body_has("You: pending.txt")
    })?;
    master.write_all(b"\x1b")
}

const SCROLL_ROWS: usize = 9;
const SCROLL_COLS: usize = 32;
const SCROLL_STATUS: usize = 6;

struct ScrollScreen {
    cells: [[u8; SCROLL_COLS]; SCROLL_ROWS],
    x: usize,
    y: usize,
    escape: Vec<u8>,
    utf8_left: usize,
}

impl Default for ScrollScreen {
    fn default() -> Self {
        Self {
            cells: [[b' '; SCROLL_COLS]; SCROLL_ROWS],
            x: 0,
            y: 0,
            escape: Vec::new(),
            utf8_left: 0,
        }
    }
}

impl ScrollScreen {
    fn rows(&self) -> Vec<String> {
        self.cells
            .iter()
            .map(|r| String::from_utf8_lossy(r).into_owned())
            .collect()
    }

    fn row_is(&self, row: usize, text: &str) -> bool {
        std::str::from_utf8(&self.cells[row])
            .unwrap_or_default()
            .trim()
            == text
    }

    fn body_has(&self, text: &str) -> bool {
        self.cells[..SCROLL_STATUS]
            .iter()
            .any(|row| std::str::from_utf8(row).is_ok_and(|row| row.contains(text)))
    }

    fn status_is(&self, text: &str) -> bool {
        self.row_is(SCROLL_STATUS, text)
    }

    fn read_running(&self, path: &str) -> bool {
        let prompt = format!("You: {path}");
        self.status_is("running")
            && (0..SCROLL_STATUS).any(|y| {
                self.row_is(y, &prompt)
                    && self.cells[y + 1..SCROLL_STATUS].iter().any(|line| {
                        std::str::from_utf8(line).is_ok_and(|line| line.contains("[File read]"))
                    })
            })
    }

    fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == 0x1b {
                self.escape.clear();
                self.escape.push(b);
                self.utf8_left = 0;
                continue;
            }
            if !self.escape.is_empty() {
                self.escape.push(b);
                if self.escape.len() == 2 && b != b'[' {
                    self.escape.clear();
                } else if self.escape.len() > 2 && (0x40..=0x7e).contains(&b) {
                    let encoded = std::mem::take(&mut self.escape);
                    self.csi(&encoded[2..encoded.len() - 1], b);
                }
                continue;
            }
            if self.utf8_left > 0 && (0x80..=0xbf).contains(&b) {
                self.utf8_left -= 1;
                continue;
            }
            self.utf8_left = 0;
            match b {
                b'\r' => self.x = 0,
                b'\n' => self.y = (self.y + 1).min(SCROLL_ROWS - 1),
                0x20..=0x7e => self.cell(b),
                0xc2..=0xdf | 0xe0..=0xef | 0xf0..=0xf4 => {
                    // Fixture markers are ASCII; the one-column prompt glyph
                    // still occupies its cell. Keep split UTF-8 off the grid.
                    self.cell(b'?');
                    self.utf8_left = b.leading_ones() as usize - 1;
                }
                _ => {}
            }
        }
    }

    fn cell(&mut self, b: u8) {
        if let Some(cell) = self.cells[self.y].get_mut(self.x) {
            *cell = b;
            self.x += 1;
        }
    }

    fn csi(&mut self, params: &[u8], action: u8) {
        if params == b"?1049" && action == b'h' {
            self.cells.fill([b' '; SCROLL_COLS]);
            self.x = 0;
            self.y = 0;
            return;
        }
        let mut fields = params.split(|&b| b == b';').map(|bytes| {
            std::str::from_utf8(bytes)
                .ok()
                .and_then(|field| field.parse::<usize>().ok())
                .unwrap_or(0)
        });
        let first = fields.next().unwrap_or(0);
        let step = first.max(1);
        match action {
            b'H' | b'f' => {
                self.y = (step - 1).min(SCROLL_ROWS - 1);
                self.x = fields
                    .next()
                    .unwrap_or(1)
                    .saturating_sub(1)
                    .min(SCROLL_COLS - 1);
            }
            b'J' if first == 2 => self.cells.fill([b' '; SCROLL_COLS]),
            b'K' if first == 0 => self.cells[self.y][self.x..].fill(b' '),
            b'K' if first == 2 => self.cells[self.y].fill(b' '),
            b'C' => self.x = self.x.saturating_add(step).min(SCROLL_COLS),
            b'D' => self.x = self.x.saturating_sub(step),
            // SGR, cursor visibility and bracketed paste do not paint cells.
            _ => {}
        }
    }

    fn wait(
        &mut self,
        master: &mut File,
        phase: &str,
        mut expected: impl FnMut(&Self) -> bool,
    ) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut buf = [0; 4096];
        loop {
            if expected(self) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            let mut fd = libc::pollfd {
                fd: master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: fd points to the one initialized pollfd for this live master.
            let ready = unsafe { libc::poll(&mut fd, 1, 50) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if ready == 0 {
                continue;
            }
            let bytes = master.read(&mut buf)?;
            if bytes == 0 {
                break;
            }
            self.feed(&buf[..bytes]);
        }
        Err(io::Error::other(format!(
            "timeout waiting for {phase}: {:?}",
            self.rows()
        )))
    }
}

#[test]
fn scroll_screen_tracks_fragmented_paint_and_retained_read_activity() {
    let mut screen = ScrollScreen::default();
    screen.feed(b"\x1b[?1049h\x1b[5;1HYou: pending.txt\x1b[6;1HRejentt: [Fi");
    screen.feed(b"le read]\x1b[7;");
    screen.feed(b"2Hstarting");
    assert!(!screen.read_running("pending.txt"));

    // 'running' and the existing '[File read]' need never both occur in
    // one byte window: running itself can be emitted in separate patches.
    screen.feed(b"\x1b[7;2Hrunni\x1b[7;7Hng  ");
    assert!(screen.read_running("pending.txt"));
    assert!(!screen.read_running("second.txt"));

    screen.feed(b"\x1b[1;1HYou: first.txt\x1b[7;2Hsucceeded");
    assert!(screen.row_is(0, "You: first.txt"));
    assert!(screen.status_is("succeeded"));
    screen.feed(b"\x1b[1;6Hsecond.txt\x1b[5;6Hpend\x1b[5;10Hing.txt");
    assert!(screen.row_is(0, "You: second.txt"));
    assert!(screen.body_has("You: pending.txt"));
}

fn set_pty_size(slave_fd: libc::c_int, ws_row: u16, ws_col: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row,
        ws_col,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: size points to an initialized winsize and slave_fd is a live PTY.
    if unsafe { libc::ioctl(slave_fd, libc::TIOCSWINSZ, &size) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn wait_for_bytes(master: &mut File, marker: &[u8]) -> io::Result<()> {
    wait_for_markers(master, &[marker])
}

fn wait_for_markers(master: &mut File, markers: &[&[u8]]) -> io::Result<()> {
    wait_for_output(master, markers, None)
}

fn wait_for_markers_without(
    master: &mut File,
    markers: &[&[u8]],
    forbidden: &[u8],
) -> io::Result<()> {
    wait_for_output(master, markers, Some(forbidden))
}

fn wait_for_output(
    master: &mut File,
    markers: &[&[u8]],
    forbidden: Option<&[u8]>,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut collected = Vec::new();
    let mut buf = [0; 4096];
    while Instant::now() < deadline && collected.len() < 32768 {
        let mut fd = libc::pollfd {
            fd: master.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd points to a single pollfd for the live master.
        let ready = unsafe { libc::poll(&mut fd, 1, 50) };
        if ready < 0 {
            return Err(io::Error::last_os_error());
        }
        if ready == 0 {
            continue;
        }
        let received = master.read(&mut buf)?;
        if received == 0 {
            break;
        }
        collected.extend_from_slice(&buf[..received]);
        if forbidden.is_some_and(|forbidden| {
            collected
                .windows(forbidden.len())
                .any(|bytes| bytes == forbidden)
        }) {
            return Err(io::Error::other(
                "unexpected working dot with reduced motion",
            ));
        }
        if markers.iter().all(|marker| {
            collected
                .windows(marker.len())
                .any(|bytes| bytes == *marker)
        }) {
            return Ok(());
        }
    }
    Err(io::Error::other(format!(
        "timeout waiting for {:?}",
        markers
            .iter()
            .map(|marker| String::from_utf8_lossy(marker))
            .collect::<Vec<_>>()
    )))
}
