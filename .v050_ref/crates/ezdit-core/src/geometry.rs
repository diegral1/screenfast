//! Small project-space geometry values shared by the editor, scene and renderer.

use serde::{Deserialize, Serialize};

/// A point in project pixels or normalized coordinates, depending on the caller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    /// Horizontal position.
    pub x: f64,
    /// Vertical position.
    pub y: f64,
}

impl Point {
    /// Creates a point.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A width/height pair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Size {
    /// Width in pixels or normalized units.
    pub width: f64,
    /// Height in pixels or normalized units.
    pub height: f64,
}

impl Size {
    /// Creates a size.
    #[must_use]
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned rectangle with a top-left origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    /// Creates a rectangle.
    #[must_use]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the right edge (`x + width`).
    #[must_use]
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    /// Returns the bottom edge (`y + height`).
    #[must_use]
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    /// Returns `true` when the rectangle has positive area.
    #[must_use]
    pub fn is_positive(&self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}

/// Maps project pixels to a preview canvas in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Viewport {
    /// Horizontal offset of the canvas inside the preview.
    pub offset_x: f64,
    /// Vertical offset of the canvas inside the preview.
    pub offset_y: f64,
    /// Canvas pixels per project pixel.
    pub scale: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            scale: 1.0,
        }
    }
}

impl Viewport {
    /// Creates a viewport.
    #[must_use]
    pub const fn new(offset_x: f64, offset_y: f64, scale: f64) -> Self {
        Self {
            offset_x,
            offset_y,
            scale,
        }
    }

    /// Converts a canvas point back into project pixels.
    #[must_use]
    pub fn to_project(&self, x: f64, y: f64) -> Point {
        let scale = if self.scale.abs() < f64::EPSILON {
            1.0
        } else {
            self.scale
        };
        Point::new((x - self.offset_x) / scale, (y - self.offset_y) / scale)
    }

    /// Converts a project point into canvas pixels.
    #[must_use]
    pub fn to_canvas(&self, x: f64, y: f64) -> Point {
        Point::new(
            self.offset_x + x * self.scale,
            self.offset_y + y * self.scale,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_round_trip() {
        let viewport = Viewport::new(100.0, 50.0, 2.0);
        let canvas = viewport.to_canvas(10.0, 20.0);
        assert_eq!(canvas, Point::new(120.0, 90.0));
        assert_eq!(
            viewport.to_project(canvas.x, canvas.y),
            Point::new(10.0, 20.0)
        );
    }

    #[test]
    fn rect_edges() {
        let rect = Rect::new(2.0, 3.0, 4.0, 5.0);
        assert_eq!(rect.right(), 6.0);
        assert_eq!(rect.bottom(), 8.0);
        assert!(rect.is_positive());
    }
}
