//! Reads a network stream ahead on its own thread, so a slow or stalled
//! connection is heard only when the bytes read ahead run out.

use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

const CHUNK: usize = 16 * 1024;

/// What a stream's connection is up to, for the player to show while
/// there is something to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connecting,
    /// Playing waits while this percent of the prebuffer is gathered.
    Buffering(u8),
    /// The connection broke, or the server ended a stream with no end,
    /// and what was read ahead has played.
    Lost,
}

/// One stream's [`Link`], written by the threads that open and read it.
#[derive(Debug)]
pub struct LinkState(AtomicU8);

const NOTHING: u8 = u8::MAX;
const CONNECTING: u8 = 200;
const LOST: u8 = 201;

impl Default for LinkState {
    fn default() -> LinkState {
        LinkState(AtomicU8::new(NOTHING))
    }
}

impl LinkState {
    pub fn get(&self) -> Option<Link> {
        match self.0.load(Ordering::Relaxed) {
            CONNECTING => Some(Link::Connecting),
            LOST => Some(Link::Lost),
            NOTHING => None,
            pct => Some(Link::Buffering(pct)),
        }
    }

    pub(crate) fn set(&self, link: Option<Link>) {
        let code = match link {
            None => NOTHING,
            Some(Link::Connecting) => CONNECTING,
            Some(Link::Lost) => LOST,
            Some(Link::Buffering(pct)) => pct.min(99),
        };
        self.0.store(code, Ordering::Relaxed);
    }
}

/// How the stream ended, as the reader thread saw it.
enum End {
    Eof,
    Failed(io::ErrorKind, String),
}

struct Fill {
    bytes: VecDeque<u8>,
    end: Option<End>,
    /// The listener has gone: the reader thread stops.
    closed: bool,
}

struct Shared {
    fill: Mutex<Fill>,
    changed: Condvar,
}

/// The listening end. A read waits for `prebuffer` bytes at the start and
/// again whenever the stream ran dry, then plays from what was gathered.
pub struct Prefetch {
    shared: Arc<Shared>,
    prebuffer: usize,
    filling: bool,
    link: Arc<LinkState>,
    /// A stream with no end: the server ending it is a lost connection.
    endless: bool,
}

impl Prefetch {
    /// Starts reading `inner` ahead, keeping at most `capacity` bytes;
    /// the gathering of the prebuffer and a lost connection go to `link`.
    pub fn spawn<R: Read + Send + 'static>(inner: R, capacity: usize, prebuffer: usize, link: Arc<LinkState>, endless: bool) -> Prefetch {
        let shared = Arc::new(Shared {
            fill: Mutex::new(Fill { bytes: VecDeque::with_capacity(capacity), end: None, closed: false }),
            changed: Condvar::new(),
        });
        let behind = shared.clone();
        std::thread::Builder::new()
            .name("stream-prefetch".into())
            .spawn(move || read_ahead(inner, &behind, capacity.max(1)))
            .expect("spawn stream prefetch thread");
        Prefetch { shared, prebuffer: prebuffer.min(capacity).max(1), filling: true, link, endless }
    }
}

fn read_ahead(mut inner: impl Read, shared: &Shared, capacity: usize) {
    let mut chunk = vec![0u8; CHUNK];
    loop {
        {
            let mut fill = shared.fill.lock();
            while fill.bytes.len() >= capacity && !fill.closed {
                shared.changed.wait(&mut fill);
            }
            if fill.closed {
                return;
            }
        }
        let room = capacity - shared.fill.lock().bytes.len();
        let result = inner.read(&mut chunk[..room.min(CHUNK)]);
        let mut fill = shared.fill.lock();
        match result {
            Ok(0) => fill.end = Some(End::Eof),
            Ok(n) => fill.bytes.extend(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => fill.end = Some(End::Failed(e.kind(), e.to_string())),
        }
        shared.changed.notify_all();
        if fill.end.is_some() || fill.closed {
            return;
        }
    }
}

impl Read for Prefetch {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut fill = self.shared.fill.lock();
        if fill.bytes.is_empty() && fill.end.is_none() && !self.filling {
            log::info!("stream ran dry; buffering");
            self.filling = true;
        }
        let want = if self.filling { self.prebuffer } else { 1 };
        while fill.bytes.len() < want && fill.end.is_none() {
            self.link.set(Some(Link::Buffering((fill.bytes.len() * 100 / want) as u8)));
            self.shared.changed.wait(&mut fill);
        }
        if self.filling {
            self.link.set(None);
        }
        self.filling = false;
        if fill.bytes.is_empty() {
            if matches!(fill.end, Some(End::Failed(..))) || self.endless {
                self.link.set(Some(Link::Lost));
            }
            return match &fill.end {
                Some(End::Failed(kind, message)) => Err(io::Error::new(*kind, message.clone())),
                _ => Ok(0),
            };
        }
        let n = buf.len().min(fill.bytes.len());
        for (slot, byte) in buf.iter_mut().zip(fill.bytes.drain(..n)) {
            *slot = byte;
        }
        self.shared.changed.notify_all();
        Ok(n)
    }
}

