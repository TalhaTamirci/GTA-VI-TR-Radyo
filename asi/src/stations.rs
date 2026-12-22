//! The station list and its settings (tr_radio.toml next to tr_radio.asi, written with the defaults below if it is not
//! there), and what the Radio Browser directory (radio-browser.info, free, no key) adds: the address of a station given
//! by name only, and every station's logo for the wheel icon. Its answers are kept in tr_radio_cache.txt (a week) and
//! the logos in tr_radio_logos\, so a game start asks it only for what is new.
use crate::{log, net};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    pub name: String,
    /// the stream (None: looked up in Radio Browser by name)
    pub url: Option<String>,
    /// the logo picture's address (None: Radio Browser's; Some(""): no logo, the TR Radyo icon)
    pub logo: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub stations: Vec<Station>,
    pub volume_db: f32,
    pub pad: bool,
    pub logos: bool,
    /// keyboard keys (Windows virtual-key codes) for the next / previous radio
    pub keys_next: Vec<u16>,
    pub keys_prev: Vec<u16>,
}

pub const DEFAULT_NEXT: &str = "PageDown, MedyaSonraki";
pub const DEFAULT_PREV: &str = "PageUp, MedyaOnceki";

/// A key's name (as tr_radio.toml takes it) to its virtual-key code.
pub fn key_code(name: &str) -> Option<u16> {
    let n = name.trim().replace(['ı', 'İ'], "i").to_lowercase().replace('ö', "o").replace('ü', "u").replace(' ', "");
    let named: &[(&str, u16)] = &[
        ("pageup", 0x21), ("pagedown", 0x22), ("end", 0x23), ("home", 0x24), ("insert", 0x2d), ("delete", 0x2e),
        ("medyasonraki", 0xb0), ("medianext", 0xb0), ("medyaonceki", 0xb1), ("mediaprev", 0xb1), ("mediaprevious", 0xb1),
        ("numplus", 0x6b), ("numminus", 0x6d), ("num+", 0x6b), ("num-", 0x6d), (",", 0xbc), (".", 0xbe),
        ("sol", 0x25), ("yukari", 0x26), ("sag", 0x27), ("asagi", 0x28), ("left", 0x25), ("up", 0x26), ("right", 0x27), ("down", 0x28),
    ];
    if let Some((_, c)) = named.iter().find(|(k, _)| *k == n) { return Some(*c); }
    if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()).filter(|d| (1..=24).contains(d)) { return Some(0x6f + f); }
    if let Some(d) = n.strip_prefix("num").and_then(|d| d.parse::<u16>().ok()).filter(|d| *d <= 9) { return Some(0x60 + d); }
    let b = n.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) { return Some(b[0].to_ascii_uppercase() as u16); }
    None
}

/// "PageDown, MedyaSonraki" -> their codes (unknown names are left out; "yok" = none).
pub fn key_list(v: &str) -> Vec<u16> { v.split(',').filter_map(key_code).collect() }

