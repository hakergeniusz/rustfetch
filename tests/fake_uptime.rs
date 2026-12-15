#![forbid(unsafe_code)]

//! End-to-end tests for the rustfetch-only fake uptime options:
//! `--uptime-fake` / config `fakeUptime` freeze an exact duration,
//! `--uptime-fake-boot-time` / config `fakeBootTime` pretend a boot
//! instant so uptime keeps counting. Nothing in the output marks the
//! value as faked; parity mode ignores both options entirely.

use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_rustfetch");
const DAY_MS: u64 = 86_400_000;

fn run(args: &[&str], parity: bool) -> (String, String, bool) {
    let mut command = Command::new(BIN);
    command.args(args).env("NO_CONFIG", "1").env_remove("RUSTFETCH_PARITY_VERSION");
    if parity {
        command.env("RUSTFETCH_PARITY_VERSION", "1");
    }
    let out = command.output().unwrap_or_else(|err| panic!("spawn rustfetch {args:?} failed: {err}"));
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

fn run_with_env(args: &[&str], extra: &[(&str, &str)]) -> (String, String, bool) {
    let mut command = Command::new(BIN);
    command
        .args(args)
        .env("NO_CONFIG", "1")
        .env_remove("RUSTFETCH_PARITY_VERSION")
        .env_remove("TZ");
    for (key, value) in extra {
        command.env(key, value);
    }
    let out = command.output().unwrap_or_else(|err| panic!("spawn rustfetch {args:?} failed: {err}"));
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

fn now_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// The JSON `uptime` millisecond value, extracted without a JSON crate.
fn json_uptime_ms(json: &str) -> u64 {
    let start = json
        .find("\"uptime\":")
        .unwrap_or_else(|| panic!("no uptime field in JSON: {json}"))
        + "\"uptime\":".len();
    let digits: String = json[start..].chars().skip_while(|c| *c == ' ').take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or_else(|_| panic!("bad uptime value in JSON: {json}"))
}

fn write_config(contents: &str) -> std::path::PathBuf {
    // Unique per call: tests in this binary run in parallel threads
    // sharing one pid, and two fixtures must never overwrite or
    // delete each other's file mid-read.
    static NEXT_FIXTURE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("rustfetch-fake-uptime-test-{}-{id}.jsonc", std::process::id()));
    std::fs::write(&path, contents).unwrap_or_else(|err| panic!("write {} failed: {err}", path.display()));
    path
}

#[test]
fn exact_fake_uptime_never_changes() {
    let args = ["--pipe", "--structure", "Uptime", "--logo", "none", "--uptime-fake", "67 days"];
    let (first, stderr, ok) = run(&args, false);
    assert!(ok, "exact fake failed: {stderr}");
    assert!(first.contains("Uptime: 67 days"), "unexpected pipe output: {first}");
    // A real (boot-time based) uptime would tick over; the exact
    // value must stay frozen across runs.
    std::thread::sleep(Duration::from_millis(1100));
    let (second, stderr, ok) = run(&args, false);
    assert!(ok, "exact fake rerun failed: {stderr}");
    assert_eq!(first, second);

    let (json, stderr, ok) = run(
        &["--format", "json", "--structure", "Uptime", "--logo", "none", "--uptime-fake", "67 days"],
        false,
    );
    assert!(ok, "exact fake JSON failed: {stderr}");
    assert_eq!(json_uptime_ms(&json), 67 * DAY_MS);
    assert!(json.contains("\"bootTime\":"), "missing bootTime in JSON: {json}");
}

#[test]
fn boot_time_fake_counts_up_like_a_real_boot() {
    // 2024-01-01T00:00:00Z is epoch millisecond 1704067200000.
    const BOOT_MS: u64 = 1_704_067_200_000;
    let before = now_millis();
    let (json, stderr, ok) = run(
        &[
            "--format", "json", "--structure", "Uptime", "--logo", "none",
            "--uptime-fake-boot-time", "2024-01-01T00:00:00Z",
        ],
        false,
    );
    let after = now_millis();
    assert!(ok, "boot fake failed: {stderr}");
    let uptime = json_uptime_ms(&json);
    assert!(uptime >= before - BOOT_MS, "uptime {uptime} below expected");
    assert!(uptime <= after - BOOT_MS, "uptime {uptime} above expected");

    std::thread::sleep(Duration::from_millis(1100));
    let (json2, stderr, ok) = run(
        &[
            "--format", "json", "--structure", "Uptime", "--logo", "none",
            "--uptime-fake-boot-time", "2024-01-01T00:00:00Z",
        ],
        false,
    );
    assert!(ok, "boot fake rerun failed: {stderr}");
    assert!(
        json_uptime_ms(&json2) >= uptime + 900,
        "faked boot-time uptime did not increase: {uptime} -> {}",
        json_uptime_ms(&json2)
    );
}

#[test]
fn config_entry_fake_uptime_and_boot_time() {
    let config = write_config("{\"modules\":[{\"type\":\"uptime\",\"fakeUptime\":\"3 days\"}]}");
    let (pipe, stderr, ok) = run(&["-c", config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())), "--pipe", "--logo", "none"], false);
    assert!(ok, "config fakeUptime failed: {stderr}");
    assert!(pipe.contains("Uptime: 3 days"), "unexpected pipe output: {pipe}");

    // The CLI flag overrides the config entry.
    let (pipe, stderr, ok) = run(
        &["-c", config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())), "--pipe", "--logo", "none", "--uptime-fake", "1 days"],
        false,
    );
    assert!(ok, "CLI override failed: {stderr}");
    assert!(pipe.contains("Uptime: 1 day"), "CLI did not override config: {pipe}");
    let _ = std::fs::remove_file(&config);

    let config = write_config("{\"modules\":[{\"type\":\"uptime\",\"fakeBootTime\":\"2024-01-01T00:00:00Z\"}]}");
    let before = now_millis();
    let (json, stderr, ok) = run(
        &["-c", config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())), "--format", "json", "--logo", "none"],
        false,
    );
    let after = now_millis();
    assert!(ok, "config fakeBootTime failed: {stderr}");
    let uptime = json_uptime_ms(&json);
    assert!(uptime >= before - 1_704_067_200_000 && uptime <= after - 1_704_067_200_000);
    let _ = std::fs::remove_file(&config);
}

