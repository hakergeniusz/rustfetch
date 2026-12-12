//! `datetime` module: the local time, ported from datetime.c
//! default format %F %T (yyyy-MM-dd HH:mm:ss) in the local timezone.

use crate::{
    instance::Instance,
    json::JsonOutcome,
    modules::Row,
    util,
};

/// Current epoch milliseconds (clock_gettime CLOCK_REALTIME equivalent).
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn run(instance: &Instance) -> Vec<Row> {
    let text = util::time_to_short_str(now_millis());
    if text.is_empty() {
        return Vec::new();
    }
    vec![Row::new(instance.display_name("datetime"), text)]
}

/// ffGenerateDateTimeJsonResult: ffTimeToFullStr(ffTimeGetNow()).
pub fn json(_instance: &Instance) -> JsonOutcome {
    JsonOutcome::Result(util::time_to_full_str(now_millis()).into())
}
