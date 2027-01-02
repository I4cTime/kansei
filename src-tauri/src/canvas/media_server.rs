//! The HTTP listener that plays the files of media cards.
//!
//! WebKitGTK's player takes `http`, `https` and `blob` URLs only, and wry can
//! answer a custom scheme only with a whole file in memory, so media does not
//! go through `kcanvas` ([`super::protocol`]). This serves it on `127.0.0.1`, on
//! a port the system picks, from the first time a URL is asked for.
//!
//! Any program on the machine and any web page in a browser can reach the port,
//! so nothing is served but `/m/<ticket>`: 128 random bits that stand for one
//! card. `Host` has to be the address itself, so a web site whose name is made
//! to point here gets nothing, and there is no CORS header. What a request
//! leads to is checked again every time: the card, its kind and its file.
//!
//! The threads are never joined: they end with the process.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use super::store::{self, Kind};
use super::{canvas_dir, media};

/// The longest request line and headers taken.
const MAX_HEAD: usize = 8 * 1024;
/// How much of a file is in memory for each connection.
const PIECE: usize = 64 * 1024;

#[derive(Clone, Copy)]
struct Limits {
    connections: usize,
    /// For the whole head, not for each read of it.
    head: Duration,
    /// Without any progress.
    write: Duration,
}

const LIMITS: Limits = Limits {
    connections: 8,
    head: Duration::from_secs(10),
    write: Duration::from_secs(30),
};

struct Ticket {
    /// 32 hex digits.
    secret: String,
    canvas: String,
    card: String,
    /// The dir of the canvas.
    dir: PathBuf,
}

#[derive(Default)]
struct Inner {
    /// None until the listener runs.
    port: Option<u16>,
    tickets: Vec<Ticket>,
}

struct Shared {
    limits: Limits,
    inner: Mutex<Inner>,
    /// Connections being served.
    busy: AtomicUsize,
}

/// The listener and its tickets, for the running app.
pub struct MediaServer(Arc<Shared>);

impl Default for MediaServer {
    fn default() -> Self {
        Self::with(LIMITS)
    }
}

impl MediaServer {
    fn with(limits: Limits) -> Self {
        Self(Arc::new(Shared {
            limits,
            inner: Mutex::default(),
            busy: AtomicUsize::new(0),
        }))
    }

    /// The URL that plays a media card, the same one until its ticket goes.
    pub fn url(&self, root: &Path, canvas: &str, card: &str) -> Result<String, String> {
        let dir = canvas_dir(root, canvas)?;
        let (found, _) = store::get(&dir, card)?;
        if found.kind != Kind::Media {
            return Err("This card has no media".into());
        }
        if !store::media_info(&dir, card)?.exists {
            return Err("the file of this card is gone".into());
        }
        store::open_media(&found)?;

        let mut inner = self.0.lock();
        let port = match inner.port {
            Some(port) => port,
            None => {
                let port = listen(&self.0)
                    .map_err(|e| format!("could not start the media player's server: {e}"))?;
                *inner.port.insert(port)
            }
        };
        let known = inner
            .tickets
            .iter()
            .find(|t| t.canvas == canvas && t.card == card);
        let secret = match known {
            Some(ticket) => ticket.secret.clone(),
            None => {
                let secret = random().map_err(|e| format!("could not make a media link: {e}"))?;
                inner.tickets.push(Ticket {
                    secret: secret.clone(),
                    canvas: canvas.into(),
                    card: card.into(),
                    dir,
                });
                secret
            }
        };
        Ok(format!("http://{}:{port}/m/{secret}", Ipv4Addr::LOCALHOST))
    }

