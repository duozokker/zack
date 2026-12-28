//! The way back from the browser to a program on the same computer (RFC 8252). The program listens
//! on this computer only. The page where a person approves sends the browser there with a code, so
//! a link that came from somebody else leads nowhere.
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

const PATH: &str = "/zack";
/// No browser sends more to a page it never saw.
const HEAD: usize = 16 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);
/// Browsers open a few connections ahead of time and say nothing on them.
const AT_ONCE: usize = 16;

/// Whether a browser may be sent here: our path on the computer it runs on, with any port. Not
/// `localhost`, which is a name that can lead elsewhere, and written in one way only.
pub fn allowed(address: &str) -> bool {
    let host = address
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_suffix(PATH));
    host.is_some_and(|host| {
        host.parse::<SocketAddr>().is_ok_and(|a| {
            let here = a.ip() == Ipv4Addr::LOCALHOST || a.ip() == Ipv6Addr::LOCALHOST;
            here && a.port() != 0 && a.to_string() == host
        })
    })
}
/// Whether this can stand in an address as it is and is hard to guess.
pub fn opaque(state: &str) -> bool {
    (32..=128).contains(&state.len())
        && state
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The program that opens a page for the person at this computer, if there is one. Over SSH they
/// sit at another computer.
pub fn browser() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if set("SSH_CONNECTION").or_else(|| set("SSH_TTY")).is_some() {
        return None;
    }
    if cfg!(target_os = "macos") {
        return Some("/usr/bin/open".into());
    }
    if cfg!(windows) {
        // It hands the link to the browser of this person.
        let explorer = PathBuf::from(set("SystemRoot")?).join("explorer.exe");
        return explorer.is_file().then_some(explorer);
    }
    set("DISPLAY").or_else(|| set("WAYLAND_DISPLAY"))?;
    std::env::split_paths(&set("PATH")?)
        .map(|dir| dir.join("xdg-open"))
        .find(|path| path.is_file())
}

/// The browser came back with this code. It waits for an answer.
pub struct Arrived {
    pub code: String,
    stream: TcpStream,
}
impl Arrived {
    /// Sends the browser on to a page of the server, which says how it ended. This also takes the
    /// code out of the address line.
    pub fn go(mut self, link: &str) {
        let _ = write!(
            self.stream,
            "HTTP/1.1 303 See Other\r\nLocation: {link}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }
}

/// Waits for the browser. Dropping it closes the port.
pub struct Loopback {
    address: String,
    state: String,
    over: Arc<AtomicBool>,
}
impl Loopback {
    /// `state` is a fresh secret. `found` is called once, for the first request that has it.
    /// Nothing when this computer gives no port.
    pub fn open(state: String, found: impl FnOnce(Arrived) + Send + 'static) -> Option<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .or_else(|_| TcpListener::bind((Ipv6Addr::LOCALHOST, 0)))
            .ok()?;
        listener.set_nonblocking(true).ok()?;
        let address = format!("http://{}{PATH}", listener.local_addr().ok()?);
        let over = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            state: state.clone(),
            over: over.clone(),
            open: AtomicUsize::new(0),
            found: std::sync::Mutex::new(Some(Box::new(found))),
        });
        std::thread::Builder::new()
            .name("zack-loopback".into())
            .spawn(move || shared.listen(&listener))
            .ok()?;
        Some(Self {
            address,
            state,
            over,
        })
    }
    /// What the request for the sign-in adds.
    pub fn fields(&self) -> [(&str, &str); 2] {
        [("redirect_uri", &self.address), ("state", &self.state)]
    }
}
impl Drop for Loopback {
    fn drop(&mut self) {
        self.over.store(true, SeqCst);
    }
}

