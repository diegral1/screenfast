//! Small numeric, id and project-edit helpers shared by the editor modules.
use ezdit_model::Project;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
pub(crate) const EPSILON: f64 = 1e-4;
pub(crate) fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}
pub(crate) fn finite(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}
pub(crate) fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}
pub(crate) fn round_time(time: f64) -> f64 {
    js_round(time * 1000.0) / 1000.0
}
pub(crate) fn now_iso8601() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (seconds / 86_400) as i64;
    let sod = seconds % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);
pub(crate) fn new_uuid() -> String {
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut state = nanos ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut w = [0u32; 4];
    for word in &mut w {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *word = (state >> 32) as u32;
    }
    let (a, b, c, d) = (
        w[0],
        (w[1] & 0x0fff) | 0x4000,
        (w[2] & 0x3fff) | 0x8000,
        w[3],
    );
    format!(
        "{a:08x}-{:04x}-{c:04x}-{:04x}-{:04x}{:08x}",
        b as u16,
        (d >> 16) as u16,
        d as u16,
        w[1].wrapping_mul(0x85eb_ca6b)
    )
}
pub(crate) fn extra_bool(extra: &serde_json::Map<String, Value>, key: &str) -> Option<bool> {
    extra.get(key).and_then(Value::as_bool)
}
pub(crate) fn extra_number(extra: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    extra.get(key).and_then(Value::as_f64)
}
pub(crate) fn apply_edit(project: &Project, f: impl FnOnce(&mut Project) -> bool) -> Project {
    let mut next = project.clone();
    if f(&mut next) {
        next.updated_at = now_iso8601();
        next
    } else {
        project.clone()
    }
}
pub(crate) fn via_model(
    project: &Project,
    f: impl FnOnce(&Arc<Project>) -> Arc<Project>,
) -> Project {
    let arc = Arc::new(project.clone());
    let out = f(&arc);
    drop(arc);
    Arc::try_unwrap(out).unwrap_or_else(|a| (*a).clone())
}
