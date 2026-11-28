//! Reads a network stream ahead on its own thread, so a slow or stalled
//! connection is heard only when the bytes read ahead run out.

use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::Arc;

const CHUNK: usize = 16 * 1024;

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
}

impl Prefetch {
    /// Starts reading `inner` ahead, keeping at most `capacity` bytes.
    pub fn spawn<R: Read + Send + 'static>(inner: R, capacity: usize, prebuffer: usize) -> Prefetch {
        let shared = Arc::new(Shared {
            fill: Mutex::new(Fill { bytes: VecDeque::with_capacity(capacity), end: None, closed: false }),
            changed: Condvar::new(),
        });
        let behind = shared.clone();
        std::thread::Builder::new()
            .name("stream-prefetch".into())
            .spawn(move || read_ahead(inner, &behind, capacity.max(1)))
            .expect("spawn stream prefetch thread");
        Prefetch { shared, prebuffer: prebuffer.min(capacity).max(1), filling: true }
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
            self.shared.changed.wait(&mut fill);
        }
        self.filling = false;
        if fill.bytes.is_empty() {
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
        (tx, Prefetch::spawn(Wire(rx), capacity, prebuffer))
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
}
