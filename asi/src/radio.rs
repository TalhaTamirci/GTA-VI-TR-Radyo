//! The TR Radyo station's controller (in place of upstream's Spotify link, link.rs). One thread polls every 100 ms:
//! - the game: is our station heard (the player's radio on it, or the game still playing it for the player after they
//!   got out, or a radio in the world the player tuned to it with its wheel; the same rules as link.rs);
//! - while it is: the current radio's stream runs (player.rs) and the feed thread hands it to the game's wave players
//!   (inject.rs) a little at a time; its StreamTitle goes into the wheel's song text, its name onto the wheel, its logo
//!   onto the station icon;
//! - the controller (pad.rs, d-pad left + B / X) changes the radio, only while the station is heard;
//! - leaving the station, the stream stays connected GRACE (coming back is instant), then it is closed.
use crate::game::*;
use crate::player::{Player, Shared, State};
use crate::stations::{self, Config, Resolved};
use crate::{icy, log, songs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);
static THREADS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());
/// The stream the feed thread hands to the game (None: nothing to play).
static CURRENT: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
/// The game is playing our station for the player: the feed thread feeds.
static WANT: AtomicBool = AtomicBool::new(false);
pub static UNDERRUNS: AtomicU64 = AtomicU64::new(0);

const GRACE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);
/// The ring is topped up to TOP whenever it holds less than LOW (frames at 48 kHz; inject.rs skips above RING_HIGH).
const LOW: u32 = 4800;
const TOP: u32 = 9600;
/// Feeding starts once this much is buffered (frames), and after an underrun (the network stalled) once REBUFFER is.
const START: usize = 24000;
const REBUFFER: usize = 48000;
/// While the station is not heard the stream runs on (GRACE) but only the newest audio is kept (frames).
const IDLE_KEEP: usize = 96000;

pub fn start() {
    let mut t = match THREADS.lock() { Ok(t) => t, Err(_) => return };
    if !t.is_empty() { return; }
    STOP.store(false, Ordering::SeqCst);
    for (name, f) in [("tr_radio", run as fn()), ("tr_radio feed", feed as fn())] {
        match std::thread::Builder::new().name(name.into()).spawn(f) {
            Ok(h) => t.push(h),
            Err(e) => log(&format!("radio: {name} thread spawn failed: {e}")),
        }
    }
    log("radio: threads started");
}

/// DllMain detach: ask the threads to end (they hold nothing of the game's).
pub fn on_detach() { STOP.store(true, Ordering::SeqCst); WANT.store(false, Ordering::SeqCst); }

fn current() -> Option<Arc<Shared>> { CURRENT.lock().ok().and_then(|c| c.clone()) }
fn set_current(s: Option<Arc<Shared>>) { if let Ok(mut c) = CURRENT.lock() { *c = s; } }

/// The feed thread: keeps 100-200 ms of the stream queued in inject.rs's ring while the station is heard.
fn feed() {
    let mut primed = false;
    let mut last: *const Shared = std::ptr::null();
    let mut buf: Vec<f32> = Vec::with_capacity(TOP as usize * 2);
    while !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
        let cur = if WANT.load(Ordering::Relaxed) { current() } else { None };
        let Some(s) = cur else {
            if crate::inject::feeding() { crate::inject::set_radio_feed(false); }
            primed = false;
            crate::dance::MUSIC.store(false, Ordering::Relaxed);
            continue;
        };
        if !crate::inject::feeding() { crate::inject::set_radio_feed(true); }
        // another radio (a channel change): it buffers before it plays, like the first one
        if Arc::as_ptr(&s) != last { last = Arc::as_ptr(&s); primed = false; }
        if !primed {
            // half a second in hand before the first block (a server's burst on connect usually gives several)
            if s.buffered() < START { continue; }
            primed = true;
        }
        let q = crate::inject::queued_frames();
        if q < LOW {
            buf.clear();
            let n = s.take((TOP - q) as usize, &mut buf);
            if n == 0 {
                primed = false;
                UNDERRUNS.fetch_add(1, Ordering::Relaxed);
                // wait for a second of audio again before going on (a stall would otherwise stutter)
                while !STOP.load(Ordering::SeqCst) && WANT.load(Ordering::Relaxed) && s.buffered() < REBUFFER {
                    std::thread::sleep(Duration::from_millis(20));
                    if current().map_or(true, |c| !Arc::ptr_eq(&c, &s)) { break; }
                }
                continue;
            }
            crate::inject::push_pcm(&buf);
        }
        crate::dance::MUSIC.store(primed, Ordering::Relaxed);
    }
    crate::inject::set_radio_feed(false);
}

