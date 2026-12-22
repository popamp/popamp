//! `popamp_stream_*`: a broadcast plug-in keeps connections to the servers
//! the user allowed and speaks their protocol over them. The core makes
//! the TCP or TLS connection, through the user's proxy (with CONNECT) if
//! there is one; each connection has a thread, so the plug-in never waits:
//! a connection comes up in the background, writes are kept up to
//! [`OUT_MAX`] and what the server sends waits to be read. Opening and
//! closing go in the journal; the data does not.

use crate::journal::Journal;
use crate::net::{public_addresses, refuse_local, NetEntry};
use popamp_plugin_api::{Opened, Received, Sent, StreamOpen};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The most bytes waiting to be sent: about 2 s at 384 kbps.
pub const OUT_MAX: usize = 96 * 1024;
/// The most bytes a read gives, and the most kept for it.
pub const IN_MAX: usize = 64 * 1024;
/// How long a connection may take to come up, and a write to go out.
const CONNECT_TIME: Duration = Duration::from_secs(10);
const WRITE_TIME: Duration = Duration::from_secs(10);
/// How long the thread listens for the server between writes.
const LISTEN: Duration = Duration::from_millis(20);
/// Connections a plug-in may have open at once.
const MOST_OPEN: usize = 4;

/// The connections of one plug-in.
pub struct Streams {
    allowed: Vec<NetEntry>,
    proxy: String,
    journal: Arc<Journal>,
    open: Mutex<HashMap<u32, Arc<Conn>>>,
    next: AtomicU32,
}

impl std::fmt::Debug for Streams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Streams({:?})", self.allowed)
    }
}

/// `host:port`, the host lowercase; `None` if it is not one.
pub fn server_of(address: &str) -> Option<(String, u16)> {
    let (host, port) = address.trim().rsplit_once(':')?;
    let port = port.parse().ok().filter(|p| *p > 0)?;
    let host = host.to_ascii_lowercase();
    let plain = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    plain.then_some((host, port))
}

impl Streams {
    /// `servers` are the user's, written like `net`.
    pub fn new(servers: &[String], proxy: &str, journal: Arc<Journal>) -> Streams {
        let allowed = servers.iter().filter_map(|s| NetEntry::parse(s).ok()).collect();
        let proxy = proxy.trim().trim_start_matches("http://").trim_end_matches('/').to_string();
        Streams { allowed, proxy, journal, open: Mutex::new(HashMap::new()), next: AtomicU32::new(1) }
    }

    pub fn open(&self, req: &StreamOpen) -> Opened {
        match self.allow(&req.address) {
            Ok(local) => self.connect(req, local),
            Err(error) => {
                self.journal.record("stream", &req.address, &format!("refused, {error}"));
                Opened { error: Some(error), handle: 0 }
            }
        }
    }

    /// Whether the server is in the user's network, if it is allowed at all.
    fn allow(&self, address: &str) -> Result<bool, String> {
        let (host, port) = server_of(address).ok_or_else(|| format!("{address:?} is not host:port"))?;
        let entry = self.allowed.iter().find(|e| e.takes_server(&host, port)).ok_or_else(|| format!("{host}:{port} is not allowed"))?;
        if self.open.lock().unwrap_or_else(|e| e.into_inner()).len() >= MOST_OPEN {
            return Err(format!("{MOST_OPEN} connections are open already"));
        }
        Ok(entry.is_local())
    }

    fn connect(&self, req: &StreamOpen, local: bool) -> Opened {
        let handle = self.next.fetch_add(1, Ordering::Relaxed);
        let conn = Arc::new(Conn::default());
        self.open.lock().unwrap_or_else(|e| e.into_inner()).insert(handle, conn.clone());
        let (address, tls, proxy, journal) = (req.address.trim().to_ascii_lowercase(), req.tls, self.proxy.clone(), self.journal.clone());
        journal.record("stream", &address, if tls { "opening, TLS" } else { "opening" });
        let spawned = std::thread::Builder::new().name("popamp-stream".into()).spawn(move || {
            let why = match dial(&address, tls, &proxy, local) {
                Ok(link) => conn.serve(link),
                Err(e) => e,
            };
            journal.record("stream", &address, &format!("closed, {why}"));
            conn.fail(why);
        });
        match spawned {
            Ok(_) => Opened { error: None, handle },
            Err(e) => Opened { error: Some(e.to_string()), handle: 0 },
        }
    }

