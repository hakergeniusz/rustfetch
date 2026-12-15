//! `uptime` module: time since boot, fastfetch style ("2 days, 3 hours, 4 mins").
//! ffDetectUptime prefers /proc/uptime and falls back to CLOCK_BOOTTIME;
//! bootTime is now minus uptime. The module rounds its milliseconds into
//! whole seconds ((ms + 500) / 1000) before ffDurationAppendNum.
//!
//! Rustfetch-only fake uptime (ignored in parity mode, and never
//! marked in the output): `--uptime-fake` / config `fakeUptime` freeze
//! an exact duration, while `--uptime-fake-boot-time` / config
//! `fakeBootTime` pretend a boot instant so uptime keeps counting.

use crate::{
    instance::Instance,
    json::{Json, JsonOutcome},
    modules::Row,
    util,
};

pub struct UptimeResult {
    /// Milliseconds since boot.
    pub uptime: u64,
    /// now - uptime, in milliseconds.
    pub boot_time: u64,
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

pub fn detect() -> Result<UptimeResult, String> {
    let sec = util::read_file("/proc/uptime").and_then(|content| {
        util::first_line(&content)
            .split_whitespace()
            .next()
            .and_then(|token| token.parse::<f64>().ok())
    });
    if let Some(sec) = sec {
        let uptime = (sec * 1000.0) as u64;
        return Ok(UptimeResult { uptime, boot_time: now_millis().saturating_sub(uptime) });
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // clock_gettime(CLOCK_BOOTTIME) fallback.
        let timespec = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        let uptime = (timespec.tv_sec.max(0) as u64) * 1000 + (timespec.tv_nsec as u64) / 1_000_000;
        Ok(UptimeResult { uptime, boot_time: now_millis().saturating_sub(uptime) })
    }
    // CLOCK_BOOTTIME is Linux-only; BSD libc has no such clock id.
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        Err("clock_gettime(CLOCK_BOOTTIME) is Linux-only".to_string())
    }
}

/// A pretended uptime source (rustfetch-only, see `fake_from_instance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FakeUptime {
    /// Frozen exact duration in milliseconds; never changes.
    Exact(u64),
    /// Pretended boot instant (epoch milliseconds); the uptime is
    /// now minus this, so it keeps counting up like a real boot.
    Boot(u64),
}

fn fake_usage_exit(message: &str) -> ! {
    eprintln!("Error: usage: {message}");
    std::process::exit(480);
}

/// Parse a duration like "67 days", "1h 30m" or "3600" (a bare number
/// is seconds) into milliseconds. Fractional components are allowed
/// ("1.5 hours"); years are 365 days. None on empty/invalid input.
fn parse_duration_millis(text: &str) -> Option<u64> {
    let mut rest = text.trim();
    let mut total_ms = 0.0f64;
    let mut components = 0usize;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        if rest.is_empty() {
            break;
        }
        let num_end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
        if num_end == 0 {
            return None;
        }
        let num: f64 = rest[..num_end].parse().ok()?;
        // "67 days" and "67days" spell the same component.
        rest = rest[num_end..].trim_start_matches([' ', '\t']);
        let unit_end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let unit = rest[..unit_end].to_ascii_lowercase();
        rest = &rest[unit_end..];
        let factor_ms = match unit.as_str() {
            "" | "s" | "sec" | "secs" | "second" | "seconds" => 1_000.0,
            "ms" | "msec" | "msecs" | "millisecond" | "milliseconds" => 1.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60_000.0,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000.0,
            "d" | "day" | "days" => 86_400_000.0,
            "w" | "week" | "weeks" => 604_800_000.0,
            "y" | "yr" | "yrs" | "year" | "years" => 31_536_000_000.0,
            _ => return None,
        };
        total_ms += num * factor_ms;
        components += 1;
    }
    // u64::MAX as f64 rounds up to 2^64, so compare against 2^64
    // itself: the cast below must never see (or saturate from) it.
    if components == 0 || !total_ms.is_finite() || total_ms < 0.0 || total_ms >= 18_446_744_073_709_551_616.0 {
        return None;
    }
    Some(total_ms.round() as u64)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            if leap { 29 } else { 28 }
        },
        _ => 0,
    }
}

