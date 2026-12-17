//! Fixed-timestep accumulation.
//!
//! Physics must advance in stable increments, independent of how fast the
//! renderer runs. [`FixedStep`] accumulates real frame time and reports how
//! many fixed steps to simulate, plus the alpha used to interpolate between the
//! last two poses for rendering.

/// Converts elapsed wall-clock time into a whole number of fixed steps.
///
/// Typical use in a frame:
///
/// ```
/// use ignit_physics::FixedStep;
///
/// let mut clock = FixedStep::new(60.0);
/// let steps = clock.advance(1.0 / 30.0);
/// assert_eq!(steps, 2);
/// assert!(clock.alpha() <= 1.0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedStep {
    step: f32,
    max_substeps: u32,
    max_frame_time: f32,
    accumulator: f32,
    last_substeps: u32,
}

impl FixedStep {
    /// Default upper bound on simulated substeps per frame.
    pub const DEFAULT_MAX_SUBSTEPS: u32 = 8;
    /// Default clamp for a single frame's elapsed time, in seconds.
    pub const DEFAULT_MAX_FRAME_TIME: f32 = 0.25;

    /// Creates a clock that steps `rate_hz` times per second.
    ///
    /// Rates at or below zero fall back to 60 Hz.
    pub fn new(rate_hz: f32) -> Self {
        let rate_hz = if rate_hz > 0.0 { rate_hz } else { 60.0 };

        Self {
            step: 1.0 / rate_hz,
            max_substeps: Self::DEFAULT_MAX_SUBSTEPS,
            max_frame_time: Self::DEFAULT_MAX_FRAME_TIME,
            accumulator: 0.0,
            last_substeps: 0,
        }
    }

    /// Overrides the maximum number of substeps simulated in one frame.
    ///
    /// Zero is treated as one: a frame must either simulate or leave all of
    /// its time in the accumulator.
    pub fn with_max_substeps(mut self, max_substeps: u32) -> Self {
        self.max_substeps = max_substeps.max(1);
        self
    }

    /// Overrides the clamp applied to a single frame's elapsed time.
    pub fn with_max_frame_time(mut self, max_frame_time: f32) -> Self {
        self.max_frame_time = max_frame_time.max(0.0);
        self
    }

    /// The fixed step duration in seconds.
    pub fn step(&self) -> f32 {
        self.step
    }

    /// The fixed step rate in hertz.
    pub fn rate_hz(&self) -> f32 {
        1.0 / self.step
    }

    /// Maximum number of fixed substeps simulated per frame.
    pub fn max_substeps(&self) -> u32 {
        self.max_substeps
    }

    /// Maximum elapsed frame time accepted by [`advance`](Self::advance).
    pub fn max_frame_time(&self) -> f32 {
        self.max_frame_time
    }

    /// Time left in the accumulator that has not been simulated yet.
    pub fn accumulator(&self) -> f32 {
        self.accumulator
    }

    /// Steps reported by the most recent [`advance`](Self::advance) call.
    pub fn last_substeps(&self) -> u32 {
        self.last_substeps
    }

    /// Adds `frame_time` seconds and returns how many fixed steps to run.
    ///
    /// The elapsed time is clamped to
    /// [`max_frame_time`](Self::max_frame_time), and the number of steps is
    /// capped at [`max_substeps`](Self::max_substeps). When the cap is hit the
    /// backlog is **dropped** rather than carried forward, which is what stops
    /// a slow frame from triggering a spiral of ever-growing catch-up work.
    pub fn advance(&mut self, frame_time: f32) -> u32 {
        let clamped = if frame_time.is_finite() {
            frame_time.clamp(0.0, self.max_frame_time)
        } else {
            0.0
        };
        self.accumulator += clamped;

        // Guard against the accumulator carrying a non-finite value forward.
        if !self.accumulator.is_finite() {
            self.accumulator = 0.0;
        }

        let mut steps = (self.accumulator / self.step) as u32;
        let capped = steps > self.max_substeps;
        if capped {
            steps = self.max_substeps;
        }

        self.accumulator -= steps as f32 * self.step;
        if capped {
            // Drop the backlog that we refused to simulate.
            self.accumulator = 0.0;
        }

        self.last_substeps = steps;
        steps
    }

