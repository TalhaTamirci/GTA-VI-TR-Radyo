//! ICY in-band metadata (Shoutcast / Icecast). Asked for with `Icy-MetaData: 1`, the server answers with
//! `icy-metaint: N` and puts a metadata block after every N bytes of audio: one length byte (x 16 bytes), then that many
//! bytes such as `StreamTitle='Artist - Title';StreamUrl='';`, padded with NULs. A length byte of 0 = no change.
//! Turkish stations send the text as UTF-8 or as Windows-1254 (ISO-8859-9 with the Windows extras): both are read.

enum State { Audio(usize), Len, Meta(usize) }

pub struct Icy { metaint: usize, state: State, meta: Vec<u8> }

impl Icy {
    /// `metaint`: the server's icy-metaint (None or 0: no metadata, everything is audio).
    pub fn new(metaint: Option<usize>) -> Self {
        let metaint = metaint.unwrap_or(0);
        Icy { metaint, state: State::Audio(metaint), meta: Vec::new() }
    }

    /// Split a chunk of the response body: audio bytes are appended to `audio`; returns the StreamTitle of the last
    /// metadata block completed in this chunk (Some("") = the station cleared it).
    pub fn feed(&mut self, mut data: &[u8], audio: &mut Vec<u8>) -> Option<String> {
        if self.metaint == 0 { audio.extend_from_slice(data); return None; }
        let mut title = None;
        while !data.is_empty() {
            match self.state {
                State::Audio(left) => {
                    let n = left.min(data.len());
                    audio.extend_from_slice(&data[..n]);
                    data = &data[n..];
                    self.state = if left == n { State::Len } else { State::Audio(left - n) };
                }
                State::Len => {
                    let len = data[0] as usize * 16;
                    data = &data[1..];
                    self.meta.clear();
                    self.state = if len == 0 { State::Audio(self.metaint) } else { State::Meta(len) };
                }
                State::Meta(left) => {
                    let n = left.min(data.len());
                    self.meta.extend_from_slice(&data[..n]);
                    data = &data[n..];
                    if left == n {
                        if let Some(t) = stream_title(&self.meta) { title = Some(t); }
                        self.state = State::Audio(self.metaint);
                    } else {
                        self.state = State::Meta(left - n);
                    }
                }
            }
        }
        title
    }
}

/// The StreamTitle of one metadata block, decoded and trimmed (None: the block has none).
pub fn stream_title(block: &[u8]) -> Option<String> {
    let key = b"StreamTitle='";
    let start = block.windows(key.len()).position(|w| w == key)? + key.len();
    let rest = &block[start..];
    // the title may hold apostrophes itself: it ends at the first `';` (or at the last `'` of the block)
    let end = rest.windows(2).position(|w| w == b"';")
        .or_else(|| rest.iter().rposition(|&b| b == b'\''))
        .unwrap_or(rest.len());
    let text = decode_text(&rest[..end]);
    Some(text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string())
}

/// UTF-8 if the bytes are valid UTF-8, else Windows-1254 (Turkish).
pub fn decode_text(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| cp1254(c)).collect(),
    }
}

fn cp1254(c: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '?', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '?', '?', '?',
        '?', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '?', '?', 'Ÿ'];
    match c {
        0x80..=0x9f => HIGH[(c - 0x80) as usize],
        0xd0 => 'Ğ', 0xdd => 'İ', 0xde => 'Ş', 0xf0 => 'ğ', 0xfd => 'ı', 0xfe => 'ş',
        _ => c as char, // ASCII and the rest of Latin-1
    }
}

/// "Artist - Title" as stations send it: (title, artist). Without the separator the whole text is the title.
pub fn split_song(text: &str) -> (String, String) {
    match text.split_once(" - ") {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (t.trim().to_string(), a.trim().to_string()),
        _ => (text.trim().to_string(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(text: &[u8]) -> Vec<u8> {
        let mut m = text.to_vec();
        while m.len() % 16 != 0 { m.push(0); }
        let mut out = vec![(m.len() / 16) as u8];
        out.extend(m);
        out
    }

    #[test]
    fn splits_audio_and_titles_across_chunks() {
        let metaint = 8;
        let mut body = Vec::new();
        body.extend_from_slice(b"AAAAAAAA");
        body.extend(block(b"StreamTitle='Tarkan - Kuzu Kuzu';StreamUrl='';"));
        body.extend_from_slice(b"BBBBBBBB");
        body.push(0); // no metadata this time
        body.extend_from_slice(b"CCCC");
        for chunk in [1usize, 3, 7, 1000] {
            let mut icy = Icy::new(Some(metaint));
            let mut audio = Vec::new();
            let mut titles = Vec::new();
            for c in body.chunks(chunk) { if let Some(t) = icy.feed(c, &mut audio) { titles.push(t); } }
            assert_eq!(audio, b"AAAAAAAABBBBBBBBCCCC", "chunk {chunk}");
            assert_eq!(titles, vec!["Tarkan - Kuzu Kuzu".to_string()], "chunk {chunk}");
        }
    }

    #[test]
    fn no_metaint_is_all_audio() {
        let mut icy = Icy::new(None);
        let mut audio = Vec::new();
        assert_eq!(icy.feed(b"\x01StreamTitle", &mut audio), None);
        assert_eq!(audio, b"\x01StreamTitle");
    }

    #[test]
    fn titles_with_apostrophes_and_turkish_text() {
        assert_eq!(stream_title("StreamTitle='Radyo 45'lik - Ne Güzel';StreamUrl='x';".as_bytes()).as_deref(), Some("Radyo 45'lik - Ne Güzel"));
        assert_eq!(stream_title(b"StreamTitle='';\0\0").as_deref(), Some(""));
        assert_eq!(stream_title(b"StreamUrl='x';"), None);
        // Windows-1254: "Sezen Aksu - Şarkı Söylemek Lazım"
        let mut t = b"StreamTitle='Sezen Aksu - ".to_vec();
        t.extend_from_slice(&[0xde, b'a', b'r', b'k', 0xfd, b' ', b'S', 0xf6, b'y', b'l', b'e', b'm', b'e', b'k', b' ',
                              b'L', b'a', b'z', 0xfd, b'm']);
        t.extend_from_slice(b"';");
        assert_eq!(stream_title(&t).as_deref(), Some("Sezen Aksu - Şarkı Söylemek Lazım"));
        assert_eq!(decode_text(&[0xdd, b's', b't', b'a', b'n', b'b', b'u', b'l', 0x20, 0xd0, 0xf0]), "İstanbul Ğğ");
    }

    #[test]
    fn song_split() {
        assert_eq!(split_song("Sertab Erener - Everyway That I Can"), ("Everyway That I Can".into(), "Sertab Erener".into()));
        assert_eq!(split_song("Virgin Radio Türkiye"), ("Virgin Radio Türkiye".into(), String::new()));
        assert_eq!(split_song(" - "), ("-".into(), String::new()));
    }
}
