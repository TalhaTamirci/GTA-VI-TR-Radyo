//! One radio stream on a thread of its own: the HTTP(S) body -> ICY metadata split off (icy.rs) -> whole frames
//! (frames.rs) -> Windows' decoder (decode.rs) -> 48 kHz stereo (resample.rs) -> the game's loudness (level.rs) ->
//! a FIFO the feed thread (radio.rs) hands to the game a little at a time. A dropped connection is retried (1, 2, 4, 8,
//! 15 s apart) for as long as the player runs; the station's level is kept across retries.
use crate::frames::{self, Framer};
use crate::{decode::Decoder, icy::Icy, level::Level, log, net, resample::Resampler};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const RATE: u32 = 48000;
/// The FIFO never holds more than this: past it the clocks drifted apart, and it is cut back to TRIM_TO (a single
/// skip). A server's burst on connect must fit: StreamTheWorld sends up to 40 s at once (Virgin, 2026-12-22).
const MAX_FIFO_S: f64 = 60.0;
const TRIM_TO_S: f64 = 20.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum State { Connecting = 0, Playing = 1, Retrying = 2, Stopped = 3 }

pub struct Shared {
    fifo: Mutex<VecDeque<f32>>,
    title: Mutex<Option<String>>,
    state: AtomicU8,
    stop: AtomicBool,
    pub bytes: AtomicU64,
    pub trims: AtomicU64,
    info: Mutex<String>,
}