/// Parse "2024-01-01", "2024-01-01 08:00" or "2024-01-01T08:00:00.500"
/// with an optional `Z` / `+HH:MM` / `-HHMM` offset suffix into epoch
/// milliseconds. Without an offset the wall clock is read in the local
/// timezone. None on malformed, impossible or non-positive dates.
fn parse_boot_time_millis(text: &str) -> Option<u64> {
    let chars: Vec<char> = text.trim().chars().collect();
    let take_digits = |start: usize, width: usize| -> Option<i64> {
        let digits = chars.get(start..start + width)?;
        if !digits.iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        digits.iter().try_fold(0i64, |acc, c| acc.checked_mul(10).and_then(|v| v.checked_add(i64::from(*c as u8) - i64::from(b'0'))))
    };
    let year = take_digits(0, 4)?;
    if chars.get(4) != Some(&'-') {
        return None;
    }
    let month = take_digits(5, 2)? as u32;
    if chars.get(7) != Some(&'-') {
        return None;
    }
    let day = take_digits(8, 2)?;
    if !(1..=12).contains(&month) || day < 1 || day > i64::from(days_in_month(year, month)) {
        return None;
    }
    let mut pos = 10;
    let (mut hour, mut minute, mut second, mut millis) = (0i64, 0i64, 0i64, 0u64);
    if pos < chars.len() && chars[pos] != 'Z' && chars[pos] != 'z' && chars[pos] != '+' && chars[pos] != '-' {
        if chars[pos] != 'T' && chars[pos] != 't' && chars[pos] != ' ' {
            return None;
        }
        pos += 1;
        hour = take_digits(pos, 2)?;
        if chars.get(pos + 2) != Some(&':') {
            return None;
        }
        minute = take_digits(pos + 3, 2)?;
        pos += 5;
        if chars.get(pos) == Some(&':') {
            second = take_digits(pos + 1, 2)?;
            pos += 3;
            if chars.get(pos) == Some(&'.') {
                pos += 1;
                let start = pos;
                while chars.get(pos).is_some_and(|c| c.is_ascii_digit()) {
                    pos += 1;
                }
                if pos == start {
                    return None;
                }
                let mut padded: String = chars[start..pos].iter().take(3).collect();
                while padded.len() < 3 {
                    padded.push('0');
                }
                millis = padded.parse().ok()?;
            }
        }
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
    }
    // Optional UTC offset suffix: Z, +HH:MM, -HHMM or +HH.
    let offset_secs: Option<i64> = if pos >= chars.len() {
        None
    } else if chars[pos] == 'Z' || chars[pos] == 'z' {
        pos += 1;
        Some(0)
    } else if chars[pos] == '+' || chars[pos] == '-' {
        let sign = if chars[pos] == '-' { -1 } else { 1 };
        pos += 1;
        let off_hour = take_digits(pos, 2)?;
        pos += 2;
        let off_minute = if chars.get(pos) == Some(&':') {
            let value = take_digits(pos + 1, 2)?;
            pos += 3;
            value
        } else if chars.get(pos).is_some_and(|c| c.is_ascii_digit()) {
            let value = take_digits(pos, 2)?;
            pos += 2;
            value
        } else {
            0
        };
        if off_hour > 23 || off_minute > 59 {
            return None;
        }
        Some(sign * (off_hour * 3600 + off_minute * 60))
    } else {
        return None;
    };
    if pos != chars.len() {
        return None;
    }
    let wall = util::days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    let epoch_secs = match offset_secs {
        Some(offset) => wall - offset,
        None => {
            let epoch = util::epoch_from_local_wall(wall);
            // A wall time inside a spring-forward DST gap does not
            // exist: converting it back lands on a different clock
            // reading, which is a usage error, not a silent shift.
            if epoch > 0 {
                let back = util::local_from_epoch(epoch as u64);
                if back.year != year
                    || back.month != month
                    || back.day != day as u32
                    || back.hour != hour as u32
                    || back.minute != minute as u32
                    || back.second != second as u32
                {
                    return None;
                }
            }
            epoch
        },
    };
    if epoch_secs <= 0 {
        return None;
    }
    Some((epoch_secs as u64) * 1000 + millis)
}

/// Seconds-to-milliseconds for JSON float config values, rejecting
/// negative, non-finite and out-of-u64-range inputs before casting
/// (2^64 is where the cast would saturate instead of failing).
fn float_seconds_to_millis(secs: f64) -> Option<u64> {
    let ms = secs * 1000.0;
    if secs >= 0.0 && ms.is_finite() && ms < 18_446_744_073_709_551_616.0 {
        Some(ms as u64)
    } else {
        None
    }
}

