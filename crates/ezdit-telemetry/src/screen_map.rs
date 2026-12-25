//! Mapping between companion desktop coordinates and the captured surface.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A desktop display as reported by the input hooks.
pub struct CompanionDisplay {
    /// Left edge in desktop units.
    pub x: f64,
    /// Top edge in desktop units.
    pub y: f64,
    /// Width in desktop units.
    pub width: f64,
    /// Height in desktop units.
    pub height: f64,
    /// Display scale factor (2.0 for Retina).
    pub scale: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// A rectangle on the virtual desktop in companion coordinate units.
pub struct MonitorGeometry {
    /// Left edge in companion units.
    pub x: f64,
    /// Top edge in companion units.
    pub y: f64,
    /// Width in companion units.
    pub width: f64,
    /// Height in companion units.
    pub height: f64,
}
/// A point normalized to the captured surface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedPoint {
    /// Left edge in desktop units.
    pub x: f64,
    /// Top edge in desktop units.
    pub y: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Size of the captured surface in physical pixels.
pub struct CapturedSurface {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
}
/// Normalizes a desktop point into `(0..=1, 0..=1)` inside the captured monitor.
pub fn normalize_point(x: f64, y: f64, monitor: &MonitorGeometry) -> Option<NormalizedPoint> {
    if !x.is_finite() || !y.is_finite() || monitor.width <= 0.0 || monitor.height <= 0.0 {
        return None;
    }
    let (nx, ny) = (
        (x - monitor.x) / monitor.width,
        (y - monitor.y) / monitor.height,
    );
    ((0.0..=1.0).contains(&nx) && (0.0..=1.0).contains(&ny))
        .then_some(NormalizedPoint { x: nx, y: ny })
}
fn geometry(d: &CompanionDisplay) -> MonitorGeometry {
    MonitorGeometry {
        x: d.x,
        y: d.y,
        width: d.width,
        height: d.height,
    }
}
/// Picks the display that best matches the captured surface (after display scale).
pub fn resolve_monitor(
    displays: &[CompanionDisplay],
    captured: Option<CapturedSurface>,
) -> Option<MonitorGeometry> {
    match displays {
        [] => captured
            .filter(|s| s.width > 0 && s.height > 0)
            .map(|s| MonitorGeometry {
                x: 0.0,
                y: 0.0,
                width: f64::from(s.width),
                height: f64::from(s.height),
            }),
        [only] => Some(geometry(only)),
        _ => {
            let Some(surface) = captured.filter(|s| s.width > 0 && s.height > 0) else {
                return displays.first().map(geometry);
            };
            let (cw, ch) = (f64::from(surface.width), f64::from(surface.height));
            // Strict `<` keeps the first display on ties, as before.
            displays
                .iter()
                .fold(None, |best: Option<&CompanionDisplay>, d| {
                    let score = |s: f64, c: f64| (s - c).abs() / c;
                    let (dscore, bscore) = (
                        score(d.width * d.scale, cw) + score(d.height * d.scale, ch),
                        best.map_or(f64::INFINITY, |b| {
                            score(b.width * b.scale, cw) + score(b.height * b.scale, ch)
                        }),
                    );
                    if dscore < bscore { Some(d) } else { best }
                })
                .map(geometry)
        }
    }
}
/// Center of the captured surface in normalized coordinates.
pub const CENTER: NormalizedPoint = NormalizedPoint { x: 0.5, y: 0.5 };
