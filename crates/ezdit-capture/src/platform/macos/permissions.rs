//! TCC permission probes with one-sentence fixes.
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio, AVMediaTypeVideo,
};
use objc2_core_graphics::CGPreflightScreenCaptureAccess;
use objc2_foundation::NSProcessInfo;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    NotDetermined,
    Restricted,
}
impl Permission {
    pub fn fix(self, what: &str, settings_pane: &str) -> Option<String> {
        match self {
            Self::Granted => None,
            Self::NotDetermined => Some(format!(
                "macOS has not asked for {what} access yet; start a take to show the prompt."
            )),
            Self::Denied => Some(format!(
                "macOS blocked {what}. Open System Settings > Privacy & Security > {settings_pane}, enable ezdit, then quit and reopen it."
            )),
            Self::Restricted => Some(format!(
                "{what} access is restricted by a policy on this Mac. Ask the administrator to allow it, or record without {what}."
            )),
        }
    }
}
impl From<AVAuthorizationStatus> for Permission {
    fn from(status: AVAuthorizationStatus) -> Self {
        if status == AVAuthorizationStatus::Authorized {
            Self::Granted
        } else if status == AVAuthorizationStatus::Denied {
            Self::Denied
        } else if status == AVAuthorizationStatus::Restricted {
            Self::Restricted
        } else {
            Self::NotDetermined
        }
    }
}
pub fn screen_recording_permission() -> Permission {
    if CGPreflightScreenCaptureAccess() {
        Permission::Granted
    } else {
        Permission::NotDetermined
    }
}
pub fn camera_permission() -> Permission {
    media_permission(true)
}
fn media_permission(video: bool) -> Permission {
    // SAFETY: the media-type constants are immutable framework strings; reading the weak-linked
    let media_type = if video {
        unsafe { AVMediaTypeVideo }
    } else {
        unsafe { AVMediaTypeAudio }
    };
    let Some(media_type) = media_type else {
        return Permission::NotDetermined;
    };
    // SAFETY: `authorizationStatusForMediaType` only reads the TCC database; the media-type
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media_type) };
    Permission::from(status)
}
pub fn macos_major_version() -> isize {
    NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_fixes_name_the_settings_pane() {
        let fix = Permission::Denied
            .fix("screen recording", "Screen & System Audio Recording")
            .expect("denied needs a fix");
        assert!(fix.contains("System Settings"));
        assert!(fix.contains("Screen & System Audio Recording"));
        assert!(fix.contains("reopen"), "{fix}");
        assert_eq!(Permission::Granted.fix("camera", "Camera"), None);
        let prompt = Permission::NotDetermined
            .fix("camera", "Camera")
            .expect("prompt");
        assert!(prompt.contains("prompt"));
        let admin = Permission::Restricted
            .fix("microphone", "Microphone")
            .expect("admin fix");
        assert!(admin.contains("administrator"));
    }
}
