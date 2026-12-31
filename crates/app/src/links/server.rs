//! A small web server with the readings: for a phone, OBS, Home Assistant,
//! small screens, and another barometer. It only answers questions; nothing
//! can be changed through it.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

use barometer_core::color::Theme;
use barometer_core::metrics::Snapshot;
use barometer_core::png;
use barometer_core::settings::Settings;
use barometer_core::state::WidgetState;

use crate::picture::{Input, Painter};
use crate::{log, note};

const PAGE: &str = include_str!("page.html");
const OVERLAY: &str = include_str!("overlay.html");
const PATIENCE: Duration = Duration::from_secs(3);
const LONGEST_REQUEST: usize = 8 * 1024;
const MOST_VISITORS: usize = 24;

/// Where it listens, and who may ask.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    port: u16,
    /// Also for other devices in the home network, which need the key.
    network: bool,
    key: String,
}

impl From<&Settings> for Place {
    fn from(settings: &Settings) -> Self {
        Self {
            port: settings.server_port.try_into().unwrap_or(8790),
            network: settings.server_network,
            key: settings.server_key.clone(),
        }
    }
}

type Latest = Mutex<Option<(Snapshot, Settings)>>;

struct Shared {
    place: Place,
    /// Names of this PC. A web page could make up others to get in.
    names: Vec<String>,
    latest: Latest,
    pictures: Mutex<Sender<Job>>,
    visitors: AtomicUsize,
    closed: AtomicBool,
}

pub struct Server {
    shared: Arc<Shared>,
}

impl Server {
    pub fn start(place: Place) -> Self {
        let (pictures, jobs) = mpsc::channel();
        std::thread::spawn(move || paint(&jobs));
        let shared = Arc::new(Shared {
            place,
            names: names_of_this_pc(),
            latest: Mutex::default(),
            pictures: Mutex::new(pictures),
            visitors: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
        });
        let own = shared.clone();
        std::thread::spawn(move || listen(&own));
        Self { shared }
    }

    pub fn place(&self) -> &Place {
        &self.shared.place
    }

