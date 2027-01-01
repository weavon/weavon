use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use weavon_ast::slicing::SliceExt as _;

pub(super) enum PipeRecv {
    Item(usize, io::Result<Vec<u8>>),
    Timeout,
    Disconnected,
}

struct PipeState {
    ready: [Option<io::Result<Vec<u8>>>; 2],
    senders: u8,
}

#[derive(Clone)]
pub(super) struct PipeCollector(Arc<(Mutex<PipeState>, Condvar)>);

impl PipeCollector {
    pub(super) fn new(senders: u8) -> Self {
        Self(Arc::new((
            Mutex::new(PipeState {
                ready: [None, None],
                senders,
            }),
            Condvar::new(),
        )))
    }

    fn finish(&self, item: Option<(usize, io::Result<Vec<u8>>)>) {
        let (lock, cvar) = &*self.0;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((index, result)) = item
            && let Some(slot) = state.ready.get_mut(index)
        {
            *slot = Some(result);
        }
        state.senders = state.senders.saturating_sub(1);
        cvar.notify_one();
    }

    #[inline(never)]
    pub(super) fn recv(&self, timeout: Option<Duration>) -> PipeRecv {
        let (lock, cvar) = &*self.0;
        let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            for (index, slot) in state.ready.iter_mut().enumerate() {
                if let Some(result) = slot.take() {
                    return PipeRecv::Item(index, result);
                }
            }
            if state.senders == 0 {
                return PipeRecv::Disconnected;
            }
            state = match deadline {
                Some(end) => {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return PipeRecv::Timeout;
                    }
                    let (guard, waited) = cvar
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner);
                    if waited.timed_out() && guard.ready.iter().all(Option::is_none) {
                        return PipeRecv::Timeout;
                    }
                    guard
                }
                None => cvar.wait(state).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

struct PipeDropGuard {
    collector: PipeCollector,
    sent: bool,
}

impl Drop for PipeDropGuard {
    fn drop(&mut self) {
        if !self.sent {
            self.collector.finish(None);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum PipeLimit {
    Unbounded,
    FailAt(u64),
    TruncateAt(u64),
}

impl PipeLimit {
    pub(super) fn fail(limit: Option<u64>) -> Self {
        limit.map_or(Self::Unbounded, Self::FailAt)
    }

    pub(super) fn truncate(limit: Option<u64>) -> Self {
        limit.map_or(Self::Unbounded, Self::TruncateAt)
    }
}

#[inline(never)]
pub(super) fn spawn_pipe_reader(
    index: usize,
    pipe: Option<Box<dyn io::Read + Send>>,
    limit: PipeLimit,
    name: &'static str,
    activity: Option<(Instant, Arc<AtomicU64>)>,
    collector: PipeCollector,
) {
    std::thread::spawn(move || {
        let mut guard = PipeDropGuard {
            collector,
            sent: false,
        };
        let mut pipe = pipe;
        let result = read_process_pipe(
            pipe.as_deref_mut().map(|p| p as &mut dyn io::Read),
            limit,
            name,
            activity,
        );
        guard.sent = true;
        guard.collector.finish(Some((index, result)));
    });
}

#[cold]
#[inline(never)]
fn pipe_too_large(name: &str, limit: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        weavon_ast::join_text!(name, " exceeds ", limit, " bytes."),
    )
}

#[cold]
#[inline(never)]
fn apply_truncation_note(bytes: &mut Vec<u8>, limit: u64) {
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let note = weavon_ast::join_text!("\n[Standard error truncated after ", limit, " bytes]\n");
    let note_bytes = note.as_bytes();
    if limit_usize >= note_bytes.len() {
        bytes.truncate(limit_usize - note_bytes.len());
        bytes.extend_from_slice(note_bytes);
    }
}

#[inline(never)]
pub(super) fn read_process_pipe(
    pipe: Option<&mut dyn io::Read>,
    limit: PipeLimit,
    name: &str,
    activity: Option<(Instant, Arc<AtomicU64>)>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let Some(pipe) = pipe else {
        return Ok(bytes);
    };
    let mut chunk = [0u8; 16384];
    let mut truncated = false;
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if let Some((started, ref last_ms)) = activity {
                    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    last_ms.store(elapsed, Ordering::Relaxed);
                }
                match limit {
                    PipeLimit::Unbounded => bytes.extend_from_slice(chunk.at(..n)),
                    PipeLimit::FailAt(limit) => {
                        let new_len = (bytes.len() as u64).saturating_add(n as u64);
                        if new_len > limit {
                            return Err(pipe_too_large(name, limit));
                        }
                        bytes.extend_from_slice(chunk.at(..n));
                    }
                    PipeLimit::TruncateAt(limit) => {
                        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
                        if bytes.len() < limit {
                            let take = n.min(limit - bytes.len());
                            bytes.extend_from_slice(chunk.at(..take));
                            if take < n {
                                truncated = true;
                            }
                        } else {
                            truncated = true;
                        }
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    if let PipeLimit::TruncateAt(limit) = limit
        && truncated
    {
        apply_truncation_note(&mut bytes, limit);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_collector_recv_handles_max_duration_without_panicking() {
        let collector = PipeCollector::new(1);
        collector.finish(Some((0, Ok(b"ok".to_vec()))));
        match collector.recv(Some(Duration::MAX)) {
            PipeRecv::Item(0, Ok(bytes)) => assert_eq!(bytes, b"ok"),
            _ => panic!("expected pipe item"),
        }
    }

    #[test]
    fn truncate_pipe_limit_drains_excess_and_bounds_retained_bytes() {
        let data = vec![b'e'; 4096];
        let mut cursor = io::Cursor::new(data);
        let out = read_process_pipe(
            Some(&mut cursor),
            PipeLimit::TruncateAt(128),
            "Standard error",
            None,
        )
        .unwrap();
        assert_eq!(out.len(), 128);
        assert!(
            String::from_utf8_lossy(&out)
                .ends_with("\n[Standard error truncated after 128 bytes]\n")
        );
        assert_eq!(cursor.position(), 4096);
    }
}