impl Drop for Prefetch {
    fn drop(&mut self) {
        self.shared.fill.lock().closed = true;
        self.shared.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A connection whose pieces arrive when the test sends them.
    struct Wire(mpsc::Receiver<io::Result<Vec<u8>>>);

    impl Read for Wire {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.recv() {
                Ok(Ok(piece)) => {
                    buf[..piece.len()].copy_from_slice(&piece);
                    Ok(piece.len())
                }
                Ok(Err(e)) => Err(e),
                Err(_) => Ok(0),
            }
        }
    }

    fn wire(capacity: usize, prebuffer: usize) -> (mpsc::Sender<io::Result<Vec<u8>>>, Prefetch) {
        let (tx, rx) = mpsc::channel();
        (tx, Prefetch::spawn(Wire(rx), capacity, prebuffer, Arc::default(), false))
    }

    /// Reads on another thread; the answer comes back on the channel.
    fn read_later(mut p: Prefetch, len: usize) -> mpsc::Receiver<(Prefetch, Vec<u8>)> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; len];
            let n = p.read(&mut buf).unwrap();
            buf.truncate(n);
            let _ = tx.send((p, buf));
        });
        rx
    }

    const SOON: Duration = Duration::from_millis(200);

    #[test]
    fn passes_the_whole_stream_in_order() {
        let (tx, mut p) = wire(64, 4);
        for piece in [b"ab".to_vec(), b"cdef".to_vec(), b"g".to_vec()] {
            tx.send(Ok(piece)).unwrap();
        }
        drop(tx);
        let mut out = Vec::new();
        p.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcdefg");
    }

    #[test]
    fn playing_starts_only_once_the_prebuffer_is_gathered() {
        let (tx, p) = wire(64, 4);
        tx.send(Ok(b"ab".to_vec())).unwrap();
        let answer = read_later(p, 16);
        assert!(answer.recv_timeout(SOON).is_err(), "played before the prebuffer was full");
        tx.send(Ok(b"cd".to_vec())).unwrap();
        assert_eq!(answer.recv_timeout(SOON * 5).unwrap().1, b"abcd");
    }

    #[test]
    fn a_stream_that_ran_dry_gathers_the_prebuffer_again() {
        let (tx, mut p) = wire(64, 4);
        tx.send(Ok(b"abcd".to_vec())).unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(p.read(&mut buf).unwrap(), 4);
        let answer = read_later(p, 16);
        std::thread::sleep(SOON);
        tx.send(Ok(b"e".to_vec())).unwrap();
        assert!(answer.recv_timeout(SOON).is_err(), "played a single byte after running dry");
        tx.send(Ok(b"fgh".to_vec())).unwrap();
        assert_eq!(answer.recv_timeout(SOON * 5).unwrap().1, b"efgh");
    }

    #[test]
    fn the_rest_plays_before_a_broken_connection_is_reported() {
        let (tx, mut p) = wire(64, 4);
        tx.send(Ok(b"ab".to_vec())).unwrap();
        tx.send(Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out"))).unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(p.read(&mut buf).unwrap(), 2);
        assert_eq!(p.read(&mut buf).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn reading_ahead_stops_at_the_capacity() {
        let (tx, p) = wire(4, 4);
        for _ in 0..3 {
            tx.send(Ok(b"ab".to_vec())).unwrap();
        }
        std::thread::sleep(SOON);
        assert_eq!(p.shared.fill.lock().bytes.len(), 4);
    }

    /// A prefetch whose link the test watches.
    fn watched(endless: bool) -> (mpsc::Sender<io::Result<Vec<u8>>>, Prefetch, Arc<LinkState>) {
        let (tx, rx) = mpsc::channel();
        let link = Arc::new(LinkState::default());
        (tx, Prefetch::spawn(Wire(rx), 64, 4, link.clone(), endless), link)
    }

    #[test]
    fn tells_how_much_of_the_prebuffer_is_gathered_while_playing_waits() {
        let (tx, p, link) = watched(true);
        assert_eq!(link.get(), None);
        tx.send(Ok(b"a".to_vec())).unwrap();
        let answer = read_later(p, 16);
        std::thread::sleep(SOON);
        assert_eq!(link.get(), Some(Link::Buffering(25)));
        tx.send(Ok(b"bcd".to_vec())).unwrap();
        answer.recv_timeout(SOON * 5).unwrap();
        assert_eq!(link.get(), None);
    }

    #[test]
    fn a_broken_connection_is_lost_once_the_rest_has_played() {
        let (tx, mut p, link) = watched(false);
        tx.send(Ok(b"ab".to_vec())).unwrap();
        tx.send(Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out"))).unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(p.read(&mut buf).unwrap(), 2);
        assert_eq!(link.get(), None);
        assert!(p.read(&mut buf).is_err());
        assert_eq!(link.get(), Some(Link::Lost));
    }

    #[test]
    fn the_end_of_a_stream_with_no_end_is_a_lost_connection() {
        for (endless, after) in [(true, Some(Link::Lost)), (false, None)] {
            let (tx, mut p, link) = watched(endless);
            tx.send(Ok(b"abcd".to_vec())).unwrap();
            drop(tx);
            p.read_to_end(&mut Vec::new()).unwrap();
            assert_eq!(link.get(), after, "endless: {endless}");
        }
    }
}
