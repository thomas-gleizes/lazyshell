//! File bornée entre la lecture d'un PTY et un lecteur de sa sortie. L'envoi n'attend
//! jamais : un lecteur trop lent perd de la sortie, le processus n'est pas freiné et la
//! mémoire reste plafonnée.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Les petits morceaux sont regroupés jusqu'à cette taille : une trame par bloc, et un
/// surcoût mémoire négligeable même quand la sortie arrive ligne par ligne.
const BLOCK: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Item {
    Data(Vec<u8>),
    /// Octets perdus à cet endroit du flux, la file étant pleine.
    Skipped(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecvError {
    Timeout,
    /// L'émetteur est parti et la file est vide.
    Closed,
}

#[derive(Default)]
struct Queue {
    items: VecDeque<Item>,
    /// Octets de sortie en attente.
    bytes: usize,
    /// Plus rien ne viendra.
    closed: bool,
    /// Le lecteur est parti.
    abandoned: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    capacity: usize,
}

pub struct Sender(Arc<Shared>);

pub struct Receiver(Arc<Shared>);

/// File gardant au plus `capacity` octets de sortie en attente.
pub fn channel(capacity: usize) -> (Sender, Receiver) {
    let shared = Arc::new(Shared {
        queue: Mutex::default(),
        ready: Condvar::new(),
        capacity,
    });
    (Sender(Arc::clone(&shared)), Receiver(shared))
}

impl Sender {
    /// Met `chunk` en file, ou le compte comme perdu s'il n'y a plus de place.
    /// `false` si le lecteur est parti.
    pub fn send(&self, chunk: &[u8]) -> bool {
        let mut queue = self.0.queue.lock().unwrap();
        if queue.abandoned {
            return false;
        }
        if queue.bytes + chunk.len() > self.0.capacity {
            let lost = chunk.len() as u64;
            match queue.items.back_mut() {
                Some(Item::Skipped(total)) => *total += lost,
                _ => queue.items.push_back(Item::Skipped(lost)),
            }
        } else {
            queue.bytes += chunk.len();
            match queue.items.back_mut() {
                Some(Item::Data(block)) if block.len() + chunk.len() <= BLOCK => {
                    // Réservation exacte : la mémoire prise reste celle que `bytes` compte.
                    block.reserve_exact(chunk.len());
                    block.extend_from_slice(chunk);
                }
                _ => queue.items.push_back(Item::Data(chunk.to_vec())),
            }
        }
        self.0.ready.notify_one();
        true
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.0.queue.lock().unwrap().closed = true;
        self.0.ready.notify_one();
    }
}

impl Receiver {
    /// Élément suivant, attendu au plus `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Item, RecvError> {
        let queue = self.0.queue.lock().unwrap();
        let (mut queue, _) = self
            .0
            .ready
            .wait_timeout_while(queue, timeout, |q| q.items.is_empty() && !q.closed)
            .unwrap();
        match queue.items.pop_front() {
            Some(item) => {
                if let Item::Data(block) = &item {
                    queue.bytes -= block.len();
                }
                Ok(item)
            }
            None if queue.closed => Err(RecvError::Closed),
            None => Err(RecvError::Timeout),
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let mut queue = self.0.queue.lock().unwrap();
        queue.abandoned = true;
        queue.items = VecDeque::new();
        queue.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(rx: &Receiver) -> Result<Item, RecvError> {
        rx.recv_timeout(Duration::from_millis(10))
    }

    #[test]
    fn small_chunks_are_grouped() {
        let (tx, rx) = channel(1024);
        assert!(tx.send(b"ab"));
        assert!(tx.send(b"cd"));
        assert_eq!(next(&rx), Ok(Item::Data(b"abcd".to_vec())));
        assert_eq!(next(&rx), Err(RecvError::Timeout));
    }

    #[test]
    fn a_stalled_reader_keeps_at_most_the_capacity_then_learns_the_loss() {
        let capacity = 4 * BLOCK;
        let (tx, rx) = channel(capacity);
        let chunk = [b'x'; 8000];
        for _ in 0..1000 {
            assert!(tx.send(&chunk));
        }
        let mut kept = 0;
        let mut lost = 0;
        while let Ok(item) = next(&rx) {
            match item {
                Item::Data(block) => {
                    assert_eq!(lost, 0, "la perte vient après ce qui l'a précédée");
                    assert!(block.len() <= BLOCK);
                    kept += block.len();
                }
                Item::Skipped(bytes) => lost += bytes,
            }
        }
        assert!(kept <= capacity && kept > capacity - chunk.len());
        assert_eq!(kept as u64 + lost, 1000 * chunk.len() as u64);

        // La file vidée accepte de nouveau la sortie.
        tx.send(b"suite");
        assert_eq!(next(&rx), Ok(Item::Data(b"suite".to_vec())));
    }

    #[test]
    fn mixed_sizes_do_not_reserve_more_than_the_capacity() {
        let capacity = 4 * BLOCK;
        let (tx, rx) = channel(capacity);
        // File pleine : les gros morceaux sont perdus, les petits passent entre deux pertes.
        for _ in 0..10_000 {
            tx.send(&[b'x'; 8000]);
            tx.send(b"y");
        }
        let reserved: usize =
            rx.0.queue
                .lock()
                .unwrap()
                .items
                .iter()
                .map(|item| match item {
                    Item::Data(block) => block.capacity(),
                    Item::Skipped(_) => 0,
                })
                .sum();
        assert!(reserved <= capacity, "{reserved}");
    }

    #[test]
    fn closing_still_delivers_what_is_queued() {
        let (tx, rx) = channel(4);
        tx.send(b"abcd");
        tx.send(b"ef");
        drop(tx);
        assert_eq!(next(&rx), Ok(Item::Data(b"abcd".to_vec())));
        assert_eq!(next(&rx), Ok(Item::Skipped(2)));
        assert_eq!(next(&rx), Err(RecvError::Closed));
    }

    #[test]
    fn sending_to_a_gone_reader_fails() {
        let (tx, rx) = channel(16);
        drop(rx);
        assert!(!tx.send(b"a"));
    }
}