/// The stations a new tr_radio.toml starts with: popular Turkish stations whose direct streams were checked on
/// 2026-12-22 (decoded end to end at 44.1 or 48 kHz by player.rs's live test; HLS-only stations such as Kral FM
/// and Best FM are not playable).
pub const DEFAULTS: &[(&str, &str, &str)] = &[
    // the logos: the stations' own site pictures where Radio Browser has none or the wrong one ("-": the TR Radyo icon;
    // Virgin's and Joy Türk's entries there show the Karnaval network's icon and Joy Türk Akustik's). Virgin's is the
    // star of its page's picture, without the "karnaval" in its corner.
    ("Virgin Radio Türkiye", "https://playerservices.streamtheworld.com/api/livestream-redirect/VIRGIN_RADIO_ITUNES.mp3",
     "https://mediacdns.karnaval.com/media/station_media/15/logos/meta_image.png#kirp=190,190,620,620"),
    ("Radyo 45'lik", "http://stream.radyo45lik.com:4545/", "https://radyo45lik.com/wp-content/uploads/2022/11/cropped-45lik-logo_2020-sade_guncel-fav2-192x192.png"),
    ("Süper FM", "https://playerservices.streamtheworld.com/api/livestream-redirect/SUPER_FMAAC_SC", "https://mediacdns.karnaval.com/media/station_media/1/icons/apple-touch-icon-180x180.png"),
    ("Joy Türk", "https://playerservices.streamtheworld.com/api/livestream-redirect/JOY_TURK_ITUNES.mp3", "-"),
    ("Metro FM", "https://playerservices.streamtheworld.com/api/livestream-redirect/METRO_FMAAC_SC", "https://mediacdns.karnaval.com/media/station_media/2/icons/apple-touch-icon-180x180.png"),
    ("Power FM", "https://live.powerapp.com.tr/powerfmadver/mpeg/icecast.audio", "https://www.powerapp.com.tr/i/favicov2/apple-icon-180x180.png?v=1054"),
    ("Radyo Fenomen", "https://live.radyofenomen.com/fenomen/128/icecast.audio", ""),
    ("TRT FM", "https://trt.radyotvonline.net/trtfm", ""),
    ("Alem FM", "https://turkmedya.radyotvonline.net/alemfmaac", ""),
    ("Show Radyo", "http://showradyo.radyotvonline.net/showradyoaac/", ""),
    ("Pal Station", "http://shoutcast.radyogrup.com:1020/", "-"),
    ("Joy FM", "https://playerservices.streamtheworld.com/api/livestream-redirect/JOY_FMAAC_SC", "https://mediacdns.karnaval.com/stationsites/joyfm/assets/styles/images/apple_touch-icon.png"),
];

pub fn config_path() -> PathBuf { crate::our_dir().join("tr_radio.toml") }

