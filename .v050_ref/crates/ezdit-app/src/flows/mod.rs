//! End-to-end flows that glue the editor shell to the engines.
//!
//! Each module owns the one edit that commits a result, so the UI only
//! renders state and forwards intent; the shell runs the blocking halves
//! (mixdown, transcription, auto-edit) on worker threads.
//!
//! [`matte`] keeps the preview's webcam alpha caches in step with the project and prepares the
//! offline caches export needs. [`captions`] mixes the audible span, transcribes it and commits
//! the whole caption track as one undo entry. [`recording`] turns a finished recording take into
//! placed assets, auto-zoom, keystroke chips and SFX in one undo entry.

#![allow(dead_code)]

pub mod captions;
pub mod matte;
pub mod recording;