    pub fn publish(&self, snapshot: &Snapshot, settings: &Settings) {
        let sample = (snapshot.clone(), settings.clone());
        self.shared.paint(Job::Sample(Box::new(sample.clone())));
        *lock(&self.shared.latest) = Some(sample);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for visitors.
        let own = (Ipv4Addr::LOCALHOST, self.shared.place.port).into();
        let _ = TcpStream::connect_timeout(&own, Duration::from_millis(200));
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn paint(&self, job: Job) {
        let _ = lock(&self.pictures).send(job);
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

fn names_of_this_pc() -> Vec<String> {
    let name = std::env::var("COMPUTERNAME")
        .unwrap_or_default()
        .to_lowercase();
    let mut names = vec!["localhost".to_owned()];
    if !name.is_empty() {
        for ending in ["", ".local", ".lan", ".home", ".home.arpa", ".fritz.box"] {
            names.push(format!("{name}{ending}"));
        }
    }
    names
}

fn listen(shared: &Arc<Shared>) {
    let address = if shared.place.network {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    // One from before the settings changed may still be closing.
    let listener = (0..20).find_map(|attempt| {
        if shared.is_closed() {
            return None;
        }
        match TcpListener::bind((address, shared.place.port)) {
            Ok(listener) => Some(listener),
            Err(error) => {
                if attempt == 19 {
                    note!("port {} can't be used: {error}", shared.place.port);
                }
                std::thread::sleep(Duration::from_millis(250));
                None
            }
        }
    });
    let Some(listener) = listener else { return };
    // Closed before anybody could knock.
    if shared.is_closed() {
        return;
    }
    note!("the readings are at port {}", shared.place.port);
    for stream in listener.incoming() {
        if shared.is_closed() {
            return;
        }
        let Ok(stream) = stream else { continue };
        if shared.visitors.fetch_add(1, Ordering::Relaxed) >= MOST_VISITORS {
            shared.visitors.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let shared = shared.clone();
        std::thread::spawn(move || {
            if let Err(error) = serve(stream, &shared) {
                log!("a visitor left: {error}");
            }
            shared.visitors.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn serve(mut stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let near = stream.peer_addr()?.ip().is_loopback();
    let mut request = Vec::new();
    let mut part = [0; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let count = stream.read(&mut part)?;
        if count == 0 || request.len() > LONGEST_REQUEST {
            return Ok(());
        }
        request.extend(&part[..count]);
    }
    let request = String::from_utf8_lossy(&request);
    let answer = match Request::parse(&request) {
        Some(request) => answer(&request, near, shared),
        None => Answer::problem(400, "That isn't a question for a web server."),
    };
    let head = format!(
        "HTTP/1.1 {}\r\n\
         Content-Type: {}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; \
         script-src 'unsafe-inline'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        answer.status,
        answer.kind,
        answer.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&answer.body)?;
    stream.flush()
}

struct Request<'a> {
    path: &'a str,
    query: &'a str,
    host: &'a str,
}

impl<'a> Request<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let mut lines = text.split("\r\n");
        let mut words = lines.next()?.split(' ');
        if words.next()? != "GET" {
            return None;
        }
        let target = words.next()?;
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let host = lines.find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("host").then_some(value.trim())
        });
        Some(Self {
            path,
            query,
            host: host.unwrap_or(""),
        })
    }

    fn word(&self, name: &str) -> Option<&'a str> {
        let mut parts = self.query.split('&');
        parts.find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
    }

    /// Whether the address names this PC. Otherwise some web page tries to
    /// reach it under a name of its own.
    fn is_for_us(&self, names: &[String]) -> bool {
        let name = match self.host.rsplit_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => self.host,
        };
        let name = name.trim_start_matches('[').trim_end_matches(']');
        let name = name.trim_end_matches('.').to_lowercase();
        name.parse::<IpAddr>().is_ok() || names.contains(&name)
    }
}

struct Answer {
    status: &'static str,
    kind: &'static str,
    body: Vec<u8>,
}

impl Answer {
    fn good(kind: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: "200 OK",
            kind,
            body: body.into(),
        }
    }

    fn problem(status: u16, words: &str) -> Self {
        Self {
            status: match status {
                400 => "400 Bad Request",
                403 => "403 Forbidden",
                404 => "404 Not Found",
                _ => "503 Service Unavailable",
            },
            kind: "text/plain; charset=utf-8",
            body: words.into(),
        }
    }
}

fn answer(request: &Request, near: bool, shared: &Shared) -> Answer {
    if !request.is_for_us(&shared.names) {
        return Answer::problem(403, "Use the address of this PC.");
    }
    let key = &shared.place.key;
    let known = !key.is_empty() && request.word("key") == Some(key.as_str());
    if !near && !(shared.place.network && known) {
        return Answer::problem(403, "The address needs the key from barometer's settings.");
    }
    const HTML: &str = "text/html; charset=utf-8";
    match request.path {
        "/" => return Answer::good(HTML, PAGE),
        "/overlay" => return Answer::good(HTML, OVERLAY),
        _ => {}
    }
    let latest = lock(&shared.latest).clone();
    let Some((snapshot, settings)) = latest else {
        return Answer::problem(503, "There are no readings yet.");
    };
    match request.path {
        "/api/readings" => Answer::good(
            "application/json; charset=utf-8",
            super::as_json(&snapshot, &settings),
        ),
        "/metrics" => Answer::good(
            "text/plain; version=0.0.4; charset=utf-8",
            super::as_metrics(&snapshot),
        ),
        "/widget.png" => {
            let scale = request.word("scale").and_then(|scale| scale.parse().ok());
            let (reply, picture) = mpsc::channel();
            shared.paint(Job::Picture {
                scale: scale
                    .filter(|s: &f64| s.is_finite())
                    .unwrap_or(2.0)
                    .clamp(1.0, 6.0),
                light: request.word("theme") == Some("light"),
                reply,
            });
            match picture.recv_timeout(PATIENCE) {
                Ok(Some(picture)) => Answer::good("image/png", picture),
                _ => Answer::problem(503, "There is no picture at the moment."),
            }
        }
        _ => Answer::problem(404, "There is nothing here."),
    }
}

enum Job {
    Sample(Box<(Snapshot, Settings)>),
    Picture {
        scale: f64,
        /// For a light background.
        light: bool,
        reply: Sender<Option<Vec<u8>>>,
    },
}

/// Draws the widget as it is on the taskbar. Ends once the server is gone.
fn paint(jobs: &Receiver<Job>) {
    let mut state = WidgetState::default();
    let mut settings = Settings::default();
    let mut painter = None;
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Sample(sample) => {
                let (snapshot, new) = *sample;
                if !new.same_history(&settings) {
                    state.clear_history();
                }
                settings = new;
                state.push(snapshot, &settings);
            }
            Job::Picture {
                scale,
                light,
                reply,
            } => {
                if painter.is_none() {
                    painter = Painter::new().ok();
                }
                let input = Input {
                    settings: settings.clone(),
                    theme: Theme {
                        light,
                        ..Theme::default()
                    },
                    scale,
                    room: 2000.0,
                    side: None,
                    tray: None,
                };
                let picture = painter
                    .as_mut()
                    .and_then(|painter| painter.paint(&state, &input, Instant::now()).ok())
                    .flatten();
                let picture = picture.map(|p| png::write(p.width, p.height, &p.rgba));
                let _ = reply.send(picture);
            }
        }
    }
}