    fn conn(&self, handle: u32) -> Option<Arc<Conn>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).get(&handle).cloned()
    }

    /// Takes what fits of `data` to send.
    pub fn write(&self, handle: u32, data: &[u8]) -> Sent {
        match self.conn(handle) {
            Some(c) => c.take(data),
            None => Sent { error: Some(format!("no connection {handle}")), taken: 0 },
        }
    }

    /// What the server sent since the last read.
    pub fn read(&self, handle: u32) -> Received {
        match self.conn(handle) {
            Some(c) => c.give(),
            None => Received { error: Some(format!("no connection {handle}")), data: Vec::new() },
        }
    }

    pub fn close(&self, handle: u32) {
        if let Some(c) = self.open.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle) {
            c.close();
        }
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        for c in self.open.lock().unwrap_or_else(|e| e.into_inner()).values() {
            c.close();
        }
    }
}

/// One connection, shared by the plug-in's calls and its thread.
#[derive(Default)]
struct Conn {
    state: Mutex<Pipes>,
    wake: Condvar,
    closing: AtomicBool,
}

#[derive(Default)]
struct Pipes {
    out: VecDeque<u8>,
    inbox: Vec<u8>,
    /// Why the connection is gone.
    error: Option<String>,
}

trait Link: Read + Write + Send {}
impl<T: Read + Write + Send> Link for T {}

impl Conn {
    fn pipes(&self) -> std::sync::MutexGuard<'_, Pipes> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn take(&self, data: &[u8]) -> Sent {
        let mut p = self.pipes();
        if let Some(e) = &p.error {
            return Sent { error: Some(e.clone()), taken: 0 };
        }
        let n = data.len().min(OUT_MAX - p.out.len());
        p.out.extend(&data[..n]);
        drop(p);
        self.wake.notify_one();
        Sent { error: None, taken: n as u32 }
    }

    fn give(&self) -> Received {
        let mut p = self.pipes();
        Received { error: p.error.clone(), data: std::mem::take(&mut p.inbox) }
    }

    fn fail(&self, why: String) {
        self.pipes().error.get_or_insert(why);
    }

    fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }

    /// Sends what is kept and keeps what comes, until closed or broken;
    /// says why it ended.
    fn serve(&self, mut link: Box<dyn Link>) -> String {
        let mut buf = vec![0; 16 * 1024];
        loop {
            if self.closing.load(Ordering::Relaxed) {
                return "by the plug-in".into();
            }
            let out: Vec<u8> = {
                let mut p = self.pipes();
                let n = p.out.len().min(buf.len());
                p.out.drain(..n).collect()
            };
            if let Err(e) = link.write_all(&out).and_then(|()| link.flush()) {
                return e.to_string();
            }
            match link.read(&mut buf) {
                Ok(0) => return "the server closed it".into(),
                Ok(n) => {
                    let mut p = self.pipes();
                    let room = IN_MAX.saturating_sub(p.inbox.len());
                    p.inbox.extend_from_slice(&buf[..n.min(room)]);
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) => return e.to_string(),
            }
        }
    }
}

/// The connection to `address`, through `proxy` if there is one, in TLS
/// if asked; a server in the user's network only if the user named it.
fn dial(address: &str, tls: bool, proxy: &str, local: bool) -> Result<Box<dyn Link>, String> {
    let (host, port) = server_of(address).ok_or("not host:port")?;
    let tcp = match proxy {
        "" => tcp_to(&host, port, local)?,
        proxy => through(proxy, &host, port, local)?,
    };
    let timed = tcp.set_read_timeout(Some(LISTEN)).and_then(|()| tcp.set_write_timeout(Some(WRITE_TIME)));
    timed.map_err(|e| e.to_string())?;
    match tls {
        false => Ok(Box::new(tcp)),
        true => secure(tcp, &host),
    }
}

