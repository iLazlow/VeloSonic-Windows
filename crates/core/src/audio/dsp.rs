//! Ten-band peaking equalizer.
use crate::settings::EQ_FREQUENCIES;

const Q: f32 = 1.41;

#[derive(Clone, Copy, Default)]
struct Band {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Band {
    /// RBJ audio-EQ-cookbook peaking filter.
    fn peaking(frequency: f32, gain_db: f32, rate: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w = std::f32::consts::TAU * frequency / rate;
        let alpha = w.sin() / (2.0 * Q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: -2.0 * w.cos() / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * w.cos() / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }
}

#[derive(Default)]
pub struct Equalizer {
    bands: Vec<Band>,
    /// Two state values per band and channel (transposed direct form II).
    state: Vec<[f32; 2]>,
    channels: usize,
}

impl Equalizer {
    pub fn configure(&mut self, enabled: bool, gains: &[f32; 10], rate: u32, channels: usize) {
        let bands: Vec<Band> = EQ_FREQUENCIES
            .iter()
            .zip(gains)
            .filter(|(f, g)| enabled && g.abs() > 0.05 && **f < rate as f32 * 0.45)
            .map(|(f, g)| Band::peaking(*f, g.clamp(-12.0, 12.0), rate as f32))
            .collect();
        if bands.len() != self.bands.len() || channels != self.channels {
            self.state = vec![[0.0; 2]; bands.len() * channels];
        }
        self.bands = bands;
        self.channels = channels;
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        let channels = self.channels.max(1);
        for (i, sample) in samples.iter_mut().enumerate() {
            let channel = i % channels;
            let mut x = *sample;
            for (b, band) in self.bands.iter().enumerate() {
                let state = &mut self.state[b * channels + channel];
                let y = band.b0 * x + state[0];
                state[0] = band.b1 * x - band.a1 * y + state[1];
                state[1] = band.b2 * x - band.a2 * y;
                x = y;
            }
            *sample = x;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Peak amplitude of a sine after the filter has settled.
    fn response(gains: [f32; 10], frequency: f32) -> f32 {
        let rate = 48_000;
        let mut eq = Equalizer::default();
        eq.configure(true, &gains, rate, 1);
        let mut samples: Vec<f32> = (0..rate)
            .map(|i| (std::f32::consts::TAU * frequency * i as f32 / rate as f32).sin() * 0.1)
            .collect();
        eq.process(&mut samples);
        samples[rate as usize / 2..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()))
            / 0.1
    }

    #[test]
    fn boost_applies_at_the_band_frequency_only() {
        let mut gains = [0.0; 10];
        gains[5] = 6.0; // 1 kHz
        assert!((response(gains, 1000.0) - 2.0).abs() < 0.05);
        assert!((response(gains, 60.0) - 1.0).abs() < 0.05);
    }
}