// ---- is our station heard? (link.rs's rules, unchanged) ----

const GAME_PLAYS_WINDOW_MS: u64 = 600;
static HITS_SEEN: AtomicU64 = AtomicU64::new(0);
static HITS_AT_MS: AtomicU64 = AtomicU64::new(0);
static GAME_PLAYS: AtomicBool = AtomicBool::new(false);
static OWN_AT_MS: AtomicU64 = AtomicU64::new(0);
const OWN_GAP_MS: u64 = 5000;
static TICK_AT_MS: AtomicU64 = AtomicU64::new(0);
static WHEEL_TAKEN: AtomicU64 = AtomicU64::new(0);
static WHEEL_AWAY: AtomicBool = AtomicBool::new(false);
static OWN_BY_WHEEL: AtomicBool = AtomicBool::new(false);

fn wheel_since(w: u64, taken: u64) -> (bool, bool) {
    if w >> 2 == taken >> 2 || w & 2 != 0 { (false, false) } else if w & 1 == 1 { (true, false) } else { (false, true) }
}
fn tuned_away(by_radio: bool, wheel_ours: bool, wheel_other: bool, was: bool) -> bool { !(by_radio || wheel_ours) && (wheel_other || was) }
fn own_by_wheel(by_radio: bool, wheel_ours: bool, was: bool) -> bool { !by_radio && (wheel_ours || was) }
fn own_credit(by_radio: bool, other: bool, plays: bool, at_ms: u64, prev_ms: u64, now_ms: u64) -> u64 {
    if by_radio || (plays && !other && own_alive(at_ms, prev_ms, now_ms)) { now_ms } else { at_ms }
}
fn own_alive(at_ms: u64, prev_ms: u64, now_ms: u64) -> bool { at_ms != 0 && (at_ms == prev_ms || now_ms.saturating_sub(at_ms) <= OWN_GAP_MS) }
fn uptime_ms() -> u64 { static T0: OnceLock<Instant> = OnceLock::new(); T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1 }

fn game_plays_us() -> bool {
    let hits = crate::inject::HITS.load(Ordering::Relaxed);
    let now = uptime_ms();
    if HITS_SEEN.swap(hits, Ordering::Relaxed) != hits { HITS_AT_MS.store(now, Ordering::Relaxed); }
    let at = HITS_AT_MS.load(Ordering::Relaxed);
    let plays = at != 0 && now - at < GAME_PLAYS_WINDOW_MS;
    if GAME_PLAYS.swap(plays, Ordering::Relaxed) != plays {
        log(&format!("radio: the game {} our station (wave player hits {hits})", if plays { "plays" } else { "stopped playing" }));
    }
    plays
}

/// One look at the game: (heard, by the player's own radio right now). Updates the own-radio state (this thread only).
fn watch() -> (bool, bool) {
    let image = crate::image_base();
    let r = if image != 0 { radio_object(image) } else { 0 };
    let clone = crate::setup::CLONE.load(Ordering::Relaxed);
    if r == 0 || clone == 0 { return (false, false); }
    let (cur, on) = (unsafe { player_station(image, r) }, radio_on(r));
    let by_radio = cur == clone && on;
    let plays = game_plays_us();
    let other = on && cur != 0 && cur != clone;
    let (now, prev) = (uptime_ms(), TICK_AT_MS.load(Ordering::Relaxed));
    let w = songs::WHEEL.load(Ordering::Relaxed);
    let (wheel_ours, wheel_other) = wheel_since(w, WHEEL_TAKEN.swap(w, Ordering::Relaxed));
    let away = tuned_away(by_radio, wheel_ours, wheel_other, WHEEL_AWAY.load(Ordering::Relaxed));
    let by_wheel = own_by_wheel(by_radio, wheel_ours, OWN_BY_WHEEL.load(Ordering::Relaxed));
    OWN_BY_WHEEL.store(by_wheel, Ordering::Relaxed);
    WHEEL_AWAY.store(away, Ordering::Relaxed);
    let own_at = own_credit(by_radio || wheel_ours, other || (away && by_wheel), plays, OWN_AT_MS.load(Ordering::Relaxed), prev, now);
    OWN_AT_MS.store(own_at, Ordering::Relaxed);
    TICK_AT_MS.store(now, Ordering::Relaxed);
    let own = plays && own_alive(own_at, prev, now);
    ((by_radio || own) && !crate::close::closing(), by_radio)
}