fn tcp_to(host: &str, port: u16, local: bool) -> Result<TcpStream, String> {
    let netloc = format!("{host}:{port}");
    let addresses: Vec<SocketAddr> = match local {
        true => netloc.to_socket_addrs().map_err(|e| e.to_string())?.collect(),
        false => public_addresses(&netloc).map_err(|e| e.to_string())?,
    };
    let mut last = format!("{netloc} has no address");
    for a in addresses {
        match TcpStream::connect_timeout(&a, CONNECT_TIME) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

/// A tunnel through an HTTP proxy, `[user:pass@]host:port`.
fn through(proxy: &str, host: &str, port: u16, local: bool) -> Result<TcpStream, String> {
    if !local {
        refuse_local(host)?;
    }
    let (login, at) = proxy.rsplit_once('@').map_or((None, proxy), |(login, at)| (Some(login), at));
    let (proxy_host, proxy_port) = server_of(at).ok_or_else(|| format!("bad proxy {at:?}"))?;
    let mut tcp = tcp_to(&proxy_host, proxy_port, true)?;
    let asked = tcp.set_read_timeout(Some(CONNECT_TIME)).and_then(|()| tcp.write_all(connect_request(host, port, login).as_bytes()));
    asked.map_err(|e| e.to_string())?;
    let head = answer_head(&mut tcp)?;
    match head.split_whitespace().nth(1) {
        Some("200") => Ok(tcp),
        _ => Err(format!("the proxy refused: {}", head.lines().next().unwrap_or(""))),
    }
}

/// What asks a proxy for a tunnel to `host:port`, with the user's login.
fn connect_request(host: &str, port: u16, login: Option<&str>) -> String {
    use base64::Engine;
    let auth = login.map(|l| format!("Proxy-Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(l)));
    format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n{}\r\n", auth.unwrap_or_default())
}

/// The proxy's answer up to its blank line, read a byte at a time so
/// nothing of the server's comes with it.
fn answer_head(tcp: &mut TcpStream) -> Result<String, String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        match tcp.read(&mut byte) {
            Ok(1) if head.len() < 8192 => head.push(byte[0]),
            Ok(_) => return Err("the proxy gave no answer".into()),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

fn secure(tcp: TcpStream, host: &str) -> Result<Box<dyn Link>, String> {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let tls = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    Ok(Box::new(rustls::StreamOwned::new(tls, tcp)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    fn streams(servers: &[&str], proxy: &str) -> Streams {
        let servers: Vec<String> = servers.iter().map(|s| s.to_string()).collect();
        Streams::new(&servers, proxy, Arc::new(Journal::default()))
    }

    fn open(s: &Streams, address: &str) -> Opened {
        s.open(&StreamOpen { address: address.into(), tls: false })
    }

    /// Reads until `want` bytes came, or 5 s passed.
    fn read_all(s: &Streams, handle: u32, want: usize) -> Received {
        let until = Instant::now() + Duration::from_secs(5);
        let mut all = Received::default();
        while all.data.len() < want && all.error.is_none() && Instant::now() < until {
            let got = s.read(handle);
            all.data.extend(got.data);
            all.error = got.error;
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn a_server_is_host_and_port() {
        assert_eq!(server_of("Radio.Example:8000"), Some(("radio.example".into(), 8000)));
        for bad in ["radio.example", "radio.example:0", ":8000", "a b:1", "http://a:1", "a:99999"] {
            assert_eq!(server_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_server_the_user_allowed_is_opened() {
        let s = streams(&["radio.example:8000", "*.cast.example"], "");
        for refused in ["radio.example:8001", "other.example:8000", "cast.example:80", "radio.example"] {
            assert!(open(&s, refused).error.is_some(), "{refused}");
        }
        assert_eq!(s.allow("a.cast.example:9000"), Ok(false));
        assert!(streams(&[], "").allow("radio.example:8000").is_err());
    }

    #[test]
    fn what_is_written_reaches_the_server_and_its_answer_comes_back() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap().to_string();
        let t = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut got = [0; 5];
            c.read_exact(&mut got).unwrap();
            c.write_all(b"OK ").unwrap();
            c.write_all(&got).unwrap();
        });
        let s = streams(&[&address], "");
        let opened = open(&s, &address);
        assert_eq!(opened.error, None);
        assert_eq!(s.write(opened.handle, b"hello"), Sent { error: None, taken: 5 }, "kept while it comes up");
        let answer = read_all(&s, opened.handle, 8);
        assert_eq!(answer.data, b"OK hello");
        t.join().unwrap();
        let gone = read_all(&s, opened.handle, usize::MAX);
        assert_eq!(gone.error.as_deref(), Some("the server closed it"));
        assert!(s.write(opened.handle, b"x").error.is_some());
        s.close(opened.handle);
        assert!(s.read(opened.handle).error.unwrap().contains("no connection"));
    }

    #[test]
    fn a_write_takes_no_more_than_is_kept() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap().to_string();
        let s = streams(&[&address], "");
        let h = open(&s, &address).handle;
        // The server never reads; the first writes fill the socket, then what is kept.
        let mut taken = 0;
        for _ in 0..200 {
            taken += s.write(h, &[0; 64 * 1024]).taken as usize;
        }
        assert!(taken < 200 * 64 * 1024, "{taken}");
        drop(server);
    }

    #[test]
    fn through_a_proxy_the_server_is_asked_for_as_given() {
        // An address, not a name: looking a name up first (is it local?) could
        // outlast the wait on a busy machine.
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = proxy.local_addr().unwrap().to_string();
        let t = std::thread::spawn(move || {
            let (mut c, _) = proxy.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0];
            while !head.ends_with(b"\r\n\r\n") {
                c.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\nhi").unwrap();
            String::from_utf8(head).unwrap()
        });
        let s = streams(&["1.1.1.1:8000"], &format!("me:secret@{at}"));
        let h = open(&s, "1.1.1.1:8000").handle;
        assert_eq!(read_all(&s, h, 2).data, b"hi");
        let head = t.join().unwrap();
        assert!(head.starts_with("CONNECT 1.1.1.1:8000 HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("Proxy-Authorization: Basic bWU6c2VjcmV0\r\n"), "{head}");
    }
}