pub fn default_text() -> String {
    let mut s = String::from(
"# TR Radyo (tr_radio.asi) ayarları. Değiştirdikten sonra oyunu yeniden başlat.
#
# Çarktaki \"TR Radyo\" istasyonunda çalan radyolar, bu sırayla.
# Kanal değiştirmek: yön tuşunda SOLA basılı tut + B sonraki, X önceki
#   (DualSense / DualShock 4: Daire sonraki, Kare önceki)
# İstemediğin radyonun satırının başına # koy ya da satırı sil.
# Kendi radyonu eklemek için:   radyo = Radyonun Adı | http://yayin-adresi
# Adres yazmazsan (radyo = Radyonun Adı) mod onu Radio Browser'da (radio-browser.info) adıyla arar.
# İsteğe bağlı üçüncü kısım logonun resim adresi:   radyo = Adı | yayın adresi | https://logo-adresi.png
#   (\"-\" yazarsan logo yok, TR Radyo simgesi görünür; boş bırakırsan logo Radio Browser'dan gelir)
# HLS yayınları (.m3u8 adresleri, örneğin Kral FM ve Best FM) çalmaz; MP3 ya da AAC yayın adresi gerekir.
#
");
    for (n, u, l) in DEFAULTS {
        if l.is_empty() { s.push_str(&format!("radyo = {n} | {u}\n")); } else { s.push_str(&format!("radyo = {n} | {u} | {l}\n")); }
    }
    s.push_str(
"
# Radyoların sesi, oyunun kendi radyolarına göre (dB, -20 ile +10 arası). 0 = aynı seviye.
ses_db = 0

# Kumandayla kanal değiştirme: açık / kapalı
kumanda = açık

# Klavyeyle kanal değiştirme (TR Radyo çalarken). Birden fazla tuş virgülle; hiç istemezsen: yok
# Tuş adları: PageUp, PageDown, Home, End, Insert, Delete, F1-F12, A-Z, 0-9, Num0-Num9, Num+, Num-,
#   MedyaSonraki, MedyaOnceki (klavyedeki medya tuşları)
klavye_sonraki = PageDown, MedyaSonraki
klavye_onceki = PageUp, MedyaOnceki

# Radyo logolarını çarktaki istasyon simgesinde göster: açık / kapalı
logo = açık
");
    s
}

fn on_off(v: &str) -> Option<bool> {
    match v.trim().trim_matches('"').to_lowercase().as_str() {
        "acik" | "açık" | "açik" | "evet" | "on" | "true" | "1" => Some(true),
        "kapali" | "kapalı" | "hayir" | "hayır" | "off" | "false" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse(text: &str) -> Config {
    let mut c = Config { stations: Vec::new(), volume_db: 0.0, pad: true, logos: true,
                         keys_next: key_list(DEFAULT_NEXT), keys_prev: key_list(DEFAULT_PREV) };
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') { continue; }
        // a comment after the value: from " #" on (stream addresses have no " #")
        let line = line.split_once(" #").map_or(line, |(l, _)| l).trim();
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim().to_lowercase(), v.trim());
        match k.as_str() {
            "radyo" | "station" => {
                let mut parts = v.splitn(3, '|').map(|p| p.trim().trim_matches('"').trim());
                let name = parts.next().unwrap_or("");
                let url = parts.next().filter(|u| !u.is_empty()).map(str::to_string);
                let logo = match parts.next() { Some("-") => Some(String::new()), Some("") | None => None, Some(l) => Some(l.to_string()) };
                if !name.is_empty() { c.stations.push(Station { name: name.to_string(), url, logo }); }
            }
            "ses_db" | "volume_db" => if let Ok(db) = v.trim_matches('"').replace(',', ".").parse::<f32>() { c.volume_db = db.clamp(-20.0, 10.0); },
            "kumanda" | "controller_skip" => if let Some(b) = on_off(v) { c.pad = b; },
            "logo" | "logos" => if let Some(b) = on_off(v) { c.logos = b; },
            "klavye_sonraki" => c.keys_next = key_list(v),
            "klavye_onceki" | "klavye_önceki" => c.keys_prev = key_list(v),
            _ => {}
        }
    }
    c
}

/// tr_radio.toml, written with the defaults first if it is not there (or lists no station).
pub fn load() -> Config {
    let p = config_path();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => {
            let t = default_text();
            match std::fs::write(&p, &t) {
                Ok(()) => log(&format!("stations: wrote {} with {} stations", p.display(), DEFAULTS.len())),
                Err(e) => log(&format!("stations: could not write {}: {e}", p.display())),
            }
            t
        }
    };
    let mut c = parse(&text);
    if c.stations.is_empty() {
        log("stations: tr_radio.toml lists no station (radyo = ...); the default stations play");
        c.stations = parse(&default_text()).stations;
    }
    c
}

// ---- Radio Browser ----

const SERVERS: &[&str] = &["de1.api.radio-browser.info", "fi1.api.radio-browser.info", "de2.api.radio-browser.info", "all.api.radio-browser.info"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found { pub url: String, pub favicon: String }

/// The best Radio Browser entry for a station name in Turkey: playable here (no HLS; MP3 or AAC), most listened to; an
/// exact name first, else the name contained.
pub fn pick(json: &serde_json::Value, name: &str) -> Option<Found> {
    let list = json.as_array()?;
    let norm = |s: &str| s.to_lowercase().replace(['\'', '’'], "").split_whitespace().collect::<Vec<_>>().join(" ");
    let want = norm(name);
    let playable = |e: &&serde_json::Value| {
        let codec = e["codec"].as_str().unwrap_or("").to_uppercase();
        e["hls"].as_i64().unwrap_or(0) == 0 && e["lastcheckok"].as_i64().unwrap_or(1) == 1
            && (codec.starts_with("MP3") || codec.starts_with("AAC") || codec == "UNKNOWN")
            && !e["url_resolved"].as_str().unwrap_or("").to_lowercase().contains(".m3u8")
    };
    let clicks = |e: &serde_json::Value| e["clickcount"].as_i64().unwrap_or(0);
    let mut c: Vec<&serde_json::Value> = list.iter().filter(playable).collect();
    c.sort_by_key(|e| std::cmp::Reverse(clicks(e)));
    let e = c.iter().find(|e| norm(e["name"].as_str().unwrap_or("")) == want)
        .or_else(|| c.iter().find(|e| norm(e["name"].as_str().unwrap_or("")).contains(&want)))?;
    let url = e["url_resolved"].as_str().filter(|u| !u.is_empty()).or(e["url"].as_str())?.to_string();
    Some(Found { url, favicon: e["favicon"].as_str().unwrap_or("").to_string() })
}

/// The logo of a station whose address is known: the entry with that address, else the best one by name.
pub fn pick_logo(json: &serde_json::Value, name: &str, url: &str) -> Option<String> {
    let host = |u: &str| net::parse_url(u).map(|x| x.host.to_lowercase()).unwrap_or_default();
    let list = json.as_array()?;
    let same = list.iter().filter(|e| e["favicon"].as_str().is_some_and(|f| !f.is_empty()))
        .find(|e| e["url"].as_str().is_some_and(|u| u == url) || e["url_resolved"].as_str().is_some_and(|u| u == url));
    if let Some(e) = same { return e["favicon"].as_str().map(str::to_string); }
    let mut best = list.iter().filter(|e| e["favicon"].as_str().is_some_and(|f| !f.is_empty())).collect::<Vec<_>>();
    best.sort_by_key(|e| std::cmp::Reverse(e["clickcount"].as_i64().unwrap_or(0)));
    let norm = |s: &str| s.to_lowercase().replace(['\'', '’'], "");
    best.iter().find(|e| host(e["url_resolved"].as_str().unwrap_or("")) == host(url) && !host(url).is_empty())
        .or_else(|| best.iter().find(|e| norm(e["name"].as_str().unwrap_or("")) == norm(name)))
        .and_then(|e| e["favicon"].as_str().map(str::to_string))
}

fn search(name: &str) -> Result<serde_json::Value, String> {
    let q = format!("/json/stations/search?name={}&countrycode=TR&hidebroken=true&order=clickcount&reverse=true&limit=40",
                    net::query_escape(name));
    let mut last = String::new();
    for s in SERVERS {
        match net::fetch(&format!("https://{s}{q}"), net::API_AGENT, 2 << 20) {
            Ok(b) => return serde_json::from_slice(&b).map_err(|e| format!("{s}: {e}")),
            Err(e) => last = format!("{s}: {e}"),
        }
    }
    Err(last)
}

// ---- the cache ----

const CACHE_DAYS: u64 = 7;
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
fn cache_path() -> PathBuf { crate::our_dir().join("tr_radio_cache.txt") }
fn logo_dir() -> PathBuf { crate::our_dir().join("tr_radio_logos") }

/// name -> (address or "", logo address or "", when)
fn read_cache() -> HashMap<String, (String, String, u64)> {
    let t = std::fs::read_to_string(cache_path()).unwrap_or_default();
    t.lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
        let p: Vec<&str> = l.split('\t').collect();
        if p.len() != 4 { return None; }
        Some((p[0].to_string(), (p[1].to_string(), p[2].to_string(), p[3].parse().ok()?)))
    }).collect()
}
fn write_cache(c: &HashMap<String, (String, String, u64)>) {
    let mut s = String::from("# tr_radio: what Radio Browser said about each station (name, address, logo, when); safe to delete\n");
    let mut keys: Vec<&String> = c.keys().collect();
    keys.sort();
    for k in keys { let (u, f, t) = &c[k]; s.push_str(&format!("{k}\t{u}\t{f}\t{t}\n")); }
    let _ = std::fs::write(cache_path(), s);
}

