//! The clients of the event streams `/ws`, `/events` and `/cursor/events`.

use std::io::Write as _;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use crate::{sse, ws};

use super::lock;

/// The server closes a client that has more bytes than this to read before the
/// next message.
const MAX_WAITING_BYTES: usize = 4 << 20;

/// The bytes of one or more frames or events.
pub(super) type Message = Arc<[u8]>;

/// Gives `None` for a payload that is too long for a frame.
pub(super) fn frame(opcode: u8, payload: &[u8]) -> Option<Message> {
    let mut frame = Vec::new();
    ws::write_frame(&mut frame, opcode, payload).ok()?;
    Some(frame.into())
}

pub(super) fn event(name: &str, data: &str) -> Message {
    sse::event(Some(name), None, data).into_bytes().into()
}

/// Which events a client gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Channel {
    All,
    CursorOnly,
}

/// A client with a queue of messages. A thread of its own writes them, so a
/// client that does not read delays no other client.
pub(super) struct Client {
    pub(super) id: u64,
    pub(super) channel: Channel,
    pub(super) applies_patches: bool,
    stream: TcpStream,
    queue: mpsc::Sender<Message>,
    waiting_bytes: Arc<AtomicUsize>,
}

impl Client {
    /// Adds a message to the queue. A client that is gone or that does not read
    /// gives `false`, and its stream closes.
    pub(super) fn send(&self, message: Message) -> bool {
        let len = message.len();
        let is_open = self.waiting_bytes.fetch_add(len, Ordering::AcqRel) <= MAX_WAITING_BYTES
            && self.queue.send(message).is_ok();
        if !is_open {
            let _ = self.stream.shutdown(Shutdown::Both);
        }
        is_open
    }
}

/// The clients of one kind of stream.
#[derive(Default)]
pub(super) struct Clients(Mutex<Vec<Arc<Client>>>);

impl Clients {
    /// Sends one message to each client for which `message` gives one, and
    /// drops the clients that fail.
    pub(super) fn send(&self, message: impl Fn(&Client) -> Option<Message>) {
        lock(&self.0).retain(|client| message(client).is_none_or(|message| client.send(message)));
    }

    /// Ends each stream after the messages of its queue.
    pub(super) fn close(&self) {
        for client in lock(&self.0).drain(..) {
            let _ = client.stream.shutdown(Shutdown::Read);
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        lock(&self.0).len()
    }

    /// Serves one client until `read` returns. `greeting` gives its first
    /// message. With `limit` clients, a new client gets status 503.
    pub(super) fn serve(
        &self,
        stream: &TcpStream,
        (channel, applies_patches): (Channel, bool),
        limit: usize,
        greeting: impl FnOnce() -> Message,
        read: impl FnOnce(&Client),
    ) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let (Ok(own_stream), Ok(mut writer)) = (stream.try_clone(), stream.try_clone()) else {
            return;
        };
        let _ = writer.set_write_timeout(Some(sse::WRITE_TIMEOUT));
        let (queue, messages) = mpsc::channel::<Message>();
        let waiting_bytes = Arc::new(AtomicUsize::new(0));
        let client = Arc::new(Client {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            channel,
            applies_patches,
            stream: own_stream,
            queue,
            waiting_bytes: Arc::clone(&waiting_bytes),
        });
        {
            // The lock keeps the greeting before each event, and no event after
            // the greeting gets lost.
            let mut clients = lock(&self.0);
            if clients.len() >= limit {
                drop(clients);
                let _ = sse::write_response(&mut writer, 503, &[], b"too many subscribers");
                return;
            }
            client.send(greeting());
            clients.push(Arc::clone(&client));
        }
        let thread = crate::spawn_boxed(
            Some("weavon-preview-client".into()),
            None,
            Box::new(move || {
                for message in messages {
                    if writer.write_all(&message).is_err() {
                        break;
                    }
                    waiting_bytes.fetch_sub(message.len(), Ordering::AcqRel);
                }
                let _ = writer.shutdown(Shutdown::Both);
            }),
        );
        if thread.is_ok() {
            read(&client);
        }
        lock(&self.0).retain(|other| other.id != client.id);
        drop(client);
        if let Ok(thread) = thread {
            let _ = thread.join();
        }
    }
}