/// The module config entry's fake duration in milliseconds: a string
/// duration, or a JSON number of seconds.
fn config_fake_duration(entry: Option<&crate::jsonc::Value>, key: &str) -> Option<u64> {
    let value = entry?.get(key)?;
    let parsed = match value {
        crate::jsonc::Value::Str(text) => parse_duration_millis(text),
        crate::jsonc::Value::Int(secs) if *secs >= 0 => (*secs as u64).checked_mul(1000),
        crate::jsonc::Value::UInt(secs) => secs.checked_mul(1000),
        crate::jsonc::Value::Float(secs) => float_seconds_to_millis(*secs),
        _ => None,
    };
    match parsed {
        Some(ms) => Some(ms),
        None => fake_usage_exit(&format!(
            "uptime.{key} must be a duration like \"67 days\" or a number of seconds"
        )),
    }
}

/// The module config entry's fake boot instant in epoch milliseconds:
/// a date/time string, or a JSON number of epoch seconds.
fn config_fake_boot(entry: Option<&crate::jsonc::Value>, key: &str) -> Option<u64> {
    let value = entry?.get(key)?;
    let parsed = match value {
        crate::jsonc::Value::Str(text) => parse_boot_time_millis(text),
        crate::jsonc::Value::Int(secs) if *secs > 0 => (*secs as u64).checked_mul(1000),
        crate::jsonc::Value::UInt(secs) if *secs > 0 => secs.checked_mul(1000),
        crate::jsonc::Value::Float(secs) if *secs > 0.0 => float_seconds_to_millis(*secs),
        _ => None,
    };
    match parsed {
        Some(ms) => Some(ms),
        None => fake_usage_exit(&format!(
            "uptime.{key} must be a date/time like \"2024-01-01 08:00:00\""
        )),
    }
}

/// Resolve the pretended uptime source: the CLI flags
/// (`--uptime-fake` / `--uptime-fake-boot-time`) override the module
/// config entry (`fakeUptime` / `fakeBootTime`) per option, and an
/// exact duration wins over a boot instant when both are set. Parity
/// mode ignores both (byte-for-byte against the reference build).
fn fake_from_instance(instance: &Instance) -> Option<FakeUptime> {
    if crate::parity::enabled() {
        return None;
    }
    let exact = match &instance.uptime_fake {
        Some(text) => Some(parse_duration_millis(text).unwrap_or_else(|| {
            fake_usage_exit(&format!(
                "--uptime-fake \"{text}\" is not a duration like \"67 days\" (a bare number is seconds)"
            ))
        })),
        None => config_fake_duration(instance.entry, "fakeUptime"),
    };
    if let Some(ms) = exact {
        // The derived boot time (now - exact) must stay after the
        // epoch: at or past it, boot_time would clamp to the zero
        // sentinel and JSON would emit an empty bootTime forever.
        if ms >= now_millis() {
            fake_usage_exit(
                "the exact fake uptime must be shorter than the time since 1970-01-01 (its derived boot time would be before the Unix epoch)",
            );
        }
        return Some(FakeUptime::Exact(ms));
    }
    let boot = match &instance.uptime_fake_boot_time {
        Some(text) => Some(parse_boot_time_millis(text).unwrap_or_else(|| {
            fake_usage_exit(&format!(
                "--uptime-fake-boot-time \"{text}\" is not a date/time like \"2024-01-01 08:00:00\" (local time unless a UTC offset suffix is given)"
            ))
        })),
        None => config_fake_boot(instance.entry, "fakeBootTime"),
    };
    let boot = boot?;
    if boot >= now_millis() {
        fake_usage_exit("the fake boot time must be in the past");
    }
    Some(FakeUptime::Boot(boot))
}

/// Validate the fake-uptime sources that could apply before any
/// terminal setup runs, so a usage error exits before the renderer
/// emits its toggles or alternate-screen bytes - there is no terminal
/// state to restore because none was changed yet. Each probe resolves
/// exactly what the runtime selector would resolve for that entry
/// (CLI values kept): every config object entry is probed with its
/// own options, and the entry-less probe runs when a bare uptime
/// entry would execute (or no object entry was probed, e.g. the
/// default preset), because a config exact duration wins over a CLI
/// boot time at runtime and must not be masked by validating the CLI
/// boot value in isolation - while a bare entry has no config exact
/// to shadow it and must still be validated up front.
pub fn validate_options(instance: &Instance, config: Option<&crate::config::Config>, use_config_entries: bool) {
    if crate::parity::enabled() {
        return;
    }
    let mut probed_config_entry = false;
    let mut has_bare_entry = false;
    if use_config_entries
        && let Some(config) = config
    {
        for entry in &config.entries {
            match entry {
                crate::config::Entry::Object { type_, opts } if type_.eq_ignore_ascii_case("uptime") => {
                    probed_config_entry = true;
                    let mut probe = instance.clone();
                    probe.entry = *opts;
                    let _ = fake_from_instance(&probe);
                },
                crate::config::Entry::Simple(name) if name.eq_ignore_ascii_case("uptime") => {
                    has_bare_entry = true;
                },
                _ => {},
            }
        }
    }
    if has_bare_entry || !probed_config_entry {
        let mut probe = instance.clone();
        probe.entry = None;
        let _ = fake_from_instance(&probe);
    }
}