/// A key that nobody can guess.
pub fn new_key() -> String {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 16];
    let made = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if made.is_err() {
        return String::new();
    }
    let letter = |byte: &u8| char::from(LETTERS[usize::from(byte % 32)]);
    bytes.iter().map(letter).collect()
}

/// This PC's address in the home network. Nothing is sent to find it out.
pub fn address_of_this_pc() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // An address that is reserved for documents. Windows only looks up which
    // way it would go.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(port: u16, path: &str, host: &str) -> (String, Vec<u8>) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let end = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(answer[..end].to_vec()).unwrap();
        (head, answer[end + 4..].to_vec())
    }

    fn wait_for(port: u16) {
        for _ in 0..100 {
            if TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the server didn't start");
    }

    #[test]
    fn answers_only_this_pc() {
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let place = Place {
            port,
            network: false,
            key: String::new(),
        };
        let server = Server::start(place);
        wait_for(port);
        let host = format!("127.0.0.1:{port}");
        assert!(ask(port, "/api/readings", &host).0.contains("503"));
        let mut snapshot = Snapshot::empty(Instant::now());
        snapshot.cpu = Some(45.0);
        server.publish(&snapshot, &Settings::default());

        let (head, body) = ask(port, "/api/readings", &host);
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert!(String::from_utf8(body).unwrap().contains("\"cpuUse\""));
        let (head, body) = ask(port, "/", "localhost");
        assert!(head.contains("text/html") && body == PAGE.as_bytes());
        let (head, body) = ask(port, "/widget.png?scale=1", &host);
        assert!(head.contains("image/png") && body.starts_with(b"\x89PNG"));
        assert!(ask(port, "/metrics", &host).0.contains("200"));
        assert!(ask(port, "/secret", &host).0.contains("404"));
        for stranger in ["example.com", "localhost.example.com", ""] {
            let head = ask(port, "/api/readings", stranger).0;
            assert!(head.contains("403"), "{stranger}: {head}");
        }
        drop(server);
        std::thread::sleep(Duration::from_millis(100));
        // The port is free again.
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    }

    #[test]
    fn closes_even_right_after_it_started() {
        for _ in 0..20 {
            let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = free.local_addr().unwrap().port();
            drop(free);
            drop(Server::start(Place {
                port,
                network: false,
                key: String::new(),
            }));
            std::thread::sleep(Duration::from_millis(30));
            TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        }
    }

    #[test]
    fn others_need_the_key() {
        let (pictures, _jobs) = mpsc::channel();
        let shared = |network, key: &str| Shared {
            place: Place {
                port: 1,
                network,
                key: key.into(),
            },
            names: Vec::new(),
            latest: Mutex::default(),
            pictures: Mutex::new(pictures.clone()),
            visitors: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
        };
        let status = |shared: &Shared, query| {
            let request = Request {
                path: "/",
                query,
                host: "192.168.1.5:8790",
            };
            answer(&request, false, shared).status
        };
        let open = shared(true, "abc");
        assert_eq!(status(&open, "scale=2&key=abc"), "200 OK");
        assert_eq!(status(&open, "key=abcd"), "403 Forbidden");
        assert_eq!(status(&open, ""), "403 Forbidden");
        assert_eq!(status(&shared(true, ""), "key="), "403 Forbidden");
        assert_eq!(status(&shared(false, "abc"), "key=abc"), "403 Forbidden");
    }

    #[test]
    fn keys_differ() {
        let (first, second) = (new_key(), new_key());
        assert!(first.len() == 16 && first != second);
        // It must fit into an address as it is.
        let address = format!("pc/cpuUse?key={first}");
        assert!(address.parse::<barometer_core::remote::Remote>().is_ok());
    }
}
