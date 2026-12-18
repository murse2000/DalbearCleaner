//! Rolling 60-second physical memory usage history.

pub const TREND_SAMPLES: usize = 60;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trend {
    samples: Vec<f32>,
}

impl Trend {
    pub fn push(&mut self, pct: f64) {
        let clamped = if pct.is_finite() {
            pct.clamp(0.0, 100.0)
        } else {
            0.0
        };
        if self.samples.len() == TREND_SAMPLES {
            self.samples.remove(0);
        }
        self.samples.push(clamped as f32);
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trend_keeps_last_60_samples_in_order_and_clamps() {
        let mut t = Trend::default();
        for i in 0..70 {
            t.push(i as f64);
        }
        assert_eq!(t.samples().len(), TREND_SAMPLES);
        assert_eq!(t.samples()[0], 10.0);
        assert_eq!(t.samples()[TREND_SAMPLES - 1], 69.0);

        let mut clamp = Trend::default();
        clamp.push(-5.0);
        clamp.push(150.0);
        clamp.push(f64::NAN);
        assert_eq!(clamp.samples(), &[0.0, 100.0, 0.0]);
        assert!(Trend::default().samples().is_empty());
    }
}