/// detect() with the instance's fake-uptime options applied; nothing
/// in the output marks the value as faked.
fn detect_for(instance: &Instance) -> Result<UptimeResult, String> {
    match fake_from_instance(instance) {
        Some(FakeUptime::Exact(ms)) => {
            let now = now_millis();
            Ok(UptimeResult { uptime: ms, boot_time: now.saturating_sub(ms) })
        },
        Some(FakeUptime::Boot(boot)) => {
            let now = now_millis();
            Ok(UptimeResult { uptime: now.saturating_sub(boot), boot_time: boot })
        },
        None => detect(),
    }
}

pub fn run(instance: &Instance) -> Vec<Row> {
    let Ok(uptime) = detect_for(instance) else {
        return Vec::new();
    };
    // The module prints ffDurationAppendNum((uptime + 500) / 1000).
    let total_seconds = uptime.uptime.saturating_add(500) / 1000;
    let Some(format) = crate::modules::entry_format(instance.entry) else {
        let mut value = String::new();
        crate::format::duration_append_num(&mut value, total_seconds, &instance.display_format);
        return vec![Row::new(instance.display_name("uptime"), value)];
    };

    // The custom-format branch splits the raw milliseconds and renders
    // through FF_PRINT_FORMAT_CHECKED's arg list: the split fields as
    // UINT, the short boot time as STRING, the calendar age as
    // UINT/UINT/DOUBLE and the formatted duration as the last STRING.
    let mut rest = uptime.uptime;
    let milliseconds = (rest % 1000) as u32;
    rest /= 1000;
    let seconds = (rest % 60) as u32;
    rest /= 60;
    let minutes = (rest % 60) as u32;
    rest /= 60;
    let hours = (rest % 24) as u32;
    let days = (rest / 24) as u32;

    let age = util::time_get_age(uptime.boot_time, now_millis());
    let boot_time = util::time_to_short_str(uptime.boot_time);
    let mut formatted = String::new();
    crate::format::duration_append_num(&mut formatted, total_seconds, &instance.display_format);

    let args = [
        crate::format_args::FormatArg { name: "days", value: crate::format_args::ArgValue::UInt(days) },
        crate::format_args::FormatArg { name: "hours", value: crate::format_args::ArgValue::UInt(hours) },
        crate::format_args::FormatArg { name: "minutes", value: crate::format_args::ArgValue::UInt(minutes) },
        crate::format_args::FormatArg { name: "seconds", value: crate::format_args::ArgValue::UInt(seconds) },
        crate::format_args::FormatArg { name: "milliseconds", value: crate::format_args::ArgValue::UInt(milliseconds) },
        crate::format_args::FormatArg { name: "boot-time", value: crate::format_args::ArgValue::Str(&boot_time) },
        crate::format_args::FormatArg { name: "years", value: crate::format_args::ArgValue::UInt(age.years) },
        crate::format_args::FormatArg { name: "days-of-year", value: crate::format_args::ArgValue::UInt(age.days_of_year) },
        crate::format_args::FormatArg { name: "years-fraction", value: crate::format_args::ArgValue::Double(age.years_fraction) },
        crate::format_args::FormatArg { name: "formatted", value: crate::format_args::ArgValue::Str(&formatted) },
    ];
    let rendered = crate::format_args::parse_format_string(format, &args, args.len() as u32, &crate::format_args::EngineEnv::new(instance));
    vec![Row::new(instance.display_name("uptime"), rendered)]
}

