//! Cutting a radio stream into whole frames: MPEG-1/2/2.5 Layer III (MP3) and ADTS AAC (AAC-LC, HE-AAC / AAC+).
//! The Windows decoders (decode.rs) get one complete frame per sample. A header counts only if the next frame's header
//! follows where its length says (or the buffer ends first); junk, an ID3 tag or a torn first frame is skipped.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec { Mp3, Aac }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    pub codec: Codec,
    pub sample_rate: u32,
    pub channels: u16,
    /// whole frame, header included
    pub len: usize,
    /// MP3: the frame's bitrate (kbit/s); AAC: 0
    pub kbps: u32,
    /// AAC: object type (1 = Main, 2 = LC, ...); MP3: 0
    pub profile: u8,
}

const MP3_KBPS_V1: [u32; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
const MP3_KBPS_V2: [u32; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
const AAC_RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

/// An MP3 (Layer III) frame header at the start of `h` (4 bytes needed).
pub fn mp3_header(h: &[u8]) -> Option<FrameInfo> {
    if h.len() < 4 || h[0] != 0xff || h[1] & 0xe0 != 0xe0 { return None; }
    let version = (h[1] >> 3) & 3; // 0 = 2.5, 1 = reserved, 2 = 2, 3 = 1
    let layer = (h[1] >> 1) & 3;   // 1 = Layer III
    if version == 1 || layer != 1 { return None; }
    let bi = (h[2] >> 4) as usize;
    let si = ((h[2] >> 2) & 3) as usize;
    if bi == 0 || bi == 15 || si == 3 { return None; }
    let pad = ((h[2] >> 1) & 1) as usize;
    let (kbps, rate) = match version {
        3 => (MP3_KBPS_V1[bi], [44100, 48000, 32000][si]),
        2 => (MP3_KBPS_V2[bi], [22050, 24000, 16000][si]),
        _ => (MP3_KBPS_V2[bi], [11025, 12000, 8000][si]),
    };
    let coef = if version == 3 { 144 } else { 72 };
    let len = coef * kbps as usize * 1000 / rate as usize + pad;
    let channels = if h[3] >> 6 == 3 { 1 } else { 2 };
    Some(FrameInfo { codec: Codec::Mp3, sample_rate: rate, channels, len, kbps, profile: 0 })
}

/// An ADTS (AAC) frame header at the start of `h` (7 bytes needed).
pub fn adts_header(h: &[u8]) -> Option<FrameInfo> {
    if h.len() < 7 || h[0] != 0xff || h[1] & 0xf6 != 0xf0 { return None; }
    let profile = (h[2] >> 6) + 1;
    let si = ((h[2] >> 2) & 0xf) as usize;
    if si >= AAC_RATES.len() { return None; }
    let ch = (((h[2] & 1) << 2) | (h[3] >> 6)) as u16;
    let len = (((h[3] & 3) as usize) << 11) | ((h[4] as usize) << 3) | ((h[5] >> 5) as usize);
    let header = if h[1] & 1 == 1 { 7 } else { 9 };
    if len <= header { return None; }
    // channel configuration 0 (in a PCE) is stereo on every station seen; 7 = 7.1
    let channels = match ch { 0 => 2, 7 => 8, c => c };
    Some(FrameInfo { codec: Codec::Aac, sample_rate: AAC_RATES[si], channels, len, kbps: 0, profile })
}

pub fn header(codec: Codec, h: &[u8]) -> Option<FrameInfo> {
    match codec { Codec::Mp3 => mp3_header(h), Codec::Aac => adts_header(h) }
}

/// The codec a stream's Content-Type names (None: unknown, sniff the bytes).
pub fn codec_from_type(content_type: &str) -> Option<Codec> {
    let t = content_type.to_ascii_lowercase();
    if t.contains("mpeg") || t.contains("mp3") { Some(Codec::Mp3) }
    else if t.contains("aac") || t.contains("mp4a") { Some(Codec::Aac) }
    else { None }
}

/// The codec of a stream from its first bytes: the one whose frames follow each other at least three times.
pub fn sniff(b: &[u8]) -> Option<Codec> {
    for codec in [Codec::Aac, Codec::Mp3] {
        for i in 0..b.len().saturating_sub(8) {
            let mut at = i;
            let mut n = 0;
            while let Some(f) = header(codec, &b[at..]) {
                n += 1;
                at += f.len;
                if n >= 3 { return Some(codec); }
            }
        }
    }
    None
}

/// The size of an ID3v2 tag at the start of `b` (header + body), if there is one.
fn id3_len(b: &[u8]) -> Option<usize> {
    if b.len() < 10 || &b[..3] != b"ID3" { return None; }
    let s = &b[6..10];
    if s.iter().any(|&x| x & 0x80 != 0) { return None; }
    let body = (s[0] as usize) << 21 | (s[1] as usize) << 14 | (s[2] as usize) << 7 | s[3] as usize;
    let footer = if b[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + body + footer)
}

pub struct Framer {
    codec: Codec,
    buf: Vec<u8>,
    at: usize,
    synced: bool,
    /// bytes skipped looking for frames (diagnostics)
    pub skipped: u64,
}

const MAX_BUF: usize = 1 << 20;

impl Framer {
    pub fn new(codec: Codec) -> Self { Framer { codec, buf: Vec::new(), at: 0, synced: false, skipped: 0 } }

    pub fn push(&mut self, data: &[u8]) {
        if self.at > 0 && self.at * 2 >= self.buf.len() { self.buf.drain(..self.at); self.at = 0; }
        self.buf.extend_from_slice(data);
        if self.buf.len() - self.at > MAX_BUF {
            // nothing usable in a megabyte: not this codec; start over from the newest bytes
            self.skipped += (self.buf.len() - self.at) as u64;
            self.buf.clear(); self.at = 0; self.synced = false;
        }
    }

    /// The next whole frame (its header's info and bytes), or None until more bytes come.
    pub fn next(&mut self) -> Option<(FrameInfo, &[u8])> {
        loop {
            let rest = &self.buf[self.at..];
            if rest.len() < 10 { return None; }
            if let Some(n) = id3_len(rest) {
                if rest.len() < n { return None; }
                self.at += n; self.skipped += n as u64; self.synced = false;
                continue;
            }
            match header(self.codec, rest) {
                Some(f) if rest.len() >= f.len => {
                    let next = &rest[f.len..];
                    // confirm by the next header (once synced, a frame that fits is taken; the next is checked when it comes)
                    let confirmed = match header(self.codec, next) {
                        Some(n) => n.sample_rate == f.sample_rate,
                        None => next.len() < 9 && self.synced,
                    };
                    if confirmed || (self.synced && next.len() < 9) {
                        self.synced = true;
                        let start = self.at;
                        self.at += f.len;
                        return Some((f, &self.buf[start..start + f.len]));
                    }
                    if next.len() < 9 { return None; } // wait for the next header
                    self.at += 1; self.skipped += 1; self.synced = false;
                }
                Some(_) => return None, // a header whose frame is not all here yet
                None => { self.at += 1; self.skipped += 1; self.synced = false; }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MPEG-1 Layer III, 128 kbit/s, 44.1 kHz, stereo, no padding: 417 bytes
    fn mp3_frame(pad: bool) -> Vec<u8> {
        let mut f = vec![0u8; if pad { 418 } else { 417 }];
        f[..4].copy_from_slice(&[0xff, 0xfb, 0x90 | if pad { 2 } else { 0 }, 0x00]);
        for (i, b) in f[4..].iter_mut().enumerate() { *b = (i % 251) as u8 & 0x7f; }
        f
    }
    /// ADTS, AAC-LC (profile 1), 44.1 kHz (index 4), 2 channels, no CRC, `len` bytes
    fn adts_frame(len: usize) -> Vec<u8> {
        let mut f = vec![0x11u8; len];
        f[0] = 0xff; f[1] = 0xf1; f[2] = (1 << 6) | (4 << 2); f[3] = (2 << 6) | ((len >> 11) & 3) as u8;
        f[4] = ((len >> 3) & 0xff) as u8; f[5] = (((len & 7) << 5) as u8) | 0x1f; f[6] = 0xfc;
        f
    }

    #[test]
    fn mp3_headers() {
        let f = mp3_header(&mp3_frame(false)).unwrap();
        assert_eq!((f.sample_rate, f.channels, f.len, f.kbps), (44100, 2, 417, 128));
        assert_eq!(mp3_header(&mp3_frame(true)).unwrap().len, 418);
        // MPEG-2 Layer III 64 kbit/s 22.05 kHz mono: 72 * 64000 / 22050 = 208
        let f = mp3_header(&[0xff, 0xf3, 0x80, 0xc0]).unwrap();
        assert_eq!((f.sample_rate, f.channels, f.len, f.kbps), (22050, 1, 208, 64));
        assert!(mp3_header(&adts_frame(300)).is_none(), "an ADTS header is no MP3 header");
        assert!(mp3_header(&[0xff, 0xfb, 0xf0, 0]).is_none(), "bad bitrate index");
    }

    #[test]
    fn adts_headers() {
        let f = adts_header(&adts_frame(371)).unwrap();
        assert_eq!((f.sample_rate, f.channels, f.len, f.profile), (44100, 2, 371, 2));
        assert!(adts_header(&mp3_frame(false)).is_none(), "an MP3 header is no ADTS header");
        // real first bytes of Süper FM's AAC+ stream (2026-12-22): fff15e802d1ffc21 -> AAC-LC core at 22.05 kHz (the
        // SBR part doubles it to 44.1 kHz in the decoder), 2 ch
        let f = adts_header(&[0xff, 0xf1, 0x5e, 0x80, 0x2d, 0x1f, 0xfc, 0x21]).unwrap();
        assert_eq!((f.sample_rate, f.channels, f.profile), (22050, 2, 2));
        assert_eq!(f.len, 0x2d << 3);
    }

    #[test]
    fn framer_skips_junk_and_torn_frames() {
        let mut s = vec![0xffu8, 0xfb, 0x12, 0x34, 0x99]; // junk with a false sync
        s.extend_from_slice(&mp3_frame(false)[200..]);   // the tail of a torn frame
        for i in 0..5 { s.extend(mp3_frame(i % 2 == 1)); }
        for chunk in [1usize, 50, 4096] {
            let mut fr = Framer::new(Codec::Mp3);
            let mut lens = Vec::new();
            for c in s.chunks(chunk) {
                fr.push(c);
                while let Some((f, bytes)) = fr.next() { assert_eq!(f.len, bytes.len()); lens.push(f.len); }
            }
            // the last frame waits for its successor's header only until synced: all five come out
            assert_eq!(lens, vec![417, 418, 417, 418, 417], "chunk {chunk}");
        }
    }

    #[test]
    fn framer_skips_id3() {
        let mut s = b"ID3\x04\x00\x00\x00\x00\x00\x05hello".to_vec();
        for _ in 0..3 { s.extend(adts_frame(300)); }
        let mut fr = Framer::new(Codec::Aac);
        fr.push(&s);
        let mut n = 0;
        while let Some((f, _)) = fr.next() { assert_eq!(f.len, 300); n += 1; }
        assert_eq!(n, 3);
    }

    #[test]
    fn sniffs_codec() {
        let mut a = vec![1, 2, 3];
        for _ in 0..4 { a.extend(adts_frame(256)); }
        assert_eq!(sniff(&a), Some(Codec::Aac));
        let mut m = vec![9];
        for _ in 0..4 { m.extend(mp3_frame(false)); }
        assert_eq!(sniff(&m), Some(Codec::Mp3));
        assert_eq!(sniff(&[0u8; 2000]), None);
        assert_eq!(codec_from_type("audio/aacp"), Some(Codec::Aac));
        assert_eq!(codec_from_type("audio/mpeg"), Some(Codec::Mp3));
        assert_eq!(codec_from_type("application/ogg"), None);
    }
}
