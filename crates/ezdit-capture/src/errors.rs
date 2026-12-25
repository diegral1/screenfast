//! Mapping platform capture, device and storage failures to actionable recorder errors.
use crate::CaptureError;
use crate::state::TransitionError;
pub(crate) fn device_error_message(kind: &str, detail: &str) -> String {
    let lower = detail.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if has(&["permission", "denied", "not authorized", "access"]) {
        return format!(
            "The {kind} is blocked. Allow access for ezdit in System Settings and try again."
        );
    }
    if has(&["not found", "notfound", "no device", "unavailable"]) {
        return format!("No {kind} was found. Pick another device or turn it off.");
    }
    if has(&["busy", "in use"]) {
        return format!("The {kind} is in use by another app.");
    }
    let detail = detail.trim();
    if detail.is_empty() {
        format!("The {kind} could not be started.")
    } else {
        format!("The {kind} could not be started: {detail}")
    }
}
pub(crate) fn storage_error_message(detail: Option<&str>) -> String {
    match detail.map(str::trim).filter(|text| !text.is_empty()) { Some(detail) => format!( "The recording folder is full or unavailable ({detail}). Free some space; the take keeps recording in memory." ), None => "The recording folder is full or unavailable. Free some space; the take keeps recording in memory." .to_owned(), }
}
pub(crate) fn missing_screen_error() -> CaptureError {
    CaptureError::start(
        "The screen recording was empty. Check that the screen stayed shared and try again."
            .to_owned(),
    )
}
pub(crate) fn transition_error(error: TransitionError) -> CaptureError {
    CaptureError::state(format!(
        "the recorder is in the wrong state ({:?} → {:?}).",
        error.from, error.to
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::RecorderPhase;
    #[test]
    fn messages_classify_failures_and_stay_readable() {
        for (kind, detail, expected) in [
            ("camera", "Permission denied", "blocked"),
            ("microphone", "DeviceNotFound", "No microphone"),
            ("camera", "device busy", "in use"),
            ("camera", "boom", "boom"),
        ] {
            assert!(
                device_error_message(kind, detail).contains(expected),
                "{detail}"
            );
        }
        assert_eq!(
            device_error_message("camera", ""),
            "The camera could not be started."
        );
        assert!(storage_error_message(None).contains("memory"));
        assert!(storage_error_message(Some("quota")).contains("quota"));
        let error = transition_error(TransitionError {
            from: RecorderPhase::Idle,
            to: RecorderPhase::Stopping,
        });
        assert!(error.to_string().contains("wrong state"));
        assert_eq!(error.to_string().split(" → ").count(), 2);
        assert!(missing_screen_error().to_string().contains("empty"));
    }
}