fn fnv(s: &[u8]) -> u64 { s.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3)) }

/// What the resolver found for one station: its address (None: none known), its logo as wheel pixels.
#[derive(Clone, Default)]
pub struct Resolved { pub url: Option<String>, pub logo: Option<(u64, Vec<u8>)>, pub done: bool }

/// Fill in the address (stations given by name) and logo of each station, in list order. `out` is updated as each one
/// is done; `stop` ends it early. Network and image decoding: run on a thread of its own (COM initialized).
pub fn resolve_all(cfg: &Config, out: &std::sync::Mutex<Vec<Resolved>>, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;
    let mut cache = read_cache();
    let mut changed = false;
    let _ = std::fs::create_dir_all(logo_dir());
    for (i, st) in cfg.stations.iter().enumerate() {
        if stop.load(Ordering::SeqCst) { return; }
        let fresh = cache.get(&st.name).filter(|c| now().saturating_sub(c.2) < CACHE_DAYS * 86400).cloned();
        let need_url = st.url.is_none();
        // the logo is asked for only if the line names none (and logos are on)
        let ask_logo = cfg.logos && st.logo.is_none();
        let (mut url, mut favicon) = (st.url.clone(), String::new());
        match fresh {
            _ if !need_url && !ask_logo => {}
            Some((u, f, _)) if !need_url || !u.is_empty() => { if need_url { url = Some(u); } favicon = f; }
            _ => match search(&st.name) {
                Ok(json) => {
                    if need_url {
                        match pick(&json, &st.name) {
                            Some(f) => { log(&format!("stations: {} found in Radio Browser: {}", st.name, f.url)); url = Some(f.url); favicon = f.favicon; }
                            None => log(&format!("stations: {} not found in Radio Browser (as a playable MP3/AAC stream in Turkey); give its address in tr_radio.toml", st.name)),
                        }
                    } else {
                        favicon = pick_logo(&json, &st.name, st.url.as_deref().unwrap_or("")).unwrap_or_default();
                    }
                    cache.insert(st.name.clone(), (url.clone().unwrap_or_default(), favicon.clone(), now()));
                    changed = true;
                }
                Err(e) => log(&format!("stations: Radio Browser not reachable for {} ({e})", st.name)),
            },
        }
        if let Some(l) = &st.logo { favicon = l.clone(); }
        let logo = if cfg.logos && !favicon.is_empty() { logo(&favicon) } else { None };
        if let Ok(mut o) = out.lock() { if let Some(r) = o.get_mut(i) { r.url = url; r.logo = logo; r.done = true; } }
    }
    if changed { write_cache(&cache); }
}

