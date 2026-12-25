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
        let deadline = timeout.map(|d| Instant::now() + d);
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

#[inline(never)]
pub(super) fn spawn_pipe_reader(
    index: usize,
    pipe: Option<Box<dyn io::Read + Send>>,
    limit: Option<u64>,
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

#[inline(never)]
pub(super) fn read_process_pipe(
    pipe: Option<&mut dyn io::Read>,
    limit: Option<u64>,
    name: &str,
    activity: Option<(Instant, Arc<AtomicU64>)>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let Some(pipe) = pipe else {
        return Ok(bytes);
    };
    let mut chunk = [0u8; 16384];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if let Some((started, ref last_ms)) = activity {
                    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    last_ms.store(elapsed, Ordering::Relaxed);
                }
                if let Some(limit) = limit {
                    let new_len = (bytes.len() as u64).saturating_add(n as u64);
                    if new_len > limit {
                        return Err(io::Error::new(
                            io::ErrorKind::FileTooLarge,
                            weavon_ast::join_text!(name, " exceeds ", limit, " bytes."),
                        ));
                    }
                }
                bytes.extend_from_slice(chunk.at(..n));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
}

#[cfg(unix)]
pub(super) fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .unwrap_or(-1)
}

#[cfg(not(unix))]
pub(super) fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(-1)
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
}