#[test]
fn cli_fake_overrides_invalid_config_values() {
    // Validation must resolve the same effective source as runtime:
    // with a CLI exact duration the config entry is never read, so
    // even invalid config values must not fail startup.
    let config = write_config(
        "{\"modules\":[{\"type\":\"uptime\",\"fakeUptime\":\"banana\",\"fakeBootTime\":\"also-not-a-date\"}]}",
    );
    let (pipe, stderr, ok) = run(
        &[
            "-c",
            config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())),
            "--pipe",
            "--logo",
            "none",
            "--uptime-fake",
            "2 days",
        ],
        false,
    );
    assert!(ok, "CLI-overridden invalid config failed startup: {stderr}");
    assert!(pipe.contains("Uptime: 2 days"), "CLI fake did not win: {pipe}");
    let _ = std::fs::remove_file(&config);
}

#[test]
fn config_exact_overrides_invalid_cli_boot_time() {
    // Mirror image of cli_fake_overrides_invalid_config_values: a
    // config exact duration wins over the CLI boot option at runtime,
    // so validation must not reject the unread CLI boot value.
    let config = write_config("{\"modules\":[{\"type\":\"uptime\",\"fakeUptime\":\"2 days\"}]}");
    let (pipe, stderr, ok) = run(
        &[
            "-c",
            config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())),
            "--pipe",
            "--logo",
            "none",
            "--uptime-fake-boot-time",
            "banana",
        ],
        false,
    );
    assert!(ok, "config exact should shadow invalid CLI boot: {stderr}");
    assert!(pipe.contains("Uptime: 2 days"), "config exact did not win: {pipe}");
    let _ = std::fs::remove_file(&config);
}

#[test]
fn bare_uptime_entry_is_validated_beside_object_entries() {
    // The object entry's exact duration wins for its own job, but the
    // bare "uptime" entry runs with no config options at all, so the
    // invalid CLI boot value is its effective source and must fail
    // up front instead of mid-render.
    let config = write_config("{\"modules\":[{\"type\":\"uptime\",\"fakeUptime\":\"2 days\"},\"uptime\"]}");
    let (stdout, stderr, ok) = run(
        &[
            "-c",
            config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())),
            "--pipe",
            "--logo",
            "none",
            "--uptime-fake-boot-time",
            "banana",
        ],
        false,
    );
    assert!(!ok, "bare entry accepted invalid CLI boot value: {stdout}");
    assert!(stderr.contains("usage"), "no usage message for bare entry: {stderr}");
    let _ = std::fs::remove_file(&config);
}

#[test]
fn parity_mode_ignores_fake_uptime() {
    let (pipe, stderr, ok) = run(
        &["--pipe", "--structure", "Uptime", "--logo", "none", "--uptime-fake", "67 days"],
        true,
    );
    assert!(ok, "parity run failed: {stderr}");
    assert!(!pipe.contains("67 days"), "parity mode applied the fake uptime: {pipe}");
}

#[test]
fn invalid_fake_values_are_usage_errors() {
    let (stdout, stderr, ok) = run(&["--pipe", "--structure", "Uptime", "--uptime-fake", "banana"], false);
    assert!(!ok, "banana duration accepted: {stdout}");
    assert!(stderr.contains("usage"), "no usage message for banana duration: {stderr}");

    let (stdout, stderr, ok) = run(
        &["--pipe", "--structure", "Uptime", "--uptime-fake-boot-time", "2999-01-01"],
        false,
    );
    assert!(!ok, "future boot time accepted: {stdout}");
    assert!(stderr.contains("usage"), "no usage message for future boot time: {stderr}");

    // An exact duration at/past the Unix epoch would derive a
    // boot time of zero (empty bootTime forever); reject it.
    let (stdout, stderr, ok) = run(&["--pipe", "--structure", "Uptime", "--uptime-fake", "100 years"], false);
    assert!(!ok, "pre-epoch derived boot time accepted: {stdout}");
    assert!(stderr.contains("usage"), "no usage message for 100 years: {stderr}");

    // A JSON float duration that overflows u64 milliseconds must be a
    // usage error, not a saturated u64::MAX.
    let config = write_config("{\"modules\":[{\"type\":\"uptime\",\"fakeUptime\":1e30}]}");
    let (stdout, stderr, ok) = run(&["-c", config.to_str().unwrap_or_else(|| panic!("config path is not UTF-8: {}", config.display())), "--pipe"], false);
    assert!(!ok, "float-overflow duration accepted: {stdout}");
    assert!(stderr.contains("usage"), "no usage message for float overflow: {stderr}");
    let _ = std::fs::remove_file(&config);
}

