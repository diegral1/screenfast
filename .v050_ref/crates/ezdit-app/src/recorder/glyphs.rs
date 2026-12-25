//! Icons the recorder needs that the shell catalog does not carry yet.
//!
//! Lucide's `square` and `circle` are ISC licensed, like the rest of `assets/icons/`; keeping the
//! two glyphs local avoids editing the shared catalog for one card.

use rune::text::Icon;

/// Lucide `square`, filled by the caller with the signal colour.
pub const STOP: Icon = Icon::svg(
    "recorder-stop",
    r#"<svg viewBox="0 0 24 24" fill="currentColor" stroke="none"><rect x="5" y="5" width="14" height="14" rx="2" /></svg>"#,
);

/// Lucide `circle`, the recording dot.
pub const DOT: Icon = Icon::svg(
    "recorder-dot",
    r#"<svg viewBox="0 0 24 24" fill="currentColor" stroke="none"><circle cx="12" cy="12" r="6" /></svg>"#,
);
