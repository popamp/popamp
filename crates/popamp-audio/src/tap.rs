//! A copy of what the player plays, for a plug-in that sends it on: the
//! engine puts blocks in, another thread takes them out. The engine never
//! waits for that thread: past [`Tap::SECONDS`] queued, the oldest go.

use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

/// Interleaved stereo blocks with their rate, oldest first.
pub type Blocks = Vec<(u32, Vec<f32>)>;

#[derive(Default)]
pub struct Tap {
    queue: Mutex<Queue>,
    ready: Condvar,
}

#[derive(Default)]
struct Queue {
    blocks: VecDeque<(u32, Vec<f32>)>,
    /// How long the queued blocks play.
    seconds: f64,
    /// Blocks dropped because nobody took them in time.
    dropped: u64,
}

fn seconds_of(rate: u32, block: &[f32]) -> f64 {
    block.len() as f64 / 2.0 / rate.max(1) as f64
}

impl std::fmt::Debug for Tap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tap({:.2} s queued)", self.queue.lock().seconds)
    }
}

impl Tap {
    /// The most sound queued.
    pub const SECONDS: f64 = 2.0;

    pub fn new() -> Arc<Tap> {
        Arc::new(Tap::default())
    }

    /// Queues a copy of `block`, played at `rate`.
    pub fn push(&self, rate: u32, block: &[f32]) {
        let mut q = self.queue.lock();
        q.seconds += seconds_of(rate, block);
        q.blocks.push_back((rate, block.to_vec()));
        while q.seconds > Self::SECONDS && q.blocks.len() > 1 {
            let (rate, old) = q.blocks.pop_front().expect("more than one");
            q.seconds -= seconds_of(rate, &old);
            q.dropped += 1;
        }
        drop(q);
        self.ready.notify_one();
    }

    /// All that is queued; when nothing is, waits up to `wait` for some.
    pub fn take(&self, wait: Duration) -> Blocks {
        let mut q = self.queue.lock();
        if q.blocks.is_empty() && !wait.is_zero() {
            self.ready.wait_for(&mut q, wait);
        }
        q.seconds = 0.0;
        q.blocks.drain(..).collect()
    }

    /// How many blocks were dropped so far.
    pub fn dropped(&self) -> u64 {
        self.queue.lock().dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_come_out_in_order_and_the_oldest_go_past_two_seconds() {
        let tap = Tap::new();
        let second = vec![0.0; 2 * 1000];
        for _ in 0..2 {
            tap.push(1000, &second);
        }
        tap.push(1000, &[1.0; 2]);
        let blocks = tap.take(Duration::ZERO);
        assert_eq!((blocks.len(), tap.dropped()), (2, 1), "one second was dropped for the newest block");
        assert_eq!(blocks[1], (1000, vec![1.0, 1.0]));
        assert!(tap.take(Duration::ZERO).is_empty());
    }

    #[test]
    fn take_waits_for_a_block_only_as_long_as_it_is_told() {
        let tap = Tap::new();
        let started = std::time::Instant::now();
        assert!(tap.take(Duration::from_millis(30)).is_empty());
        assert!(started.elapsed() >= Duration::from_millis(30));
        let pusher = tap.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            pusher.push(8000, &[0.5; 4]);
        });
        assert_eq!(tap.take(Duration::from_secs(5)), [(8000, vec![0.5; 4])]);
        t.join().unwrap();
    }
}
