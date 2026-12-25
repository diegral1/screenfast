//! Bundled UI faces: Geist (sans) and Geist Mono.
//!
//! The PWA shipped both as WOFF2; Rune's Parley/skrifa stack reads TrueType, so the same
//! variable fonts are converted losslessly to `assets/fonts/*.ttf` (SIL OFL 1.1, see
//! `assets/fonts/OFL.txt`).

/// Geist, the UI sans.
pub const GEIST: &[u8] = include_bytes!("../../../assets/fonts/Geist.ttf");
/// Geist Mono, for timecodes and numbers.
pub const GEIST_MONO: &[u8] = include_bytes!("../../../assets/fonts/GeistMono.ttf");

/// Font files for [`rune::AppSpec::fonts`].
pub const FONTS: &[&[u8]] = &[GEIST, GEIST_MONO];

/// The `(sans, mono)` family names for [`rune::AppSpec::families`].
pub const FAMILIES: (&str, &str) = ("Geist", "Geist Mono");