type Found = Box<dyn FnOnce(Arrived) + Send>;
struct Shared {
    state: String,
    over: Arc<AtomicBool>,
    open: AtomicUsize,
    found: std::sync::Mutex<Option<Found>>,
}
impl Shared {
    fn listen(self: Arc<Self>, listener: &TcpListener) {
        while !self.over.load(SeqCst) {
            let Ok((stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            if self.open.load(SeqCst) >= AT_ONCE {
                continue;
            }
            self.open.fetch_add(1, SeqCst);
            let shared = self.clone();
            // Each on its own, so that a silent one keeps nobody waiting.
            let started = std::thread::Builder::new().spawn(move || {
                shared.answer(stream);
                shared.open.fetch_sub(1, SeqCst);
            });
            if started.is_err() {
                self.open.fetch_sub(1, SeqCst);
            }
        }
    }
    fn answer(&self, mut stream: TcpStream) {
        let code = request_line(&mut stream).and_then(|line| code(&line, &self.state));
        let Some(code) = code else {
            return nothing(&mut stream, "404 Not Found");
        };
        let found = self.found.lock().ok().and_then(|mut f| f.take());
        match (found, self.over.swap(true, SeqCst)) {
            (Some(found), false) => found(Arrived { code, stream }),
            // Pressed twice. The browser stays on the page where it is.
            _ => nothing(&mut stream, "204 No Content"),
        }
    }
}
fn nothing(stream: &mut TcpStream, status: &str) {
    let _ = write!(stream, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n");
}
fn request_line(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    let until = Instant::now() + PATIENCE;
    let (mut head, mut part) = (vec![], [0; 2048]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = until.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let n = stream.read(&mut part).ok().filter(|n| *n > 0)?;
        head.extend_from_slice(&part[..n]);
        if head.len() > HEAD {
            return None;
        }
    }
    let end = head.iter().position(|b| *b == b'\r')?;
    String::from_utf8(head[..end].to_vec()).ok()
}
/// The code, if this is our path with the right state and nothing else.
fn code(line: &str, state: &str) -> Option<String> {
    let query = line
        .strip_prefix("GET ")?
        .strip_suffix(" HTTP/1.1")?
        .strip_prefix(PATH)?
        .strip_prefix("?code=")?;
    let (code, given) = query.split_once("&state=")?;
    let same = given.len() == state.len()
        && given
            .bytes()
            .zip(state.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b))
            == 0;
    (same && opaque(code)).then(|| code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const STATE: &str = "abcdefghijklmnopqrstuvwxyz0123456789-_";
    const CODE: &str = "0123456789abcdefghijklmnopqrstuvwxyz";

    fn call(port: &Loopback, text: &str) -> String {
        let host = port.address.strip_prefix("http://").unwrap();
        let mut stream = TcpStream::connect(host.strip_suffix(PATH).unwrap()).unwrap();
        stream.write_all(text.as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        reply
    }

    #[test]
    fn only_this_computer_is_a_way_back() {
        for good in ["http://127.0.0.1:4000/zack", "http://[::1]:65535/zack"] {
            assert!(allowed(good), "{good}");
        }
        for bad in [
            "http://localhost:4000/zack",
            "https://127.0.0.1:4000/zack",
            "http://127.0.0.1/zack",
            "http://127.0.0.1:0/zack",
            "http://127.0.0.1:04000/zack",
            "http://127.0.0.2:4000/zack",
            "http://0.0.0.0:4000/zack",
            "http://[::ffff:127.0.0.1]:4000/zack",
            "http://127.0.0.1:4000/",
            "http://127.0.0.1:4000/zack/",
            "http://127.0.0.1:4000/login?next=/zack",
            "http://127.0.0.1:4000@evil.example/zack",
            "http://evil.example:4000/zack",
            "zack://127.0.0.1:4000/zack",
            "",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    /// Another program here finds the port. It neither ends the waiting nor gets anything.
    #[test]
    fn only_the_right_state_is_heard_and_only_once() {
        let (tell, heard) = mpsc::channel();
        let port = Loopback::open(STATE.into(), move |a| tell.send(a).unwrap()).unwrap();
        assert!(allowed(port.fields()[0].1));
        // A connection that says nothing, as browsers open them, keeps nobody waiting.
        let host = port.fields()[0].1.to_owned();
        let host = host.strip_prefix("http://").unwrap();
        let silent = TcpStream::connect(host.strip_suffix(PATH).unwrap()).unwrap();
        let wrong = "x".repeat(STATE.len());
        for line in [
            format!("GET /zack?code={CODE}&state={wrong} HTTP/1.1"),
            format!("GET /zack?code={CODE}&state= HTTP/1.1"),
            format!("GET /zack?code={CODE} HTTP/1.1"),
            format!("GET /zack?state={STATE}&code={CODE} HTTP/1.1"),
            format!("GET /zack?code=short&state={STATE} HTTP/1.1"),
            format!("GET /zack?code={CODE}&state={STATE}&more=1 HTTP/1.1"),
            format!("POST /zack?code={CODE}&state={STATE} HTTP/1.1"),
            format!("GET /other?code={CODE}&state={STATE} HTTP/1.1"),
            "GET / HTTP/1.1".into(),
            "nonsense".into(),
        ] {
            let reply = call(&port, &format!("{line}\r\nHost: x\r\n\r\n"));
            assert!(reply.starts_with("HTTP/1.1 404"), "{line}: {reply}");
            assert!(
                !reply.contains(STATE) && heard.try_recv().is_err(),
                "{line}"
            );
        }
        let good = format!("GET /zack?code={CODE}&state={STATE} HTTP/1.1\r\nHost: x\r\n\r\n");
        std::thread::scope(|s| {
            let browser = s.spawn(|| call(&port, &good));
            let arrived = heard.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(arrived.code, CODE);
            arrived.go("https://zack.example/connect/1");
            let reply = browser.join().unwrap();
            assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
            assert!(reply.contains("Location: https://zack.example/connect/1\r\n"));
        });
        drop(silent);
        closed(host.strip_suffix(PATH).unwrap());
    }

    /// The second of two presses finds the first one already heard.
    #[test]
    fn a_second_press_gets_an_answer() {
        let shared = Shared {
            state: STATE.into(),
            over: Arc::new(AtomicBool::new(true)),
            open: AtomicUsize::new(0),
            found: std::sync::Mutex::new(None),
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut browser = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        write!(
            browser,
            "GET /zack?code={CODE}&state={STATE} HTTP/1.1\r\nHost: x\r\n\r\n"
        )
        .unwrap();
        shared.answer(listener.accept().unwrap().0);
        let mut reply = String::new();
        browser.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 204"), "{reply}");
    }

    fn closed(host: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        while TcpStream::connect(host).is_ok() {
            assert!(Instant::now() < until, "the port stays open");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_port_closes_with_the_request() {
        let port = Loopback::open(STATE.into(), |_| {}).unwrap();
        let host = port.address.clone();
        let host = host.strip_prefix("http://").unwrap();
        drop(port);
        closed(host.strip_suffix(PATH).unwrap());
    }
}