    /// Forget the tickets of the cards (canvas id, card id) `gone` names.
    pub fn forget_where(&self, gone: impl Fn(&str, &str) -> bool) {
        self.0.lock().tickets.retain(|t| !gone(&t.canvas, &t.card));
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The canvas dir and card id a ticket stands for. Looks at every ticket
    /// and every digit, so the time it takes says nothing about a near miss.
    fn find(&self, given: &str) -> Option<(PathBuf, String)> {
        let mut found = None;
        for t in &self.lock().tickets {
            if same(t.secret.as_bytes(), given.as_bytes()) {
                found = Some((t.dir.clone(), t.card.clone()));
            }
        }
        found
    }
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

/// 128 bits from the system as hex.
fn random() -> io::Result<String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A place among the connections, given back when it is dropped.
struct Slot(Arc<Shared>);

impl Slot {
    fn take(shared: &Arc<Shared>) -> Option<Self> {
        let most = shared.limits.connections;
        // Count first, then look: one thread accepts, so nothing races this,
        // and a place taken for a moment too many is given straight back.
        if shared.busy.fetch_add(1, Ordering::SeqCst) < most {
            Some(Self(shared.clone()))
        } else {
            shared.busy.fetch_sub(1, Ordering::SeqCst);
            None
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Start the listener and return its port.
fn listen(shared: &Arc<Shared>) -> io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let shared = shared.clone();
    thread::Builder::new()
        .name("canvas-media".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    // Out of file descriptors, most likely: do not spin.
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                // Over the limit or without a thread the connection is dropped,
                // which closes it.
                if let Some(slot) = Slot::take(&shared) {
                    let _ =
                        thread::Builder::new()
                            .name("canvas-media-io".into())
                            .spawn(move || {
                                // The client went away or was too slow.
                                let _ = serve(&slot.0, stream, port);
                            });
                }
            }
        })?;
    Ok(port)
}

fn serve(shared: &Shared, mut stream: TcpStream, port: u16) -> io::Result<()> {
    stream.set_write_timeout(Some(shared.limits.write))?;
    let head = read_head(&mut stream, shared.limits.head);
    let answer = head
        .as_deref()
        .and_then(|head| parse(head, port))
        .and_then(|req| answer(shared, &req));
    let Some((head, body)) = answer else {
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    stream.write_all(head.as_bytes())?;
    match body {
        Some((file, len)) => send(file, len, &mut stream),
        None => Ok(()),
    }
}

/// Everything up to the empty line, None when that does not come within `time`
/// and [`MAX_HEAD`] bytes.
fn read_head(stream: &mut TcpStream, time: Duration) -> Option<String> {
    let end = Instant::now() + time;
    let mut head = Vec::new();
    let mut buf = [0; 1024];
    loop {
        // A timeout of zero would be an error.
        let left = end.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let n = match stream.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        head.extend_from_slice(&buf[..n]);
        let at = head.windows(4).position(|w| w == b"\r\n\r\n");
        if at.unwrap_or(head.len()) > MAX_HEAD {
            return None;
        }
        if let Some(at) = at {
            head.truncate(at);
            return String::from_utf8(head).ok();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Request<'a> {
    /// HEAD: no content.
    bare: bool,
    ticket: &'a str,
    range: Option<&'a str>,
}

/// The parts of a request this answers, None for every other one.
fn parse(head: &str, port: u16) -> Option<Request<'_>> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target, version) = (first.next()?, first.next()?, first.next()?);
    let bare = match method {
        "GET" => false,
        "HEAD" => true,
        _ => return None,
    };
    if first.next().is_some() || !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return None;
    }
    let (mut hosts, mut ranges) = (Vec::new(), Vec::new());
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.contains(|c: char| c.is_ascii_whitespace()) {
            return None;
        }
        if name.eq_ignore_ascii_case("host") {
            hosts.push(value.trim());
        } else if name.eq_ignore_ascii_case("range") {
            ranges.push(value.trim());
        }
    }
    if hosts != [format!("{}:{port}", Ipv4Addr::LOCALHOST)] {
        return None;
    }
    Some(Request {
        bare,
        ticket: target.strip_prefix("/m/")?,
        // Two of them are as good as none.
        range: ranges.first().copied().filter(|_| ranges.len() == 1),
    })
}

/// The part of a file a request is answered with.
#[derive(Debug, PartialEq, Eq)]
enum Slice {
    Whole,
    /// First and last byte.
    Part(u64, u64),
    /// The range starts behind the end.
    Outside,
}

/// The digits of a position. One too large for a number is behind every end.
fn position(digits: &str) -> Option<u64> {
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().unwrap_or(u64::MAX))
}

/// The first and last byte of a header that is one plain range of bytes, as
/// written: `a-b`, `a-` or `-n`.
fn one_range(header: &str) -> Option<(Option<u64>, Option<u64>)> {
    let (unit, range) = header.split_once('=')?;
    let (first, last) = range.trim().split_once('-')?;
    let (a, b) = (position(first), position(last));
    let sound = unit.trim().eq_ignore_ascii_case("bytes")
        && (a.is_some() || first.is_empty())
        && (b.is_some() || last.is_empty())
        && match (a, b) {
            (Some(a), Some(b)) => a <= b,
            (None, None) => false,
            _ => true,
        };
    sound.then_some((a, b))
}

/// What to send of `len` bytes for a `Range` header. As RFC 9110 has it, a
/// header that is not one plain range (several ranges, another unit, nonsense)
/// counts as none.
fn slice(range: Option<&str>, len: u64) -> Slice {
    let (first, last) = match range.and_then(one_range) {
        None => return Slice::Whole,
        Some((Some(first), last)) => (first, last.unwrap_or(u64::MAX)),
        Some((None, n)) => (len.saturating_sub(n.unwrap_or(0)), u64::MAX),
    };
    if first >= len {
        return Slice::Outside;
    }
    Slice::Part(first, last.min(len - 1))
}

/// A file at the first byte to send, and how many to send.
type Body = (File, u64);

/// The head of the answer, and the content unless there is none to send. None
/// when the ticket is not known or its card cannot be played any more.
fn answer(shared: &Shared, req: &Request) -> Option<(String, Option<Body>)> {
    let (dir, card) = shared.find(req.ticket)?;
    let (card, _) = store::get(&dir, &card).ok()?;
    let media::Opened {
        mut file,
        bytes: total,
        format,
    } = store::open_media(&card).ok()?;
    let (status, first, len, range) = match slice(req.range, total) {
        Slice::Whole => ("200 OK", 0, total, String::new()),
        Slice::Part(first, last) => (
            "206 Partial Content",
            first,
            last - first + 1,
            format!("Content-Range: bytes {first}-{last}/{total}\r\n"),
        ),
        Slice::Outside => {
            let head = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return Some((head, None));
        }
    };
    file.seek(SeekFrom::Start(first)).ok()?;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {len}\r\n{range}\
         Accept-Ranges: bytes\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        format.mime
    );
    Some((head, (!req.bare).then_some((file, len))))
}

