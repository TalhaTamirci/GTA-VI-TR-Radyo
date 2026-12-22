//! HTTP(S) through WinHTTP (Windows' own TLS, proxy settings and redirects): a radio stream read as it comes, and small
//! GETs (the Radio Browser directory, station logos). Every station checked on 2026-12-22 answers with an HTTP/1.x
//! status line (no bare "ICY 200 OK"), which WinHTTP takes.
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

/// What the stream servers see: a plain player name. A browser's agent gets a Shoutcast v2 server's status page (302
/// to /index.html, Pal Station 2026-12-22) instead of the stream.
pub const STREAM_AGENT: &str = "tr_radio/0.1";
/// Radio Browser asks for a descriptive agent.
pub const API_AGENT: &str = "tr_radio/0.1";

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } }
}
unsafe impl Send for H {}

pub struct Url { pub secure: bool, pub host: String, pub port: u16, pub path: String }

pub fn parse_url(url: &str) -> Result<Url, String> {
    let url = url.trim();
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") { (true, r) }
        else if let Some(r) = url.strip_prefix("http://") { (false, r) }
        else { return Err(format!("not an http(s) address: {url}")) };
    let (hostport, path) = match rest.find(['/', '?']) {
        Some(i) if rest.as_bytes()[i] == b'/' => (&rest[..i], rest[i..].to_string()),
        Some(i) => (&rest[..i], format!("/{}", &rest[i..])),
        None => (rest, "/".to_string()),
    };
    let hostport = hostport.rsplit('@').next().unwrap_or(hostport); // no credentials in station addresses
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| format!("bad port in {url}"))?),
        None => (hostport.to_string(), if secure { 443 } else { 80 }),
    };
    if host.is_empty() { return Err(format!("no host in {url}")); }
    Ok(Url { secure, host, port, path })
}

pub struct Response {
    _s: H, _c: H, r: H,
    pub status: u32,
    pub content_type: String,
    pub metaint: Option<usize>,
    pub icy_name: String,
}

unsafe fn header(r: *mut core::ffi::c_void, level: u32, name: Option<&str>) -> Option<String> {
    let name_w = name.map(HSTRING::from);
    let name_p = name_w.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null());
    let mut buf = vec![0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    WinHttpQueryHeaders(r, level, name_p, Some(buf.as_mut_ptr() as *mut core::ffi::c_void), &mut len, std::ptr::null_mut()).ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize / 2]))
}

/// GET `url` and read the headers; the body is then read with read(). `icy`: ask for in-band song titles.
pub fn get(url: &str, agent: &str, icy: bool, timeout_ms: i32) -> Result<Response, String> {
    let u = parse_url(url)?;
    unsafe {
        let fail = |what: &str| format!("{what} ({})", windows::core::Error::from_thread());
        let s = H(WinHttpOpen(&HSTRING::from(agent), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() { return Err(fail("WinHttpOpen")); }
        let _ = WinHttpSetTimeouts(s.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
        let c = H(WinHttpConnect(s.0, &HSTRING::from(u.host.as_str()), u.port, 0));
        if c.0.is_null() { return Err(fail(&format!("connecting to {}", u.host))); }
        let flags = if u.secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = H(WinHttpOpenRequest(c.0, &HSTRING::from("GET"), &HSTRING::from(u.path.as_str()), PCWSTR::null(),
                                     PCWSTR::null(), std::ptr::null(), flags));
        if r.0.is_null() { return Err(fail("WinHttpOpenRequest")); }
        let extra = if icy { "Icy-MetaData: 1\r\nAccept: */*\r\n" } else { "Accept: */*\r\n" };
        let headers: Vec<u16> = extra.encode_utf16().collect();
        WinHttpSendRequest(r.0, Some(&headers), None, 0, 0, 0).map_err(|e| format!("request to {}: {e}", u.host))?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| format!("answer from {}: {e}", u.host))?;
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
                            Some(&mut status as *mut u32 as *mut core::ffi::c_void), &mut len, std::ptr::null_mut())
            .map_err(|e| format!("status from {}: {e}", u.host))?;
        let content_type = header(r.0, WINHTTP_QUERY_CONTENT_TYPE, None).unwrap_or_default();
        let metaint = header(r.0, WINHTTP_QUERY_CUSTOM, Some("icy-metaint")).and_then(|v| v.trim().parse().ok()).filter(|&n| n > 0);
        let icy_name = header(r.0, WINHTTP_QUERY_CUSTOM, Some("icy-name")).unwrap_or_default();
        Ok(Response { _s: s, _c: c, r, status, content_type, metaint, icy_name })
    }
}

impl Response {
    /// Read some of the body into `buf`: the byte count, 0 at its end.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        let mut n = 0u32;
        unsafe { WinHttpReadData(self.r.0, buf.as_mut_ptr() as *mut core::ffi::c_void, buf.len() as u32, &mut n) }
            .map_err(|e| format!("reading: {e}"))?;
        Ok(n as usize)
    }

    /// The whole body, at most `max` bytes.
    pub fn body(&mut self, max: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 32 << 10];
        loop {
            let n = self.read(&mut buf)?;
            if n == 0 { return Ok(out); }
            out.extend_from_slice(&buf[..n]);
            if out.len() > max { return Err(format!("more than {max} bytes")); }
        }
    }
}

/// A small GET, 200 only.
pub fn fetch(url: &str, agent: &str, max: usize) -> Result<Vec<u8>, String> {
    let mut r = get(url, agent, false, 10_000)?;
    if r.status != 200 { return Err(format!("HTTP {}", r.status)); }
    r.body(max)
}

/// %-encoding for a query parameter.
pub fn query_escape(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let u = parse_url("http://stream.radyo45lik.com:4545/").unwrap();
        assert_eq!((u.secure, u.host.as_str(), u.port, u.path.as_str()), (false, "stream.radyo45lik.com", 4545, "/"));
        let u = parse_url("https://playerservices.streamtheworld.com/api/livestream-redirect/JOY_TURK_SC?/").unwrap();
        assert_eq!((u.secure, u.port, u.path.as_str()), (true, 443, "/api/livestream-redirect/JOY_TURK_SC?/"));
        let u = parse_url("http://46.20.3.250/;stream").unwrap();
        assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("46.20.3.250", 80, "/;stream"));
        let u = parse_url("http://shoutcast.radyogrup.com:1020").unwrap();
        assert_eq!((u.port, u.path.as_str()), (1020, "/"));
        let u = parse_url("https://live.radyositesihazir.com:10997/stream?type=http&nocache=1").unwrap();
        assert_eq!((u.port, u.path.as_str()), (10997, "/stream?type=http&nocache=1"));
        let u = parse_url("http://host.example?x=1").unwrap();
        assert_eq!(u.path, "/?x=1");
        assert!(parse_url("ftp://x/").is_err());
        assert!(parse_url("http://:80/").is_err());
    }

    #[test]
    fn escapes() {
        assert_eq!(query_escape("Radyo 45'lik"), "Radyo%2045%27lik");
        assert_eq!(query_escape("Süper"), "S%C3%BCper");
    }
}
