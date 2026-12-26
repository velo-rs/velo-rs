//! Messages from one task to another, with the names and the behaviour of `std::sync::mpsc`.
//!
//! The queue in the standard library has no lock: where it meets a message that another task is just putting down, it
//! "yields" until that is done. That needs a system that gives everyone a turn. FreeRTOS gives the processor to whoever is
//! most important, always: if that one yields in a circle, the less important one it waits for may never come to finish
//! its message, and the unit stands still. This one has a lock, which passes the importance of whoever waits on to whoever
//! holds it, and whoever waits sleeps.
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use std::sync::mpsc::{RecvError, RecvTimeoutError, SendError, TryRecvError, TrySendError};

struct State<T> {
    items: VecDeque<T>,
    senders: usize,
    heard: bool,
}
struct Post<T> {
    state: Mutex<State<T>>,
    /// How many may wait before a sender has to.
    room: usize,
    came: Condvar,
    went: Condvar,
}
impl<T> Post<T> {
    /// Nothing in here can panic half way, so a poisoned lock is as good as any.
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Sender<T>(Arc<Post<T>>);
pub type SyncSender<T> = Sender<T>;
pub struct Receiver<T>(Arc<Post<T>>);

/// Any number of messages may wait.
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    sync_channel(usize::MAX)
}
/// At most `room` messages wait, and at least one can.
pub fn sync_channel<T>(room: usize) -> (SyncSender<T>, Receiver<T>) {
    let p = Arc::new(Post { state: Mutex::new(State { items: VecDeque::new(), senders: 1, heard: true }), room: room.max(1), came: Condvar::new(), went: Condvar::new() });
    (Sender(p.clone()), Receiver(p))
}

impl<T> Sender<T> {
    /// Waits for room if there is a limit. Gives the message back if nobody will ever take it.
    pub fn send(&self, t: T) -> Result<(), SendError<T>> {
        let mut s = self.0.lock();
        while s.heard && s.items.len() >= self.0.room {
            s = self.0.went.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        if !s.heard {
            return Err(SendError(t));
        }
        s.items.push_back(t);
        drop(s);
        self.0.came.notify_one();
        Ok(())
    }
    pub fn try_send(&self, t: T) -> Result<(), TrySendError<T>> {
        let mut s = self.0.lock();
        if !s.heard {
            return Err(TrySendError::Disconnected(t));
        }
        if s.items.len() >= self.0.room {
            return Err(TrySendError::Full(t));
        }
        s.items.push_back(t);
        drop(s);
        self.0.came.notify_one();
        Ok(())
    }
}
impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        self.0.lock().senders += 1;
        Sender(self.0.clone())
    }
}
impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.senders -= 1;
        let last = s.senders == 0;
        drop(s);
        if last {
            self.0.came.notify_all();
        }
    }
}

impl<T> Receiver<T> {
    /// The next message; without one, whether there can still be any.
    fn take(&self, s: &mut State<T>) -> Result<T, TryRecvError> {
        match s.items.pop_front() {
            Some(t) => {
                if self.0.room != usize::MAX {
                    self.0.went.notify_one();
                }
                Ok(t)
            }
            None if s.senders == 0 => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }
    pub fn try_recv(&self) -> Result<T, TryRecvError> {
        self.take(&mut self.0.lock())
    }
    pub fn recv(&self) -> Result<T, RecvError> {
        let mut s = self.0.lock();
        loop {
            match self.take(&mut s) {
                Ok(t) => return Ok(t),
                Err(TryRecvError::Disconnected) => return Err(RecvError),
                Err(TryRecvError::Empty) => s = self.0.came.wait(s).unwrap_or_else(PoisonError::into_inner),
            }
        }
    }
    pub fn recv_timeout(&self, d: Duration) -> Result<T, RecvTimeoutError> {
        let end = Instant::now() + d;
        let mut s = self.0.lock();
        loop {
            match self.take(&mut s) {
                Ok(t) => return Ok(t),
                Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                Err(TryRecvError::Empty) => {}
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(RecvTimeoutError::Timeout);
            }
            s = self.0.came.wait_timeout(s, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
    /// Message after message, until there can be no more.
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        std::iter::from_fn(|| self.recv().ok())
    }
}
impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.heard = false;
        // What nobody will read may hold on to something. It goes when the lock is free again.
        let rest = std::mem::take(&mut s.items);
        drop(s);
        self.0.went.notify_all();
        drop(rest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn everything_arrives_once_and_in_order() {
        for room in [1, 3, usize::MAX] {
            let (tx, rx) = sync_channel(room);
            thread::scope(|s| {
                for who in 0..6u32 {
                    let tx = tx.clone();
                    s.spawn(move || (0..20_000u32).for_each(|i| tx.send((who, i)).unwrap()));
                }
                drop(tx);
                let mut next = [0; 6];
                for (n, (who, i)) in rx.iter().enumerate() {
                    assert_eq!(next[who as usize], i);
                    next[who as usize] += 1;
                    if n % 1000 == 0 {
                        assert!(!matches!(rx.recv_timeout(Duration::ZERO).map(|(w, i)| (next[w as usize] == i, next[w as usize] += 1).0), Ok(false)));
                    }
                }
                assert_eq!(next, [20_000; 6]);
            });
        }
    }

    #[test]
    fn nobody_waits_for_someone_who_has_gone() {
        let (tx, rx) = channel::<u8>();
        let t = Instant::now();
        assert_eq!(rx.recv_timeout(Duration::from_millis(30)), Err(RecvTimeoutError::Timeout));
        assert!(t.elapsed() >= Duration::from_millis(30));
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
        let last = tx.clone();
        drop(tx);
        thread::scope(|s| {
            let waits = s.spawn(|| rx.recv());
            thread::sleep(Duration::from_millis(20));
            last.send(7).unwrap();
            drop(last);
            assert_eq!(waits.join().unwrap(), Ok(7));
        });
        assert_eq!((rx.recv(), rx.try_recv()), (Err(RecvError), Err(TryRecvError::Disconnected)));
        // A sender that waits for room hears that nobody will make any, and what was never read is given back.
        let held = Arc::new(());
        let (tx, rx) = sync_channel(1);
        tx.send(held.clone()).unwrap();
        assert!(matches!(tx.try_send(held.clone()), Err(TrySendError::Full(_))));
        thread::scope(|s| {
            let waits = s.spawn(|| tx.send(held.clone()).is_err());
            thread::sleep(Duration::from_millis(20));
            drop(rx);
            assert!(waits.join().unwrap());
        });
        assert_eq!(Arc::strong_count(&held), 1);
        assert!(matches!(tx.try_send(held.clone()), Err(TrySendError::Disconnected(_))));
    }
}