impl Shared {
    pub fn state(&self) -> State {
        match self.state.load(Ordering::Relaxed) { 0 => State::Connecting, 1 => State::Playing, 2 => State::Retrying, _ => State::Stopped }
    }
    fn set_state(&self, s: State) { self.state.store(s as u8, Ordering::Relaxed); }
    fn fifo(&self) -> std::sync::MutexGuard<'_, VecDeque<f32>> { self.fifo.lock().unwrap_or_else(|p| p.into_inner()) }
    /// Frames (stereo) waiting.
    pub fn buffered(&self) -> usize { self.fifo().len() / 2 }
    /// Up to `frames` frames into `out` (interleaved stereo): the count taken.
    pub fn take(&self, frames: usize, out: &mut Vec<f32>) -> usize {
        let mut f = self.fifo();
        let n = frames.min(f.len() / 2);
        out.extend(f.drain(..n * 2));
        n
    }
    pub fn clear(&self) { self.fifo().clear(); }
    /// Drop all but the newest `frames` frames.
    pub fn keep_latest(&self, frames: usize) {
        let mut f = self.fifo();
        if f.len() > frames * 2 { let cut = f.len() - frames * 2; f.drain(..cut); }
    }
    /// A new StreamTitle since the last call (Some("") = cleared).
    pub fn take_title(&self) -> Option<String> { self.title.lock().ok().and_then(|mut t| t.take()) }
    /// codec / rates / server name, once connected (for the log)
    pub fn info(&self) -> String { self.info.lock().map(|s| s.clone()).unwrap_or_default() }
    fn push(&self, pcm: &[f32]) {
        let mut f = self.fifo();
        f.extend(pcm.iter().copied());
        if f.len() as f64 > MAX_FIFO_S * RATE as f64 * 2.0 {
            let cut = f.len() - (TRIM_TO_S * RATE as f64 * 2.0) as usize;
            f.drain(..cut & !1);
            self.trims.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub struct Player { pub shared: Arc<Shared>, thread: Option<std::thread::JoinHandle<()>>, pub name: String }

impl Player {
    pub fn start(name: &str, url: &str) -> Player {
        let shared = Arc::new(Shared {
            fifo: Mutex::new(VecDeque::with_capacity((RATE as usize) * 2 * 8)), title: Mutex::new(None),
            state: AtomicU8::new(State::Connecting as u8), stop: AtomicBool::new(false), bytes: AtomicU64::new(0),
            trims: AtomicU64::new(0), info: Mutex::new(String::new()),
        });
        let (s, n, u) = (shared.clone(), name.to_string(), url.to_string());
        let thread = std::thread::Builder::new().name("tr_radio stream".into()).spawn(move || run(&s, &n, &u))
            .map_err(|e| log(&format!("player: thread spawn failed: {e}"))).ok();
        Player { shared, thread, name: name.to_string() }
    }

    /// Ask the thread to stop. It ends by itself at its next read (a stalled server: its timeout, 15 s at most);
    /// nothing waits for it.
    pub fn stop(mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.clear();
        drop(self.thread.take());
    }

    /// Stop and wait up to `max` for the thread to be gone (DLL unload). False: still running.
    pub fn stop_wait(mut self, max: Duration) -> bool {
        self.shared.stop.store(true, Ordering::SeqCst);
        let Some(h) = self.thread.take() else { return true };
        let t0 = Instant::now();
        while !h.is_finished() {
            if t0.elapsed() > max { return false; }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = h.join();
        true
    }
}

fn run(s: &Shared, name: &str, url: &str) {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut level = Level::new();
    let mut fails = 0u32;
    let mut last_err = String::new();
    while !s.stop.load(Ordering::SeqCst) {
        s.set_state(if fails == 0 { State::Connecting } else { State::Retrying });
        let t0 = Instant::now();
        match session(s, name, url, &mut level) {
            Ok(()) => {}
            Err(e) => {
                if s.stop.load(Ordering::SeqCst) { break; }
                if e != last_err { log(&format!("player: {name}: {e}")); last_err = e; }
            }
        }
        if s.stop.load(Ordering::SeqCst) { break; }
        // a session that played a while starts the backoff over
        if t0.elapsed() > Duration::from_secs(60) { fails = 0; }
        let wait = [1u64, 2, 4, 8, 15][(fails as usize).min(4)];
        fails += 1;
        s.set_state(State::Retrying);
        for _ in 0..wait * 10 {
            if s.stop.load(Ordering::SeqCst) { break; }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    s.set_state(State::Stopped);
    unsafe { windows::Win32::System::Com::CoUninitialize(); }
}

/// One connection, until it ends, fails or the player is stopped.
fn session(s: &Shared, _name: &str, url: &str, level: &mut Level) -> Result<(), String> {
    let mut r = net::get(url, net::STREAM_AGENT, true, 15_000)?;
    if r.status != 200 { return Err(format!("HTTP {}", r.status)); }
    let ct = r.content_type.to_ascii_lowercase();
    if ct.contains("mpegurl") || ct.contains("x-scpls") || ct.contains("ogg") || ct.contains("opus") || ct.contains("text/html") {
        return Err(format!("unsupported stream type {ct} (HLS, playlists and Ogg are not played; give the station's direct MP3/AAC address)"));
    }
    let mut icy = Icy::new(r.metaint);
    let mut buf = vec![0u8; 16 << 10];
    let mut audio = Vec::with_capacity(32 << 10);
    let mut head = Vec::new();
    // the codec: from the Content-Type, else from the first frames
    let codec = match frames::codec_from_type(&ct) {
        Some(c) => c,
        None => loop {
            let n = r.read(&mut buf)?;
            if n == 0 { return Err("the stream ended before its codec was known".into()); }
            if let Some(t) = icy.feed(&buf[..n], &mut head) { set_title(s, t); }
            if let Some(c) = frames::sniff(&head) { break c; }
            if head.len() > 256 << 10 { return Err(format!("no MP3 or AAC frames in the stream ({ct})")); }
        },
    };
    let mut framer = Framer::new(codec);
    framer.push(&head);
    let mut dec: Option<Decoder> = None;
    let mut rs: Option<(u32, Resampler)> = None;
    let mut pcm = Vec::with_capacity(16 << 10);
    let mut out = Vec::with_capacity(32 << 10);
    let mut told = false;
    let mut header_hz = 0u32;
    loop {
        if s.stop.load(Ordering::SeqCst) { return Ok(()); }
        while let Some((f, bytes)) = framer.next() {
            if dec.is_none() {
                header_hz = f.sample_rate;
                dec = Some(Decoder::new(&f).map_err(|e| format!("decoder for {codec:?} {} Hz {} ch: {e}", f.sample_rate, f.channels))?);
            }
            if let Some(d) = dec.as_mut() {
                if let Err(e) = d.feed(bytes, &mut pcm) {
                    // one bad frame is skipped; a decoder that keeps failing ends the session (a new one is made)
                    if d.frames_in < 4 { return Err(format!("decoding: {e}")); }
                }
            }
        }
        if let Some(d) = dec.as_ref() {
            if !pcm.is_empty() {
                let rate = d.rate();
                if rs.as_ref().map(|(r, _)| *r) != Some(rate) {
                    rs = Some((rate, Resampler::new(rate, RATE)));
                    let what = format!("{codec:?}, {rate} Hz from the decoder ({header_hz} Hz in the frame headers), {}{}",
                        r.content_type, if r.icy_name.is_empty() { String::new() } else { format!(", server name {:?}", r.icy_name) });
                    if let Ok(mut i) = s.info.lock() { *i = what; }
                }
                if let Some((_, rsm)) = rs.as_mut() { rsm.process(&pcm, &mut out); }
                pcm.clear();
                if !out.is_empty() {
                    level.process(&mut out);
                    s.push(&out);
                    out.clear();
                    if !told { told = true; s.set_state(State::Playing); }
                }
            }
        }
        let n = r.read(&mut buf)?;
        if n == 0 { return Err("the server ended the stream".into()); }
        s.bytes.fetch_add(n as u64, Ordering::Relaxed);
        audio.clear();
        if let Some(t) = icy.feed(&buf[..n], &mut audio) { set_title(s, t); }
        framer.push(&audio);
    }
}

fn set_title(s: &Shared, t: String) {
    if let Ok(mut title) = s.title.lock() { *title = Some(t); }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real station, end to end (network, Windows' decoders, resampler, level), outside the game:
    /// TR_RADIO_URLS="<url>;<url>" cargo test --lib live_streams -- --ignored --nocapture
    /// Each one plays 12 s into a FIFO; the audio must be there, at 48 kHz, not silent, near -14 LUFS.
    #[test]
    #[ignore]
    fn live_streams() {
        let urls = std::env::var("TR_RADIO_URLS").unwrap_or_default();
        let mut failed = Vec::new();
        for url in urls.split(';').filter(|u| !u.is_empty()) {
            let p = Player::start("test", url);
            let t0 = Instant::now();
            let mut got: Vec<f32> = Vec::new();
            let mut titles = Vec::new();
            while t0.elapsed() < Duration::from_secs(12) {
                std::thread::sleep(Duration::from_millis(200));
                p.shared.take(usize::MAX, &mut got);
                if let Some(t) = p.shared.take_title() { titles.push(t); }
            }
            let secs = got.len() as f64 / 2.0 / RATE as f64;
            let tail = &got[got.len().saturating_sub(RATE as usize * 2 * 4)..];
            let mut m = Level::new();
            let mut y = tail.to_vec();
            m.process(&mut y);
            let peak = tail.iter().fold(0f32, |a, &v| a.max(v.abs()));
            println!("{url}\n  {}\n  {secs:.1} s of audio in 12 s, last 4 s at {:?} LUFS, peak {peak:.2}, state {:?}, {} KB read, titles {titles:?}",
                p.shared.info(), m.lufs().map(|l| (l * 10.0).round() / 10.0), p.shared.state(), p.shared.bytes.load(Ordering::Relaxed) / 1024);
            if secs < 8.0 || m.lufs().map_or(true, |l| l < -30.0) { failed.push(url.to_string()); }
            p.stop_wait(Duration::from_secs(20));
        }
        assert!(failed.is_empty(), "no good audio from {failed:?}");
    }
}