/// A logo address with an optional crop after it: `...png#kirp=x,y,w,h` (source pixels). The fragment never goes to
/// the server.
pub fn split_crop(u: &str) -> (&str, Option<(u32, u32, u32, u32)>) {
    let Some((base, frag)) = u.split_once('#') else { return (u, None) };
    let nums = frag.strip_prefix("kirp=").or_else(|| frag.strip_prefix("crop="))
        .map(|v| v.split(',').filter_map(|x| x.trim().parse::<u32>().ok()).collect::<Vec<_>>());
    match nums.as_deref() { Some([x, y, w, h]) if *w > 0 && *h > 0 => (base, Some((*x, *y, *w, *h))), _ => (base, None) }
}

/// A station's logo as 256x256 RGBA (the download cached on disk by its address).
fn logo(favicon: &str) -> Option<(u64, Vec<u8>)> {
    let (url, crop) = split_crop(favicon);
    let file = logo_dir().join(format!("{:016x}.img", fnv(url.as_bytes())));
    let bytes = match std::fs::read(&file) {
        Ok(b) if !b.is_empty() => b,
        _ => match net::fetch(url, net::API_AGENT, 4 << 20) {
            Ok(b) => { let _ = std::fs::write(&file, &b); b }
            Err(e) => { log(&format!("stations: logo {url}: {e}")); return None; }
        },
    };
    match decode_logo(&bytes, crop) {
        Ok(Some(px)) => Some((fnv(&px), px)),
        Ok(None) => { log(&format!("stations: logo {favicon}: too small or not a picture, the TR Radyo icon shows")); None }
        Err(e) => { log(&format!("stations: logo {favicon}: {e}")); None }
    }
}

/// A logo fitted (not cropped: logos are often wide) into 256x256 RGBA with a transparent margin; `crop` (x, y, w, h in
/// the picture's pixels) takes only that part. None: smaller than 64 pixels (a favicon blown up that far is a blur) or
/// not a picture Windows can read.
pub fn decode_logo(bytes: &[u8], crop: Option<(u32, u32, u32, u32)>) -> windows::core::Result<Option<Vec<u8>>> {
    use windows::Graphics::Imaging::*;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    use windows_core::Interface;
    const SIDE: u32 = crate::icon::W as u32;
    const FIT: u32 = 232;
    let stream = InMemoryRandomAccessStream::new()?;
    let w = DataWriter::CreateDataWriter(&stream)?;
    w.WriteBytes(bytes)?;
    w.StoreAsync()?.join()?;
    w.DetachStream()?;
    stream.Seek(0)?;
    let dec = BitmapDecoder::CreateAsync(&stream.cast::<windows::Storage::Streams::IRandomAccessStream>()?)?.join()?;
    let (pw, ph) = (dec.PixelWidth()?, dec.PixelHeight()?);
    if pw == 0 || ph == 0 || pw > 8192 || ph > 8192 { return Ok(None); }
    // the part shown: all of it, or the crop (kept inside the picture)
    let (cx, cy, cw, ch) = match crop {
        Some((x, y, w, h)) if x < pw && y < ph => (x, y, w.min(pw - x), h.min(ph - y)),
        _ => (0, 0, pw, ph),
    };
    if cw.max(ch) < 64 { return Ok(None); }
    let scale = FIT as f64 / cw.max(ch) as f64;
    let (sw, sh) = (((cw as f64 * scale).round() as u32).clamp(1, FIT), ((ch as f64 * scale).round() as u32).clamp(1, FIT));
    let (fw, fh) = (((pw as f64 * scale).round() as u32).max(sw), ((ph as f64 * scale).round() as u32).max(sh));
    let (bx, by) = (((cx as f64 * scale).round() as u32).min(fw - sw), ((cy as f64 * scale).round() as u32).min(fh - sh));
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(fw)?;
    t.SetScaledHeight(fh)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    t.SetBounds(BitmapBounds { X: bx, Y: by, Width: sw, Height: sh })?;
    let data = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Straight, &t,
        ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage)?.join()?.DetachPixelData()?;
    if data.len() != (sw * sh * 4) as usize { return Ok(None); }
    let mut px = vec![0u8; crate::icon::PIXELS];
    let (x0, y0) = ((SIDE - sw) / 2, (SIDE - sh) / 2);
    for y in 0..sh {
        let src = &data[(y * sw * 4) as usize..((y + 1) * sw * 4) as usize];
        let at = (((y0 + y) * SIDE + x0) * 4) as usize;
        px[at..at + src.len()].copy_from_slice(src);
    }
    Ok(Some(px))
}