// ---- the controller ----

struct Radio {
    cfg: Config,
    found: Arc<Mutex<Vec<Resolved>>>,
    idx: usize,
    player: Option<Player>,
    left_at: Option<Instant>,
    shown_logo: Option<Option<u64>>,
    last_state: Option<State>,
    last_song: (String, String),
    title_seen: bool,
    last_stats: Instant,
    last_want: bool,
}

impl Radio {
    fn name(&self) -> String { self.cfg.stations[self.idx].name.clone() }

    fn song(&mut self, title: &str, artist: &str) {
        let s = (title.to_string(), artist.to_string());
        if s != self.last_song {
            unsafe { songs::set_song(title, artist); }
            log(&format!("radio: song text -> {title} / {artist}"));
            self.last_song = s;
        }
    }

    /// The wheel shows this radio: its name, its logo (or the TR Radyo icon), what it plays.
    fn show(&mut self) {
        let clone = crate::setup::CLONE.load(Ordering::SeqCst);
        if clone != 0 { unsafe { crate::setup::write_name(clone + crate::setup::NAME_OFF, &self.name()); } }
        self.shown_logo = None; // logo() puts it up
        self.title_seen = false;
        let name = self.name();
        self.song("Canlı yayın", &name);
    }

    fn logo(&mut self) {
        let want = self.found.lock().ok().and_then(|f| f.get(self.idx).and_then(|r| r.logo.clone()));
        let key = want.as_ref().map(|(h, _)| *h);
        if self.shown_logo == Some(key) { return; }
        // a logo still being looked up: the icon stays as it is until it is known
        let done = self.found.lock().ok().map_or(true, |f| f.get(self.idx).map_or(true, |r| r.done));
        if key.is_none() && !done { return; }
        crate::icon::show_art(want);
        self.shown_logo = Some(key);
    }

    fn url(&self) -> Option<String> {
        self.cfg.stations[self.idx].url.clone()
            .or_else(|| self.found.lock().ok().and_then(|f| f.get(self.idx).and_then(|r| r.url.clone())))
    }

    fn stop_player(&mut self) {
        set_current(None);
        if let Some(p) = self.player.take() { log(&format!("radio: {} closed", p.name)); p.stop(); }
        self.last_state = None;
    }

    fn start_player(&mut self) {
        let Some(url) = self.url() else {
            let done = self.found.lock().ok().map_or(true, |f| f.get(self.idx).map_or(true, |r| r.done));
            let name = self.name();
            if done { self.song("Yayın adresi bulunamadı", &name); } else { self.song("Aranıyor…", &name); }
            return;
        };
        log(&format!("radio: {} -> {url}", self.name()));
        let p = Player::start(&self.name(), &url);
        set_current(Some(p.shared.clone()));
        self.player = Some(p);
        self.last_state = None;
    }

    fn switch(&mut self, step: isize) {
        let n = self.cfg.stations.len() as isize;
        self.idx = ((self.idx as isize + step).rem_euclid(n)) as usize;
        log(&format!("radio: channel -> {} ({}/{n})", self.name(), self.idx + 1));
        stations::save_last(&self.name());
        let was = self.player.is_some();
        self.stop_player();
        self.show();
        if was { self.start_player(); }
    }

