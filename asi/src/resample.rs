//! Stereo sample-rate conversion to the game's mixer rate (48 kHz): windowed-sinc, 32 taps, 256 phases interpolated.
//! Radio streams come at 44.1 kHz (most), 48, 32, 24 or 22.05 kHz.

const TAPS: usize = 32;
const PHASES: usize = 256;

pub struct Resampler {
    /// input frames per output frame
    step: f64,
    /// position of the next output frame, in input frames from the start of `buf`
    pos: f64,
    /// pending input, interleaved stereo; starts with TAPS / 2 frames of silence (history)
    buf: Vec<f32>,
    /// (PHASES + 1) x TAPS kernel; phase p is the kernel shifted by p / PHASES of a frame
    table: Vec<f32>,
    pass: bool,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let step = from as f64 / to as f64;
        // cutoff (cycles per input frame), a little under the lower Nyquist
        let fc = 0.5 * (to as f64 / from as f64).min(1.0) * 0.91;
        let mut table = vec![0f32; (PHASES + 1) * TAPS];
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let mut sum = 0.0;
            let row = &mut table[p * TAPS..(p + 1) * TAPS];
            for (k, v) in row.iter_mut().enumerate() {
                // tap k sits at input offset (k - TAPS/2 + 1) from the frame before the output position
                let x = k as f64 - (TAPS / 2 - 1) as f64 - frac;
                let sinc = if x.abs() < 1e-9 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x) };
                let w = x / (TAPS as f64 / 2.0); // -1..1
                let blackman = if w.abs() >= 1.0 { 0.0 } else {
                    0.42 + 0.5 * (std::f64::consts::PI * w).cos() + 0.08 * (2.0 * std::f64::consts::PI * w).cos()
                };
                let h = sinc * blackman;
                *v = h as f32;
                sum += h;
            }
            for v in row.iter_mut() { *v = (*v as f64 / sum) as f32; } // unity gain at DC for every phase
        }
        Resampler { step, pos: 0.0, buf: vec![0.0; TAPS], table, pass: from == to }
    }

    /// Resample interleaved stereo `input`, appending to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.pass { out.extend_from_slice(input); return; }
        self.buf.extend_from_slice(input);
        let frames = self.buf.len() / 2;
        // an output at pos needs input frames floor(pos) - TAPS/2 + 1 ..= floor(pos) + TAPS/2 (offset by TAPS/2 history)
        while (self.pos as usize) + TAPS < frames {
            let i = self.pos as usize;
            let f = (self.pos - i as f64) * PHASES as f64;
            let p = f as usize;
            let t = (f - p as f64) as f32;
            let (h0, h1) = (&self.table[p * TAPS..(p + 1) * TAPS], &self.table[(p + 1) * TAPS..(p + 2) * TAPS]);
            let (mut l, mut r) = (0f32, 0f32);
            let base = (i + 1) * 2; // frame i + 1 - TAPS/2 + TAPS/2 (history)
            for k in 0..TAPS {
                let h = h0[k] + (h1[k] - h0[k]) * t;
                l += self.buf[base + 2 * k] * h;
                r += self.buf[base + 2 * k + 1] * h;
            }
            out.push(l); out.push(r);
            self.pos += self.step;
        }
        // drop what no later output needs
        let keep_from = (self.pos as usize).min(frames);
        if keep_from > 0 {
            self.buf.drain(..keep_from * 2);
            self.pos -= keep_from as f64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, secs: f64) -> Vec<f32> {
        let n = (rate as f64 * secs) as usize;
        (0..n).flat_map(|i| { let v = (2.0 * std::f64::consts::PI * hz * i as f64 / rate as f64).sin() as f32 * 0.5; [v, -v] }).collect()
    }
    /// amplitude of `hz` in a mono signal (Goertzel), as a fraction of a full-scale sine
    fn level(x: &[f32], rate: u32, hz: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * hz / rate as f64;
        let (mut s1, mut s2) = (0.0, 0.0);
        for &v in x { let s = v as f64 + 2.0 * w.cos() * s1 - s2; s2 = s1; s1 = s; }
        let p = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
        2.0 * p.sqrt() / x.len() as f64
    }

    #[test]
    fn converts_44k1_to_48k() {
        let input = sine(44100, 1000.0, 1.0);
        let mut rs = Resampler::new(44100, 48000);
        let mut out = Vec::new();
        for c in input.chunks(2 * 377) { rs.process(c, &mut out); } // odd chunk sizes
        let frames = out.len() / 2;
        // all but the last TAPS input frames (they wait for the next chunk)
        assert!((frames as i64 - 48000).abs() < 60, "{frames} frames");
        let left: Vec<f32> = out.iter().step_by(2).skip(200).take(40000).copied().collect();
        let right: Vec<f32> = out.iter().skip(1).step_by(2).skip(200).take(40000).copied().collect();
        let a = level(&left, 48000, 1000.0);
        assert!((a - 0.5).abs() < 0.01, "1 kHz at {a}");
        assert!(level(&left, 48000, 3000.0) < 0.001, "no other tones");
        assert!((level(&right, 48000, 1000.0) - 0.5).abs() < 0.01);
        assert!(left.iter().zip(&right).all(|(l, r)| (l + r).abs() < 1e-4), "channels stay apart");
    }

    #[test]
    fn converts_22k05_to_48k_and_filters_nothing_audible() {
        let input = sine(22050, 5000.0, 0.5);
        let mut rs = Resampler::new(22050, 48000);
        let mut out = Vec::new();
        rs.process(&input, &mut out);
        let left: Vec<f32> = out.iter().step_by(2).skip(200).take(20000).copied().collect();
        assert!((level(&left, 48000, 5000.0) - 0.5).abs() < 0.02);
        assert!(level(&left, 48000, 22050.0 - 5000.0) < 0.005, "no image");
    }

    #[test]
    fn same_rate_passes_through() {
        let input = sine(48000, 440.0, 0.1);
        let mut rs = Resampler::new(48000, 48000);
        let mut out = Vec::new();
        rs.process(&input, &mut out);
        assert_eq!(out, input);
    }
}