/// ffGenerateUptimeJsonResult: raw milliseconds plus the formatted boot
/// time.
pub fn json(instance: &Instance) -> JsonOutcome {
    match detect_for(instance) {
        Err(error) => JsonOutcome::Error(error),
        Ok(uptime) => {
            let mut result = Json::obj();
            result.push("uptime", uptime.uptime);
            result.push("bootTime", util::time_to_full_str(uptime.boot_time));
            JsonOutcome::Result(result)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_duration_spellings() {
        assert_eq!(parse_duration_millis("67 days"), Some(67 * 86_400_000));
        assert_eq!(parse_duration_millis("67days"), Some(67 * 86_400_000));
        assert_eq!(parse_duration_millis("1 day"), Some(86_400_000));
        assert_eq!(parse_duration_millis("1h 30m"), Some(5_400_000));
        assert_eq!(parse_duration_millis("1.5 hours"), Some(5_400_000));
        assert_eq!(parse_duration_millis("3600"), Some(3_600_000));
        assert_eq!(parse_duration_millis("90s"), Some(90_000));
        assert_eq!(parse_duration_millis("250ms"), Some(250));
        assert_eq!(parse_duration_millis("2 weeks"), Some(2 * 604_800_000));
        assert_eq!(parse_duration_millis("0"), Some(0));
        assert_eq!(parse_duration_millis(""), None);
        assert_eq!(parse_duration_millis("banana"), None);
        assert_eq!(parse_duration_millis("-5 days"), None);
        assert_eq!(parse_duration_millis("3 fortnights"), None);
        assert_eq!(parse_duration_millis("days"), None);
        // 2^64 milliseconds: u64::MAX as f64 rounds up to this, so the
        // guard must reject the boundary itself, not saturate to MAX.
        assert_eq!(parse_duration_millis("18446744073709551616ms"), None);
        assert_eq!(parse_duration_millis("1e30ms"), None);
    }

    #[test]
    fn parses_boot_time_spellings() {
        // 2024-01-01T00:00:00Z is epoch second 1704067200.
        assert_eq!(parse_boot_time_millis("2024-01-01T00:00:00Z"), Some(1_704_067_200_000));
        assert_eq!(parse_boot_time_millis("2024-01-01T02:00:00+02:00"), Some(1_704_067_200_000));
        assert_eq!(parse_boot_time_millis("2024-01-01T00:00:00.500Z"), Some(1_704_067_200_500));
        // Date-only with a Z suffix is midnight UTC.
        assert_eq!(parse_boot_time_millis("2024-01-01Z"), Some(1_704_067_200_000));
        // Feb 29 exists in leap year 2024 but not in 2023.
        assert!(parse_boot_time_millis("2024-02-29T00:00:00Z").is_some());
        assert_eq!(parse_boot_time_millis("2023-02-29T00:00:00Z"), None);
        assert_eq!(parse_boot_time_millis("2024-02-30"), None);
        assert_eq!(parse_boot_time_millis("2024-13-01"), None);
        assert_eq!(parse_boot_time_millis("2024-01-01 25:00:00"), None);
        assert_eq!(parse_boot_time_millis("not a date"), None);
        assert_eq!(parse_boot_time_millis(""), None);
        assert_eq!(parse_boot_time_millis("1960-01-01T00:00:00Z"), None);
    }

    fn instance_with(args: &[&str]) -> Instance {
        let mut argv: Vec<&str> = vec!["rustfetch"];
        argv.extend_from_slice(args);
        let cli = crate::cli::Cli::parse_from(&argv);
        Instance::new(
            &cli,
            false,
            false,
            -1,
            String::new(),
            false,
            false,
            crate::instance::DisplaySurface::default(),
            crate::format::DisplayFormat::default(),
            crate::logo::LogoOptions::default(),
            &[],
        )
    }

    #[test]
    fn exact_fake_freezes_uptime_and_moves_boot_time() {
        let instance = instance_with(&["--uptime-fake", "67 days"]);
        let before = now_millis();
        let result = detect_for(&instance).unwrap_or_else(|err| panic!("detect_for failed: {err}"));
        let after = now_millis();
        assert_eq!(result.uptime, 67 * 86_400_000);
        assert!(result.boot_time >= before - result.uptime);
        assert!(result.boot_time <= after - result.uptime);
    }

    #[test]
    fn boot_fake_counts_up_from_the_given_instant() {
        let instance = instance_with(&["--uptime-fake-boot-time", "2024-01-01T00:00:00Z"]);
        let before = now_millis();
        let result = detect_for(&instance).unwrap_or_else(|err| panic!("detect_for failed: {err}"));
        let after = now_millis();
        assert_eq!(result.boot_time, 1_704_067_200_000);
        assert!(result.uptime >= before - result.boot_time);
        assert!(result.uptime <= after - result.boot_time);
        // The exact option wins when both are set.
        let instance = instance_with(&[
            "--uptime-fake", "2 days",
            "--uptime-fake-boot-time", "2024-01-01T00:00:00Z",
        ]);
        let result = detect_for(&instance).unwrap_or_else(|err| panic!("detect_for failed: {err}"));
        assert_eq!(result.uptime, 2 * 86_400_000);
    }
}