    fn tick(&mut self) {
        let (want, _by_radio) = watch();
        WANT.store(want, Ordering::Relaxed);
        if want != self.last_want { log(&format!("radio: station {}", if want { "on" } else { "off" })); self.last_want = want; }
        for (at, k) in crate::pad::take() {
            if !crate::pad::fresh(at) { continue; }
            if !want { log("pad: channel change ignored (the TR Radyo station is not playing)"); continue; }
            self.switch(if k == crate::pad::Skip::Next { 1 } else { -1 });
        }
        if want {
            self.left_at = None;
            if self.player.is_none() { self.start_player(); }
        } else if let Some(p) = self.player.as_ref() {
            p.shared.keep_latest(IDLE_KEEP); // coming back plays what is on air now, not what was missed
            let since = *self.left_at.get_or_insert_with(Instant::now);
            if since.elapsed() >= GRACE { self.stop_player(); }
        }
        self.logo();
        let Some(p) = self.player.as_ref() else { return };
        let st = p.shared.state();
        let name = self.name();
        if Some(st) != self.last_state {
            self.last_state = Some(st);
            match st {
                State::Connecting => self.song("Bağlanıyor…", &name),
                State::Retrying => self.song("Bağlantı koptu, yeniden bağlanıyor…", &name),
                State::Playing => {
                    log(&format!("radio: {name} plays: {}", self.player.as_ref().map(|p| p.shared.info()).unwrap_or_default()));
                    if !self.title_seen { self.song("Canlı yayın", &name); }
                }
                State::Stopped => {}
            }
        }
        if let Some(t) = self.player.as_ref().and_then(|p| p.shared.take_title()) {
            self.title_seen = true;
            let (title, artist) = icy::split_song(&t);
            if title.is_empty() { self.song("Canlı yayın", &name); }
            else if artist.is_empty() { self.song(&title, &name); }
            else { self.song(&title, &artist); }
        }
        if want && self.last_stats.elapsed() >= Duration::from_secs(30) {
            self.last_stats = Instant::now();
            if let Some(p) = self.player.as_ref() {
                log(&format!("radio: {name}: {} KB read, {:.1} s buffered, {} trims, {} feed underruns; inject: {}",
                    p.shared.bytes.load(Ordering::Relaxed) / 1024, p.shared.buffered() as f64 / 48000.0,
                    p.shared.trims.load(Ordering::Relaxed), UNDERRUNS.load(Ordering::Relaxed), crate::inject::stats()));
            }
        }
    }
}

fn run() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let cfg = stations::load();
    log(&format!("radio: {} stations: {}", cfg.stations.len(),
        cfg.stations.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")));
    if cfg.volume_db != 0.0 {
        crate::inject::set_volume_db(cfg.volume_db);
        log(&format!("radio: ses_db = {:+.1}", cfg.volume_db));
    }
    if !cfg.pad { log("radio: kumanda = kapalı: no channel changes from the controller"); }
    if cfg.pad || !cfg.keys_next.is_empty() || !cfg.keys_prev.is_empty() {
        crate::pad::configure(cfg.keys_next.clone(), cfg.keys_prev.clone(), cfg.pad);
        crate::pad::start();
    }
    // addresses of stations given by name, and logos: on a thread of their own (the network can be slow)
    let found = Arc::new(Mutex::new(vec![Resolved::default(); cfg.stations.len()]));
    {
        let (cfg, found) = (cfg.clone(), found.clone());
        let _ = std::thread::Builder::new().name("tr_radio lookup".into()).spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            stations::resolve_all(&cfg, &found, &STOP);
            log("stations: lookups done");
            unsafe { windows::Win32::System::Com::CoUninitialize(); }
        });
    }
    let idx = stations::last_index(&cfg);
    let mut r = Radio { cfg, found, idx, player: None, left_at: None, shown_logo: None, last_state: None,
                        last_song: (String::new(), String::new()), title_seen: false, last_stats: Instant::now(), last_want: false };
    r.show();
    while !STOP.load(Ordering::SeqCst) {
        r.tick();
        songs::report();
        std::thread::sleep(POLL);
    }
    r.stop_player();
    crate::pad::stop();
    unsafe { windows::Win32::System::Com::CoUninitialize(); }
}
