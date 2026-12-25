//! Timeline↔source time mapping and wall-clock helpers.
use crate::schema::Clip;
use std::time::{SystemTime, UNIX_EPOCH};
/// Converts a timeline time to a time inside the clip's source media.
pub fn timeline_to_source(clip: &Clip, timeline_time: f64) -> f64 {
    clip.source_in + (timeline_time - clip.start)
}
/// Converts a source-media time back to a timeline time.
pub fn source_to_timeline(clip: &Clip, source_time: f64) -> f64 {
    clip.start + (source_time - clip.source_in)
}
/// Current UTC time as an ISO-8601 string with millisecond precision.
pub fn now_iso8601() -> String {
    let (seconds, millis) = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|e| (e.as_secs() as i64, e.subsec_millis()))
        .unwrap_or((0, 0));
    format_iso8601(seconds, millis)
}
pub(crate) fn format_iso8601(unix_seconds: i64, millis: u32) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let sod = unix_seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let yoe = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let doy = day_of_era - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 {
            yoe + era * 400 + 1
        } else {
            yoe + era * 400
        },
        month as u32,
        day as u32,
    )
}