/// The station last listened to (tr_radio_last.txt), as an index into `cfg`.
pub fn last_index(cfg: &Config) -> usize {
    let name = std::fs::read_to_string(crate::our_dir().join("tr_radio_last.txt")).unwrap_or_default();
    cfg.stations.iter().position(|s| s.name == name.trim()).unwrap_or(0)
}
pub fn save_last(name: &str) { let _ = std::fs::write(crate::our_dir().join("tr_radio_last.txt"), name); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_back() {
        let c = parse(&default_text());
        assert_eq!(c.stations.len(), DEFAULTS.len());
        assert_eq!(c.stations[1].url.as_deref(), Some("http://stream.radyo45lik.com:4545/"));
        assert_eq!(c.stations[3].logo.as_deref(), Some(""), "- = no logo (Joy Türk)");
        assert_eq!(c.stations[6].logo, None, "no third part: Radio Browser's");
        assert!(c.stations[2].logo.as_deref().unwrap().starts_with("https://mediacdns.karnaval.com/"));
        assert_eq!((c.volume_db, c.pad, c.logos), (0.0, true, true));
        assert_eq!((c.keys_next.clone(), c.keys_prev.clone()), (vec![0x22, 0xb0], vec![0x21, 0xb1]));
        assert_eq!(split_crop(c.stations[0].logo.as_deref().unwrap()).1, Some((190, 190, 620, 620)), "Virgin: the star only");
    }

    #[test]
    fn user_edits() {
        let c = parse("\u{feff}# yorum\nradyo = Kendi Radyom\n#radyo = Kapali | http://x\nradyo = \"Tırnaklı\" | \"http://a.b/c\"\n\
                       radyo =  | http://adsiz\nradyo = Logolu | | https://l/x.png\nses_db = -3,5\nkumanda = kapalı\nlogo = KAPALI\nbilinmeyen = 1\n");
        assert_eq!(c.stations, vec![
            Station { name: "Kendi Radyom".into(), url: None, logo: None },
            Station { name: "Tırnaklı".into(), url: Some("http://a.b/c".into()), logo: None },
            Station { name: "Logolu".into(), url: None, logo: Some("https://l/x.png".into()) },
        ]);
        assert_eq!((c.volume_db, c.pad, c.logos), (-3.5, false, false));
        assert_eq!(parse("ses_db = 99").volume_db, 10.0);
        let c = parse("radyo = Kendi Radyom    # adresi bulunur\nses_db = -2   # daha kısık\nradyo = A | http://x/y#z\n");
        assert_eq!(c.stations[0], Station { name: "Kendi Radyom".into(), url: None, logo: None });
        assert_eq!(c.stations[1].url.as_deref(), Some("http://x/y#z"));
        assert_eq!(c.volume_db, -2.0);
        let c = parse("klavye_sonraki = F8, n, Num+\nklavye_onceki = yok\n");
        assert_eq!((c.keys_next, c.keys_prev), (vec![0x77, 0x4e, 0x6b], vec![]));
        assert_eq!(key_code("Medya Önceki"), Some(0xb1));
        assert_eq!(key_code("Num7"), Some(0x67));
        assert_eq!(split_crop("https://a/b.png#kirp=1,2,3,4"), ("https://a/b.png", Some((1, 2, 3, 4))));
        assert_eq!(split_crop("https://a/b.png#x"), ("https://a/b.png", None));
        assert_eq!(split_crop("https://a/b.png"), ("https://a/b.png", None));
    }

    /// Radio Browser for real: the default stations' logos and a station given by name only. The logos' pixels go to
    /// TR_RADIO_LOGO_DIR (raw 256x256 RGBA, one file per station) to look at.
    /// cargo test --release --lib live_lookups -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_lookups() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let mut cfg = parse(&default_text());
        cfg.stations.push(Station { name: "Radyo Seymen".into(), url: None, logo: None });
        let _ = std::fs::remove_file(cache_path());
        let out = std::sync::Mutex::new(vec![Resolved::default(); cfg.stations.len()]);
        resolve_all(&cfg, &out, &std::sync::atomic::AtomicBool::new(false));
        let dump = std::env::var("TR_RADIO_LOGO_DIR").ok();
        let got = out.lock().unwrap();
        for (s, r) in cfg.stations.iter().zip(got.iter()) {
            println!("{:<22} done {} url {:?} logo {}", s.name, r.done, r.url.as_deref().map(|u| &u[..u.len().min(70)]),
                     r.logo.as_ref().map_or("none".to_string(), |(h, _)| format!("{h:016x}")));
            if let (Some(d), Some((_, px))) = (&dump, &r.logo) {
                let _ = std::fs::write(std::path::Path::new(d).join(format!("{}.rgba", s.name.replace(['\'', ' '], "_"))), px);
            }
        }
        assert!(got.iter().all(|r| r.done));
        assert!(got.last().unwrap().url.is_some(), "a station given by name is found");
        assert!(got.iter().filter(|r| r.logo.is_some()).count() >= cfg.stations.len() / 2, "most stations have a logo");
    }

    #[test]
    fn picks_a_playable_entry() {
        let j: serde_json::Value = serde_json::from_str(r#"[
            {"name":"KRAL FM","url":"u1","url_resolved":"https://x/kralfm/playlist.m3u8","codec":"AAC","hls":1,"clickcount":1231,"lastcheckok":1,"favicon":"f1"},
            {"name":"Kral FM Arabesk","url":"u2","url_resolved":"http://y/arabesk","codec":"MP3","hls":0,"clickcount":50,"lastcheckok":1,"favicon":"f2"},
            {"name":"Kral FM","url":"u3","url_resolved":"http://z/kral","codec":"MP3","hls":0,"clickcount":10,"lastcheckok":1,"favicon":"f3"},
            {"name":"Kral FM","url":"u4","url_resolved":"http://w/kral","codec":"OGG","hls":0,"clickcount":900,"lastcheckok":1,"favicon":"f4"}
        ]"#).unwrap();
        assert_eq!(pick(&j, "Kral FM"), Some(Found { url: "http://z/kral".into(), favicon: "f3".into() }), "exact name, playable");
        assert_eq!(pick(&j, "kral fm arabesk").unwrap().url, "http://y/arabesk");
        assert_eq!(pick(&j, "Arabesk").unwrap().url, "http://y/arabesk", "contained name");
        assert_eq!(pick(&j, "Yok FM"), None);
        let j: serde_json::Value = serde_json::from_str(r#"[
            {"name":"Radyo 45'lik","url":"http://stream.radyo45lik.com:4545/","url_resolved":"http://stream.radyo45lik.com:4545/","clickcount":136,"favicon":"logo45"},
            {"name":"Radyo 45 lik","url":"http://other/","url_resolved":"http://other/","clickcount":500,"favicon":"other"}
        ]"#).unwrap();
        assert_eq!(pick_logo(&j, "Radyo 45'lik", "http://stream.radyo45lik.com:4545/").as_deref(), Some("logo45"), "same address");
        assert_eq!(pick_logo(&j, "Radyo 45'lik", "http://elsewhere/").as_deref(), Some("logo45"), "same name");
    }
}
