//! Curves and color gradients evaluated over a particle lifetime.

/// A scalar value interpolated linearly between control points.
///
/// Curves are cloned into effects and evaluated identically by the CPU
/// backend and, later, the compute backend. Times are normalized to the
/// particle lifetime in `0..=1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    /// Control points sorted by time.
    pub points: Vec<CurvePoint>,
}

/// One control point of a [`Curve`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    /// Normalized lifetime time.
    pub time: f32,
    /// Scalar value at this time.
    pub value: f32,
}

impl Curve {
    /// Creates a constant curve.
    pub fn constant(value: f32) -> Self {
        Self {
            points: vec![CurvePoint { time: 0.0, value }],
        }
    }

    /// Creates a two-point linear curve.
    pub fn linear(start: f32, end: f32) -> Self {
        Self {
            points: vec![
                CurvePoint {
                    time: 0.0,
                    value: start,
                },
                CurvePoint {
                    time: 1.0,
                    value: end,
                },
            ],
        }
    }

    /// Creates a piecewise-linear curve from control points.
    ///
    /// Points are sorted by time and clamped to `0..=1`; an empty point list
    /// produces a constant `1.0` curve.
    pub fn new(mut points: Vec<CurvePoint>) -> Self {
        if points.is_empty() {
            return Self::constant(1.0);
        }
        for point in &mut points {
            point.time = point.time.clamp(0.0, 1.0);
        }
        points.sort_by(|a, b| a.time.total_cmp(&b.time));
        Self { points }
    }

    /// Evaluates the curve at normalized lifetime `t`.
    pub fn sample(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let Some(first) = self.points.first() else {
            return 1.0;
        };
        if t <= first.time {
            return first.value;
        }
        for pair in self.points.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if t <= b.time {
                let span = b.time - a.time;
                if span <= f32::EPSILON {
                    return b.value;
                }
                let alpha = (t - a.time) / span;
                return a.value + (b.value - a.value) * alpha;
            }
        }
        self.points.last().map_or(1.0, |point| point.value)
    }
}

impl Default for Curve {
    fn default() -> Self {
        Self::constant(1.0)
    }
}

/// A linear RGBA gradient evaluated over a particle lifetime.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorGradient {
    /// Color stops sorted by normalized lifetime time.
    pub stops: Vec<ColorStop>,
}

/// One color stop of a [`ColorGradient`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop {
    /// Normalized lifetime time.
    pub time: f32,
    /// Linear RGBA color.
    pub color: [f32; 4],
}

impl ColorGradient {
    /// Creates a gradient from color stops.
    ///
    /// Stops are clamped to `0..=1` and sorted. An empty list evaluates to
    /// opaque white.
    pub fn new(mut stops: Vec<ColorStop>) -> Self {
        if stops.is_empty() {
            return Self::constant([1.0, 1.0, 1.0, 1.0]);
        }
        for stop in &mut stops {
            stop.time = stop.time.clamp(0.0, 1.0);
        }
        stops.sort_by(|a, b| a.time.total_cmp(&b.time));
        Self { stops }
    }

    /// Creates a solid-color gradient.
    pub fn constant(color: [f32; 4]) -> Self {
        Self {
            stops: vec![ColorStop { time: 0.0, color }],
        }
    }

    /// Creates a two-stop gradient.
    pub fn linear(start: [f32; 4], end: [f32; 4]) -> Self {
        Self {
            stops: vec![
                ColorStop {
                    time: 0.0,
                    color: start,
                },
                ColorStop {
                    time: 1.0,
                    color: end,
                },
            ],
        }
    }

    /// Evaluates the gradient at normalized lifetime `t`.
    pub fn sample(&self, t: f32) -> [f32; 4] {
        let t = t.clamp(0.0, 1.0);
        let Some(first) = self.stops.first() else {
            return [1.0; 4];
        };
        if t <= first.time {
            return first.color;
        }
        for pair in self.stops.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if t <= b.time {
                let span = b.time - a.time;
                if span <= f32::EPSILON {
                    return b.color;
                }
                let alpha = (t - a.time) / span;
                return [
                    a.color[0] + (b.color[0] - a.color[0]) * alpha,
                    a.color[1] + (b.color[1] - a.color[1]) * alpha,
                    a.color[2] + (b.color[2] - a.color[2]) * alpha,
                    a.color[3] + (b.color[3] - a.color[3]) * alpha,
                ];
            }
        }
        self.stops.last().map_or([1.0; 4], |stop| stop.color)
    }
}

impl Default for ColorGradient {
    fn default() -> Self {
        Self::linear([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0])
    }
}

/// Inclusive random range for scalar spawn parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatRange {
    /// Lower bound.
    pub min: f32,
    /// Upper bound.
    pub max: f32,
}

impl FloatRange {
    /// Creates a range, swapping bounds if they are reversed.
    pub fn new(min: f32, max: f32) -> Self {
        if min <= max {
            Self { min, max }
        } else {
            Self { min: max, max: min }
        }
    }

    /// Creates a constant range.
    pub fn constant(value: f32) -> Self {
        Self {
            min: value,
            max: value,
        }
    }

    /// Returns a deterministic sample in the range from `unit` in `0..=1`.
    pub fn sample(&self, unit: f32) -> f32 {
        self.min + (self.max - self.min) * unit.clamp(0.0, 1.0)
    }
}

impl Default for FloatRange {
    fn default() -> Self {
        Self::constant(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_clamps_and_interpolates() {
        let curve = Curve::new(vec![
            CurvePoint {
                time: 0.5,
                value: 2.0,
            },
            CurvePoint {
                time: 0.0,
                value: 1.0,
            },
            CurvePoint {
                time: 1.0,
                value: 4.0,
            },
        ]);
        assert_eq!(curve.sample(-1.0), 1.0);
        assert!((curve.sample(0.5) - 2.0).abs() < 1e-6);
        assert!((curve.sample(0.75) - 3.0).abs() < 1e-6);
        assert_eq!(curve.sample(2.0), 4.0);
    }

    #[test]
    fn gradient_interpolates_alpha() {
        let gradient = ColorGradient::linear([1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0]);
        let middle = gradient.sample(0.5);
        assert!((middle[3] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn range_samples_with_fraction() {
        let range = FloatRange::new(4.0, 2.0);
        assert_eq!(range.min, 2.0);
        assert_eq!(range.max, 4.0);
        assert_eq!(range.sample(0.5), 3.0);
    }
}