    /// Fraction of a step left over, in `0.0..1.0`, for render interpolation.
    ///
    /// Interpolate from the previous pose to the current pose by this alpha.
    pub fn alpha(&self) -> f32 {
        (self.accumulator / self.step).clamp(0.0, 1.0)
    }

    /// Discards any accumulated time, e.g. after a pause or a scene reload.
    pub fn reset(&mut self) {
        self.accumulator = 0.0;
        self.last_substeps = 0;
    }
}

impl Default for FixedStep {
    fn default() -> Self {
        Self::new(60.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn default_is_sixty_hertz() {
        let clock = FixedStep::default();
        assert_close(clock.rate_hz(), 60.0);
        assert_eq!(clock.max_substeps(), FixedStep::DEFAULT_MAX_SUBSTEPS);
        assert_close(clock.step(), 1.0 / 60.0);
    }

    #[test]
    fn a_zero_length_frame_steps_zero_times() {
        let mut clock = FixedStep::new(60.0);
        assert_eq!(clock.advance(0.0), 0);
        assert_eq!(clock.alpha(), 0.0);
    }

    #[test]
    fn exactly_one_step_advances_once() {
        let mut clock = FixedStep::new(60.0);
        assert_eq!(clock.advance(clock.step()), 1);
        assert_eq!(clock.last_substeps(), 1);
    }

    #[test]
    fn multiple_steps_are_reported() {
        let mut clock = FixedStep::new(60.0);
        let step = clock.step();

        assert_eq!(clock.advance(step * 3.0), 3);
        assert_eq!(clock.last_substeps(), 3);
    }

    #[test]
    fn partial_time_accumulates_into_the_next_step() {
        let mut clock = FixedStep::new(60.0);
        let step = clock.step();

        assert_eq!(clock.advance(step * 0.5), 0);
        assert_close(clock.alpha(), 0.5);

        assert_eq!(clock.advance(step * 0.5), 1);
        assert_close(clock.alpha(), 0.0);
    }

    #[test]
    fn interpolation_alpha_stays_in_range() {
        let mut clock = FixedStep::new(10.0);
        for frame in [0.01, 0.05, 0.099, 0.1, 0.15] {
            clock.advance(frame);
            assert!((0.0..=1.0).contains(&clock.alpha()));
        }
    }

    #[test]
    fn long_frames_are_clamped_and_do_not_spiral() {
        let mut clock = FixedStep::new(60.0).with_max_substeps(4);

        // A ten-second stall must not queue ten seconds of simulation.
        let steps = clock.advance(10.0);
        assert_eq!(steps, 4);
        assert_close(clock.accumulator(), 0.0);

        // The next normal frame must behave normally again.
        assert_eq!(clock.advance(clock.step()), 1);
    }

    #[test]
    fn frame_time_is_clamped_to_the_configured_maximum() {
        let mut clock = FixedStep::new(60.0)
            .with_max_frame_time(0.05)
            .with_max_substeps(100);

        // 0.05s of allowance is three steps at 60 Hz.
        assert_eq!(clock.advance(1.0), 3);
    }

    #[test]
    fn zero_max_substeps_still_steps_once() {
        let mut clock = FixedStep::new(60.0).with_max_substeps(0);
        assert_eq!(clock.max_substeps(), 1);
        assert_eq!(clock.advance(1.0), 1);
    }

    #[test]
    fn non_finite_frame_time_is_ignored() {
        let mut clock = FixedStep::new(60.0);
        assert_eq!(clock.advance(f32::NAN), 0);
        assert_eq!(clock.advance(f32::INFINITY), 0);
        assert_eq!(clock.accumulator(), 0.0);
    }

    #[test]
    fn reset_clears_the_accumulator() {
        let mut clock = FixedStep::new(60.0);
        clock.advance(clock.step() * 1.5);
        assert!(clock.accumulator() > 0.0);

        clock.reset();
        assert_eq!(clock.accumulator(), 0.0);
        assert_eq!(clock.last_substeps(), 0);
    }

    #[test]
    fn non_positive_rates_fall_back_to_sixty_hertz() {
        assert_close(FixedStep::new(0.0).rate_hz(), 60.0);
        assert_close(FixedStep::new(-5.0).rate_hz(), 60.0);
    }
}
