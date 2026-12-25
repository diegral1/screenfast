//! Transparent string id newtypes, so a [`ClipId`] can never be passed as a [`TrackId`].
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Deref;
macro_rules! string_id {
    ($( $(#[$meta:meta])* $name:ident ),+ $(,)?) => { $(
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);
        impl $name {
            /// Borrows the id as a string slice.
            #[must_use] pub fn as_str(&self) -> &str { &self.0 }
            /// Returns the owned inner string.
            #[must_use] pub fn into_string(self) -> String { self.0 }
            /// Returns `true` when the id is empty.
            #[must_use] pub fn is_empty(&self) -> bool { self.0.is_empty() }
        }
        impl From<String> for $name { fn from(value: String) -> Self { Self(value) } }
        impl From<&str> for $name { fn from(value: &str) -> Self { Self(value.to_owned()) } }
        impl Deref for $name { type Target = str; fn deref(&self) -> &Self::Target { &self.0 } }
        impl AsRef<str> for $name { fn as_ref(&self) -> &str { &self.0 } }
        impl fmt::Display for $name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) } }
    )* };
}
string_id! {
    /// Identifies a project document.
    ProjectId,
    /// Identifies a track inside a project.
    TrackId,
    /// Identifies a clip inside a track.
    ClipId,
    /// Identifies a media source, also the key used by the frame source seam.
    AssetId,
    /// Identifies a media asset entry in the project bundle.
    MediaAssetId,
    /// Identifies a caption block.
    CaptionId,
    /// Identifies a zoom block on the Effects lane.
    ZoomId,
    /// Identifies a blur / redaction block.
    BlurBlockId,
    /// Identifies a camera fullscreen / spotlight segment on the Effects lane.
    CameraFocusId,
    /// Identifies a keystroke chip on the Keys lane.
    KeystrokeId
}