/// Copy `len` bytes, or fewer when the file has become shorter: the client sees
/// that in the length it was told.
fn send(file: File, len: u64, out: &mut impl Write) -> io::Result<()> {
    let mut file = file.take(len);
    let mut piece = vec![0; PIECE];
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(()),
            n => out.write_all(&piece[..n])?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::media::tests::MP4;
    use super::super::store::tests::{PNG, each_hostile_file, inline, media_file};
    use super::*;
    use std::fs::{self, OpenOptions};

    struct Setup {
        server: MediaServer,
        tmp: tempfile::TempDir,
        clip: PathBuf,
        card: String,
        port: u16,
        ticket: String,
    }

    fn setup_with(limits: Limits) -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let clip = tmp.path().canonicalize().unwrap().join("clip.mp4");
        fs::write(&clip, MP4).unwrap();
        let card = store::add(&tmp.path().join("tab-1"), media_file(&clip)).unwrap();
        let server = MediaServer::with(limits);
        let url = server.url(tmp.path(), "tab-1", &card.id).unwrap();
        let (port, ticket) = url
            .strip_prefix("http://127.0.0.1:")
            .unwrap()
            .split_once("/m/")
            .unwrap();
        Setup {
            port: port.parse().unwrap(),
            ticket: ticket.to_owned(),
            card: card.id,
            server,
            tmp,
            clip,
        }
    }

    fn setup() -> Setup {
        setup_with(LIMITS)
    }

    impl Setup {
        fn connect(&self) -> TcpStream {
            let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            stream
        }

        /// Send these bytes and return the head and the content of the answer.
        fn raw(&self, request: &str) -> (String, Vec<u8>) {
            let mut stream = self.connect();
            stream.write_all(request.as_bytes()).unwrap();
            let mut all = Vec::new();
            stream.read_to_end(&mut all).unwrap();
            let at = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let body = all.split_off(at + 4);
            (String::from_utf8(all).unwrap(), body)
        }

        /// A request like the player's; `more` are lines after `Host`.
        fn ask(&self, method: &str, path: &str, more: &str) -> (String, Vec<u8>) {
            let port = self.port;
            self.raw(&format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}\r\n"
            ))
        }

        fn path(&self) -> String {
            format!("/m/{}", self.ticket)
        }

        fn range(&self, range: &str) -> (String, Vec<u8>) {
            self.ask("GET", &self.path(), &format!("Range: {range}\r\n"))
        }

        fn refused(&self) -> bool {
            self.ask("GET", &self.path(), "") == nothing()
                && self.ask("HEAD", &self.path(), "") == nothing()
        }

        fn wait_for(&self, busy: usize) {
            let end = Instant::now() + Duration::from_secs(10);
            while self.server.0.busy.load(Ordering::SeqCst) != busy {
                assert!(Instant::now() < end, "never {busy} connections");
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn nothing() -> (String, Vec<u8>) {
        let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        (head.into(), Vec::new())
    }

    fn head(status: &str, len: usize, range: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nContent-Length: {len}\r\n{range}\
             Accept-Ranges: bytes\r\nX-Content-Type-Options: nosniff\r\n\
             Cache-Control: no-store\r\nConnection: close\r\n\r\n"
        )
    }

    #[test]
    fn plays_a_file_whole_and_in_parts() {
        let s = setup();
        let total = MP4.len();
        let whole = head("200 OK", total, "");
        assert_eq!(s.ask("GET", &s.path(), ""), (whole.clone(), MP4.to_vec()));
        assert_eq!(s.ask("HEAD", &s.path(), ""), (whole.clone(), Vec::new()));
        for (range, first, last) in [
            ("bytes=4-7", 4, 7),
            ("bytes=0-", 0, total - 1),
            ("bytes=8-", 8, total - 1),
            ("bytes=-5", total - 5, total - 1),
            ("bytes=8-9999", 8, total - 1),
        ] {
            let line = format!("Content-Range: bytes {first}-{last}/{total}\r\n");
            let head = head("206 Partial Content", last - first + 1, &line);
            let want = (head, MP4[first..=last].to_vec());
            assert_eq!(s.range(range), want, "{range}");
        }
        let (head, body) = s.ask("HEAD", &s.path(), "rAnGe: bytes=4-7\r\n");
        assert!(head.contains("Content-Range: bytes 4-7/") && body.is_empty());

        // Several ranges, in one header or two, or nonsense: the whole file.
        for more in [
            "Range: bytes=0-1,4-5\r\n",
            "Range: bytes=0-1\r\nRange: bytes=4-5\r\n",
            "Range: bytes=7-4\r\n",
            "Range: lines=1-2\r\n",
        ] {
            assert_eq!(s.ask("GET", &s.path(), more).0, whole, "{more}");
        }
        for range in ["bytes=5000-", "bytes=-0"] {
            let want = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            assert_eq!(s.range(range), (want, Vec::new()), "{range}");
        }
    }

    #[test]
    fn everything_else_is_an_empty_404() {
        let s = setup();
        let (port, path) = (s.port, s.path());
        let last = if path.ends_with('0') { "1" } else { "0" };
        let near = format!("{}{last}", &path[..path.len() - 1]);
        for other in [
            &*near,
            &path[..path.len() - 1],
            &format!("{path}0"),
            &path.to_uppercase(),
            &format!("{path}/"),
            &format!("{path}/x"),
            &format!("{path}?a"),
            &format!("/m/../m/{}", s.ticket),
            &format!("/{path}"),
            &format!("http://127.0.0.1:{port}{path}"),
            &path[1..],
            "/m/",
            "/m/../../etc/passwd",
            "/",
            "*",
        ] {
            assert_eq!(s.ask("GET", other, ""), nothing(), "{other}");
        }
        for method in ["POST", "PUT", "DELETE", "OPTIONS", "CONNECT", "get", ""] {
            assert_eq!(s.ask(method, &path, ""), nothing(), "{method}");
        }
        let host = format!("Host: 127.0.0.1:{port}");
        for request in [
            format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
            format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
                port ^ 1
            ),
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
            format!("GET {path} HTTP/1.1\r\nHost: evil.example:{port}\r\n\r\n"),
            format!("GET {path} HTTP/1.1\r\n\r\n"),
            format!("GET {path} HTTP/1.1\r\n{host}\r\n{host}\r\n\r\n"),
            format!("GET {path} HTTP/1.1\r\n{host}\r\nno colon\r\n\r\n"),
            format!("GET {path} HTTP/1.1\r\n{host}\r\n folded: x\r\n\r\n"),
            format!("GET {path} HTTP/2\r\n{host}\r\n\r\n"),
            format!("GET {path}\r\n{host}\r\n\r\n"),
            format!("GET  {path} HTTP/1.1\r\n{host}\r\n\r\n"),
            "\r\n\r\n".into(),
        ] {
            assert_eq!(s.raw(&request), nothing(), "{request}");
        }
        // The name of a header in any case, as the player may send it.
        let request = format!("GET {path} HTTP/1.1\r\nhOST:127.0.0.1:{port}\r\n\r\n");
        assert_eq!(s.raw(&request).1, MP4);
    }

    #[test]
    fn a_head_is_short_and_quick() {
        let s = setup_with(Limits {
            head: Duration::from_millis(300),
            ..LIMITS
        });
        // Just under and over the limit.
        let pad = |n: usize| s.ask("GET", &s.path(), &format!("X: {}\r\n", "a".repeat(n)));
        assert_eq!(pad(MAX_HEAD - 200).1, MP4);
        // The rest may still be on its way when this is answered, and then the
        // answer can be lost: what counts is that the file does not come.
        let mut stream = s.connect();
        let _ = stream.write_all(format!("GET {} HTTP/1.1\r\nX: ", s.path()).as_bytes());
        let _ = stream.write_all(&[b'a'; 2 * MAX_HEAD]);
        let mut got = Vec::new();
        let _ = stream.read_to_end(&mut got);
        assert!(got.is_empty() || got == nothing().0.as_bytes());

        // A byte now and then does not buy more time.
        let started = Instant::now();
        let mut stream = s.connect();
        while started.elapsed() < Duration::from_secs(5) {
            if stream.write_all(b"G").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(started.elapsed() < Duration::from_secs(4));
        s.wait_for(0);
    }

    #[test]
    fn a_ninth_connection_is_closed() {
        let s = setup();
        let eight: Vec<_> = (0..8).map(|_| s.connect()).collect();
        s.wait_for(8);
        let started = Instant::now();
        // An end or a reset, at once and without a word.
        assert!(matches!(s.connect().read(&mut [0; 1]), Ok(0) | Err(_)));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(eight);
        s.wait_for(0);
        assert_eq!(s.ask("GET", &s.path(), "").1, MP4);
    }

    /// Make the clip 64 MiB long without writing it.
    fn grow(s: &Setup) -> u64 {
        let len = 64 * 1024 * 1024;
        let file = OpenOptions::new().write(true).open(&s.clip).unwrap();
        file.set_len(len).unwrap();
        len
    }

    #[test]
    fn the_end_of_a_large_file_comes_without_the_rest() {
        let s = setup();
        let len = grow(&s);
        let started = Instant::now();
        let (head, body) = s.range(&format!("bytes={}-", len - 100));
        assert!(head.contains(&format!("bytes {}-{}/{len}\r\n", len - 100, len - 1)));
        assert_eq!(body, [0; 100]);
        let (head, _) = s.ask("HEAD", &s.path(), "");
        assert!(head.contains(&format!("Content-Length: {len}\r\n")));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_client_that_does_not_read_is_let_go() {
        let s = setup_with(Limits {
            write: Duration::from_millis(300),
            ..LIMITS
        });
        grow(&s);
        let mut stream = s.connect();
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            s.path(),
            s.port
        );
        stream.write_all(request.as_bytes()).unwrap();
        stream.read_exact(&mut [0; 1]).unwrap();
        s.wait_for(0);
    }

    #[test]
    fn a_file_that_shrinks_ends_the_answer() {
        let s = setup();
        let len = grow(&s);
        let file = File::open(&s.clip).unwrap();
        OpenOptions::new()
            .write(true)
            .open(&s.clip)
            .unwrap()
            .set_len(PIECE as u64 + 10)
            .unwrap();
        let mut out = Vec::new();
        send(file, len, &mut out).unwrap();
        assert_eq!(out.len(), PIECE + 10);
    }

    #[test]
    fn the_card_and_the_file_are_checked_every_time() {
        let s = setup();
        assert!(!s.refused());
        for bytes in [&b"some text"[..], b"<!doctype html>", PNG, b""] {
            fs::write(&s.clip, bytes).unwrap();
            assert!(s.refused());
        }
        let good = s.clip.with_file_name("good.mp4");
        fs::write(&good, MP4).unwrap();
        each_hostile_file(&s.clip, &good, 1024, |what| assert!(s.refused(), "{what}"));
        // Gone, then back.
        assert!(s.refused());
        fs::write(&s.clip, MP4).unwrap();
        assert!(!s.refused());

        store::delete(&s.tmp.path().join("tab-1"), &s.card).unwrap();
        assert!(s.refused());
    }

    #[test]
    fn a_card_has_one_ticket_until_it_goes() {
        let s = setup();
        let url = |card: &str| s.server.url(s.tmp.path(), "tab-1", card);
        let first = url(&s.card).unwrap();
        assert!(first.ends_with(&s.ticket));
        assert!(s.ticket.len() == 32 && s.ticket.bytes().all(|b| b.is_ascii_hexdigit()));

        let canvas = s.tmp.path().join("tab-1");
        let other = store::add(&canvas, media_file(&s.clip)).unwrap().id;
        let second = url(&other).unwrap();
        assert_ne!(first, second);
        assert_eq!(first[..first.len() - 32], second[..second.len() - 32]);

        s.server
            .forget_where(|canvas, card| canvas == "tab-1" && card == s.card);
        assert!(s.refused());
        assert_eq!(url(&other).unwrap(), second);
        assert_ne!(url(&s.card).unwrap(), first);
        s.server.forget_where(|_, _| true);
        assert!(s.server.0.lock().tickets.is_empty());

        let image = store::add(&canvas, inline(PNG)).unwrap().id;
        assert_eq!(url(&image).unwrap_err(), "This card has no media");
        assert_eq!(
            url("1798675200000-0a1b2c3d").unwrap_err(),
            "This card was deleted"
        );
        assert!(s.server.url(s.tmp.path(), "../x", &s.card).is_err());
        fs::write(&s.clip, "text").unwrap();
        assert_eq!(url(&s.card).unwrap_err(), media::REFUSED);
        fs::remove_file(&s.clip).unwrap();
        assert_eq!(url(&s.card).unwrap_err(), "the file of this card is gone");
        assert!(s.server.0.lock().tickets.is_empty());
    }

    #[test]
    fn nothing_listens_before_the_first_url() {
        let server = MediaServer::default();
        assert_eq!(server.0.lock().port, None);
        let tmp = tempfile::tempdir().unwrap();
        assert!(server.url(tmp.path(), "tab-1", "x").is_err());
        assert_eq!(server.0.lock().port, None);
    }

    #[test]
    fn a_range_is_one_part_or_nothing() {
        use Slice::{Outside, Part, Whole};
        for (range, want) in [
            ("bytes=0-9", Part(0, 9)),
            ("bytes=0-0", Part(0, 0)),
            ("bytes=99-99", Part(99, 99)),
            ("bytes=90-200", Part(90, 99)),
            ("bytes=0-", Part(0, 99)),
            ("bytes=90-", Part(90, 99)),
            ("bytes=-10", Part(90, 99)),
            ("bytes=-500", Part(0, 99)),
            ("Bytes = 5-6", Part(5, 6)),
            ("bytes=5-99999999999999999999999", Part(5, 99)),
            ("bytes=100-", Outside),
            ("bytes=100-200", Outside),
            ("bytes=99999999999999999999999-", Outside),
            ("bytes=-0", Outside),
            // Not one range of bytes: as if it was not there.
            ("bytes=9-5", Whole),
            ("bytes=0-1,5-6", Whole),
            ("bytes=200-x", Whole),
            ("bytes=x-5", Whole),
            ("bytes=-", Whole),
            ("bytes=", Whole),
            ("bytes=+1-5", Whole),
            ("bytes=--5", Whole),
            ("items=0-9", Whole),
            ("0-9", Whole),
            ("", Whole),
        ] {
            assert_eq!(slice(Some(range), 100), want, "{range}");
        }
        assert_eq!(slice(None, 100), Whole);
        assert_eq!(slice(Some("bytes=5-"), u64::MAX), Part(5, u64::MAX - 1));
    }
}