#[test]
fn dst_gap_boot_time_is_a_usage_error() {
    // 2024-03-10 02:30 never happens in US Eastern (spring forward);
    // 01:30 does. A spawned process gets a fresh timezone cache.
    let tz = [("TZ", "EST5EDT,M3.2.0/2,M11.1.0/2")];
    let (stdout, stderr, ok) = run_with_env(
        &["--pipe", "--structure", "Uptime", "--logo", "none", "--uptime-fake-boot-time", "2024-03-10 02:30:00"],
        &tz,
    );
    assert!(!ok, "DST-gap boot time accepted: {stdout}");
    assert!(stderr.contains("usage"), "no usage message for DST gap: {stderr}");

    let (pipe, stderr, ok) = run_with_env(
        &["--pipe", "--structure", "Uptime", "--logo", "none", "--uptime-fake-boot-time", "2024-03-10 01:30:00"],
        &tz,
    );
    assert!(ok, "valid pre-gap boot time rejected: {stderr}");
    assert!(pipe.contains("Uptime:"), "missing uptime row: {pipe}");
}

#[cfg(unix)]
mod pty {
    use super::*;
    use std::io::Read as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    /// An invalid fake value must exit before the renderer emits any
    /// terminal toggles or the watch alternate screen - there is no
    /// terminal state to restore because none was changed yet.
    #[test]
    fn invalid_fake_exits_before_terminal_setup() {
        let master_fd = rustix::pty::openpt(rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY)
            .unwrap_or_else(|err| panic!("openpt failed: {err}"));
        rustix::pty::grantpt(&master_fd).unwrap_or_else(|err| panic!("grantpt failed: {err}"));
        rustix::pty::unlockpt(&master_fd).unwrap_or_else(|err| panic!("unlockpt failed: {err}"));
        let slave_name = rustix::pty::ptsname(&master_fd, Vec::new()).unwrap_or_else(|err| panic!("ptsname failed: {err}"));
        let master = std::fs::File::from(master_fd);
        rustix::termios::tcsetwinsize(
            &master,
            rustix::termios::Winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 },
        )
        .unwrap_or_else(|err| panic!("set winsize failed: {err}"));
        let slave_path = slave_name.to_str().unwrap_or_else(|_| panic!("ptsname is not UTF-8")).to_owned();
        let slave = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&slave_path)
            .unwrap_or_else(|err| panic!("open slave failed: {err}"));
        let slave_err = slave.try_clone().unwrap_or_else(|err| panic!("clone slave failed: {err}"));

        let mut child = Command::new(BIN)
            .args([
                "--watch", "1",
                "--logo", "none",
                "--structure", "Uptime",
                "--hide-cursor", "true",
                "--disable-linewrap", "true",
                "--uptime-fake", "banana",
            ])
            .env("NO_CONFIG", "1")
            .env("TERM", "xterm-256color")
            .env_remove("NO_COLOR")
            .env_remove("RUSTFETCH_PARITY_VERSION")
            .stdin(Stdio::null())
            .stdout(Stdio::from(slave))
            .stderr(Stdio::from(slave_err))
            .spawn()
            .unwrap_or_else(|err| panic!("spawn failed: {err}"));

        let mut out: Vec<u8> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut reader = &master;
        while Instant::now() < deadline {
            let mut fds = [rustix::event::PollFd::new(&master, rustix::event::PollFlags::IN)];
            if !rustix::event::poll(&mut fds, Some(&rustix::time::Timespec { tv_sec: 0, tv_nsec: 100_000_000 })).is_ok_and(|n| n > 0) {
                if child.try_wait().is_ok_and(|status| status.is_some()) {
                    break;
                }
                continue;
            }
            let mut buf = [0u8; 4096];
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
        let status = child.wait().unwrap_or_else(|err| panic!("wait failed: {err}"));
        assert!(!status.success(), "invalid fake accepted under PTY: {}", String::from_utf8_lossy(&out));
        for needle in [&b"\x1b[?1049h"[..], b"\x1b[?7l", b"\x1b[?25l"] {
            assert!(
                !out.windows(needle.len()).any(|w| w == needle),
                "terminal was set up before the usage error: {:?}",
                String::from_utf8_lossy(&out)
            );
        }
        assert!(
            String::from_utf8_lossy(&out).contains("usage"),
            "no usage message on PTY: {:?}",
            String::from_utf8_lossy(&out)
        );
    }
}
