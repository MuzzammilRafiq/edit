//! Adapted from core/time_envelopes.blood and core/ease.blood.
//! Use f64 to match JavaScript and keep custom curves composable.

pub fn ramp(t: u64, start: u64, duration: u64) -> f64 {
    if t <= start {
        0.0
    } else if t - start >= duration {
        1.0
    } else {
        (t - start) as f64 / duration as f64
    }
}

pub fn smoother(u: f64) -> f64 {
    let x = u.clamp(0., 1.);
    x * x * x * (x * (x * 6. - 15.) + 10.)
}

pub fn ease_window(t: u64, start: u64, duration: u64) -> f64 {
    smoother(ramp(t, start, duration))
}

pub fn flash(t: u64, at: u64, decay: u64) -> f64 {
    if t < at {
        0.
    } else {
        (1. - ramp(t, at, decay)).powi(3)
    }
}

/// CSS cubic-bezier(x1,y1,x2,y2). Vertical overshoot is intentional.
#[derive(Clone, Copy, Debug)]
pub struct Bezier(pub f64, pub f64, pub f64, pub f64);

impl Bezier {
    pub const SNAP: Self = Self(0.16, 1., 0.30, 1.);
    pub const WHIP: Self = Self(0.83, 0., 0.17, 1.);
    pub const EXIT: Self = Self(0.70, 0., 0.84, 0.);

    pub fn at(self, progress: f64) -> f64 {
        let Self(x1, y1, x2, y2) = self;
        let (x1, x2) = (x1.clamp(0., 1.), x2.clamp(0., 1.));
        let u = progress.clamp(0., 1.);
        if u == 0. || u == 1. {
            return u;
        }
        let coord = |t: f64, a: f64, b: f64| {
            let s = 1. - t;
            3. * s * s * t * a + 3. * s * t * t * b + t * t * t
        };
        // Safeguard Newton's step with bisection on nearly flat segments.
        let (mut lo, mut hi, mut t) = (0., 1., u);
        for _ in 0..52 {
            let delta = coord(t, x1, x2) - u;
            if delta.abs() < 1e-12 {
                break;
            }
            if delta < 0. {
                lo = t
            } else {
                hi = t
            }
            let s = 1. - t;
            let slope = 3. * (s * s * x1 + 2. * s * t * (x2 - x1) + t * t * (1. - x2));
            let next = t - delta / slope;
            t = if slope > 1e-6 && next > lo && next < hi {
                next
            } else {
                (lo + hi) * 0.5
            };
        }
        coord(t, y1, y2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn impulse_and_clamped_endpoints() {
        assert_eq!(ramp(8, 8, 0), 0.);
        assert_eq!(ramp(9, 8, 0), 1.);
        assert_eq!(flash(7, 8, 0), 0.);
        assert_eq!(flash(8, 8, 0), 1.);
        assert_eq!(flash(10, 8, 4), 0.125);
        assert_eq!(ease_window(10, 8, 4), 0.5);
    }
    #[test]
    fn curves_handle_flat_tangents_and_overshoot() {
        assert_eq!(Bezier::WHIP.at(0.5), 0.5);
        assert!(Bezier::SNAP.at(0.3) > 0.8);
        assert!(Bezier(0., 1.5, 1., 1.5).at(0.5) > 1.);
        for i in 0..=100 {
            let u = i as f64 / 100.;
            assert!((Bezier(1., 1., 0., 0.).at(u) - u).abs() < 1e-9);
        }
    }
}
