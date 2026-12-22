//! Radio stations at the loudness of the game's own (-14 LUFS). Broadcast audio is compressed hard and sits around
//! -8 to -10 LUFS; played as it comes it would be several dB louder than every other station on the wheel. The meter is
//! ITU-R BS.1770's K-weighting over 400 ms blocks (48 kHz), silent blocks (< -50 LUFS) left out, averaged over about
//! 8 s; the gain follows it at RAMP_DB_PER_S at most, so a quiet intro or a jingle does not pump the level.

pub const TARGET_LUFS: f64 = -14.0;
const RATE: f64 = 48000.0;
const BLOCK: usize = 19200;       // 400 ms
const GATE_LUFS: f64 = -50.0;
const AVG_S: f64 = 8.0;
const FIRST_AVG_S: f64 = 2.0;     // the first blocks of a station settle faster
const RAMP_DB_PER_S: f64 = 2.0;
const MIN_DB: f64 = -20.0;
const MAX_DB: f64 = 10.0;
/// where a new station starts before it is measured: typical broadcast loudness (about -9 LUFS)
pub const START_DB: f64 = -5.0;

#[derive(Clone, Copy)]
struct Biquad { b: [f64; 3], a: [f64; 2], z: [f64; 2] }

impl Biquad {
    const fn new(b: [f64; 3], a: [f64; 2]) -> Self { Biquad { b, a, z: [0.0; 2] } }
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// BS.1770 K-weighting at 48 kHz: the head's high shelf, then the RLB high pass.
const SHELF: Biquad = Biquad::new([1.53512485958697, -2.69169618940638, 1.19839281085285], [-1.69065929318241, 0.73248077421585]);
const HIGHPASS: Biquad = Biquad::new([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]);

pub struct Level {
    filt: [[Biquad; 2]; 2],
    acc: f64,
    n: usize,
    /// averaged mean square of the gated blocks (None: nothing measured yet)
    avg: Option<f64>,
    blocks: u32,
    gain_db: f64,
}

impl Default for Level { fn default() -> Self { Self::new() } }

impl Level {
    pub fn new() -> Self {
        Level { filt: [[SHELF, HIGHPASS]; 2], acc: 0.0, n: 0, avg: None, blocks: 0, gain_db: START_DB }
    }

    /// The station's loudness as measured so far (LUFS), None before the first sound.
    pub fn lufs(&self) -> Option<f64> { self.avg.map(|ms| -0.691 + 10.0 * ms.max(1e-12).log10()) }
    pub fn gain_db(&self) -> f64 { self.gain_db }

    /// Measure and level interleaved stereo 48 kHz audio in place.
    pub fn process(&mut self, x: &mut [f32]) {
        let frames = x.len() / 2;
        let g0 = self.gain_db;
        for i in 0..frames {
            for c in 0..2 {
                let shelved = self.filt[c][0].run(x[2 * i + c] as f64);
                let k = self.filt[c][1].run(shelved);
                self.acc += k * k;
            }
            self.n += 1;
            if self.n == BLOCK { self.block(); }
        }
        // the gain moves at most RAMP_DB_PER_S, smoothly across this chunk
        let want = self.lufs().map(|l| (TARGET_LUFS - l).clamp(MIN_DB, MAX_DB)).unwrap_or(START_DB);
        let max_step = RAMP_DB_PER_S * frames as f64 / RATE;
        let g1 = g0 + (want - g0).clamp(-max_step, max_step);
        self.gain_db = g1;
        let (a, b) = (10f64.powf(g0 / 20.0) as f32, 10f64.powf(g1 / 20.0) as f32);
        let d = if frames > 0 { (b - a) / frames as f32 } else { 0.0 };
        for i in 0..frames {
            let g = a + d * i as f32;
            for c in 0..2 { x[2 * i + c] = (x[2 * i + c] * g).clamp(-4.0, 4.0); }
        }
    }

    fn block(&mut self) {
        let ms = self.acc / BLOCK as f64; // the sum of both channels' mean squares
        self.acc = 0.0; self.n = 0;
        if -0.691 + 10.0 * ms.max(1e-12).log10() < GATE_LUFS { return; }
        self.blocks += 1;
        let secs = if self.blocks < 10 { FIRST_AVG_S } else { AVG_S };
        let a = (BLOCK as f64 / RATE) / secs;
        self.avg = Some(match self.avg { None => ms, Some(m) => m + (ms - m) * a });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32, secs: f64) -> Vec<f32> {
        let n = (RATE * secs) as usize;
        (0..n).flat_map(|i| { let v = (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / RATE).sin() as f32 * amp; [v, v] }).collect()
    }

    #[test]
    fn measures_a_1k_tone_like_bs1770() {
        // BS.1770: a 0 dBFS 1 kHz sine in one channel reads -3.01 LUFS, so in both channels 0 LUFS
        let mut l = Level::new();
        let mut x = tone(1.0, 3.0);
        for c in x.chunks_mut(4800) { l.process(c); }
        let v = l.lufs().unwrap();
        assert!(v.abs() < 0.2, "{v}");
    }

    #[test]
    fn brings_a_station_to_minus_14() {
        // a -20 dBFS sine in both channels reads -20 LUFS: +6 dB; a -6.02 dBFS one -6.02 LUFS: -7.98 dB
        for (amp, want) in [(0.1f32, 6.0f64), (0.5, -7.98)] {
            let mut l = Level::new();
            let mut x = tone(amp, 30.0);
            for c in x.chunks_mut(4800) { l.process(c); }
            assert!((l.gain_db() - want).abs() < 0.3, "amp {amp}: gain {}", l.gain_db());
            // the last two seconds, measured again, are at the target
            let mut y = x[x.len() - 192000..].to_vec();
            let mut m = Level::new();
            m.process(&mut y);
            let lufs = m.lufs().unwrap();
            assert!((lufs - TARGET_LUFS).abs() < 0.3, "amp {amp}: {lufs} LUFS");
        }
    }

    #[test]
    fn silence_changes_nothing() {
        let mut l = Level::new();
        let mut x = vec![0f32; 96000 * 2];
        l.process(&mut x);
        assert!(l.lufs().is_none());
        assert_eq!(l.gain_db(), START_DB);
    }
}
