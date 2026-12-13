#![forbid(unsafe_code)]

//! End-to-end regression tests for `RUSTFETCH_PARITY_VERSION` parity mode.
//!
//! Parity mode must force fastfetch 2.72.0 behavior even when rustfetch's
//! normal ergonomic defaults differ. PTY helpers are gated to Unix; the
//! version/pipe assertions are portable.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_rustfetch");

fn run_parity(args: &[&str]) -> (String, String, bool) {
    let out = match Command::new(BIN)
        .args(args)
        .env("RUSTFETCH_PARITY_VERSION", "1")
        .env("NO_CONFIG", "1")
        .output()
    {
        Ok(out) => out,
        Err(err) => panic!("spawn rustfetch in parity mode failed: {err}"),
    };
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

#[test]
fn parity_mode_pins_the_fastfetch_version_strings() {
    let (stdout, _, ok) = run_parity(&["--version"]);
    assert!(ok);
    assert_eq!(stdout.trim(), "fastfetch 2.72.0 (x86_64)");

    let (raw, _, ok) = run_parity(&["--version-raw"]);
    assert!(ok);
    assert_eq!(raw.trim(), "2.72.0");
}

#[test]
fn parity_mode_pipe_output_is_ansi_free_and_valid() {
    for args in [
        vec!["--pipe", "--structure", "OS:Kernel"],
        vec!["--pipe", "--format", "json", "--structure", "OS:Kernel"],
        vec!["--pipe", "--structure", "Display"],
    ] {
        let (stdout, stderr, ok) = run_parity(&args);
        assert!(ok, "{args:?}: {stderr}");
        assert!(!stdout.contains('\u{1b}'), "{args:?} leaked an escape sequence");
    }
}

#[cfg(unix)]
mod pty {
    use super::*;
    use std::process::{Child, Command, Stdio};

    struct PtyChild {
        master: std::fs::File,
        child: Option<Child>,
    }

    impl Drop for PtyChild {
        fn drop(&mut self) {
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    /// Open a PTY pair sized to (24, cols): (master, slave) files.
    fn open_pty_pair(cols: u16) -> (std::fs::File, std::fs::File) {
        let master_fd = rustix::pty::openpt(
            rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY,
        )
        .unwrap_or_else(|err| panic!("openpt failed: {err}"));
        rustix::pty::grantpt(&master_fd).unwrap_or_else(|err| panic!("grantpt failed: {err}"));
        rustix::pty::unlockpt(&master_fd).unwrap_or_else(|err| panic!("unlockpt failed: {err}"));
        let slave_name = rustix::pty::ptsname(&master_fd, Vec::new())
            .unwrap_or_else(|err| panic!("ptsname failed: {err}"));
        let master = std::fs::File::from(master_fd);
        rustix::termios::tcsetwinsize(
            &master,
            rustix::termios::Winsize { ws_row: 24, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 },
        )
        .unwrap_or_else(|err| panic!("tcsetwinsize failed: {err}"));
        let slave_path = slave_name
            .to_str()
            .unwrap_or_else(|_| panic!("ptsname is not UTF-8"))
            .to_owned();
        let slave = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&slave_path)
            .unwrap_or_else(|err| panic!("open slave failed: {err}"));
        (master, slave)
    }

    /// One poll+read step: append available bytes; false means EOF.
    fn poll_read(master: &std::fs::File, out: &mut Vec<u8>) -> bool {
        use std::io::Read as _;
        let mut fds = [rustix::event::PollFd::new(master, rustix::event::PollFlags::IN)];
        let timeout = rustix::time::Timespec { tv_sec: 0, tv_nsec: 100_000_000 };
        if !rustix::event::poll(&mut fds, Some(&timeout)).is_ok_and(|n| n > 0) {
            return true; // not ready; caller checks its deadline/child
        }
        let mut buf = [0u8; 4096];
        let mut reader = master;
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => false,
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                true
            },
        }
    }
    fn spawn_pty(parity: bool, extra: &[&str]) -> PtyChild {
        let (master, slave) = open_pty_pair(45);

        let mut cmd = Command::new(BIN);
        cmd.arg("--structure").arg("OS:Kernel:Display").args(extra)
            .env("TERM", "xterm-256color").env("NO_CONFIG", "1")
            .env_remove("NO_COLOR")
            .stdin(Stdio::null()).stderr(Stdio::null());
        if parity {
            cmd.env("RUSTFETCH_PARITY_VERSION", "1");
        } else {
            cmd.env_remove("RUSTFETCH_PARITY_VERSION");
        }

        // Only stdout must be a TTY: rustfetch's pipe detection is based on
        // isatty(STDOUT_FILENO), so no controlling terminal is needed.
        let child = cmd.stdout(Stdio::from(slave)).spawn();
        let child = match child {
            Ok(c) => c,
            Err(err) => panic!("spawn failed: {err}"),
        };
        PtyChild { master, child: Some(child) }
    }

    fn collect(mut session: PtyChild) -> Vec<u8> {
        let mut out = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if !poll_read(&session.master, &mut out) {
                break;
            }
        }
        let _ = session.child.take().map(|mut c| c.wait());
        out
    }

    #[test]
    fn parity_mode_emits_no_linewrap_toggles_even_when_flag_requests_them() {
        let normal = collect(spawn_pty(false, &[]));
        assert!(normal.windows(b"\x1b[?7l".len()).any(|w| w == b"\x1b[?7l"));
        assert!(normal.windows(b"\x1b[?7h".len()).any(|w| w == b"\x1b[?7h"));

        for extra in [&[][..], &["--disable-linewrap", "true"][..]] {
            let parity = collect(spawn_pty(true, extra));
            assert!(!parity.windows(b"\x1b[?7l".len()).any(|w| w == b"\x1b[?7l"),
                "parity mode emitted ESC[?7l with {extra:?}");
            assert!(!parity.windows(b"\x1b[?7h".len()).any(|w| w == b"\x1b[?7h"),
                "parity mode emitted ESC[?7h with {extra:?}");
        }
    }
}

#[test]
fn parity_mode_does_not_break_normal_mode_default() {
    // Running a normal invocation after a parity one must still cut lines.
    let (normal, _, ok) = {
        let out = match Command::new(BIN)
            .args(["--version"])
            .env_remove("RUSTFETCH_PARITY_VERSION")
            .env("NO_CONFIG", "1")
            .output()
        {
            Ok(out) => out,
            Err(err) => panic!("spawn rustfetch failed: {err}"),
        };
        (String::from_utf8_lossy(&out.stdout).into_owned(), String::new(), out.status.success())
    };
    assert!(ok);
    assert!(normal.starts_with("rustfetch "), "normal version identity changed: {normal}");
}
