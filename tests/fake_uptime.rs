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
    let path = std::env::temp_dir().join(format!("rustfetch-fake-uptime-test-{}.jsonc", std::process::id()));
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
}
