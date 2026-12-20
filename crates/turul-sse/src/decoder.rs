use bytes::Bytes;
use thiserror::Error;

use crate::Event;

/// The stream held more than the decoder's limit without finishing a line or an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("an event is larger than the limit of {limit} bytes")]
pub struct DecodeError {
    pub limit: usize,
}

/// What a stream yields: a dispatched event, or a new reconnection time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Event(Event),
    /// Milliseconds, from a `retry` field.
    Retry(u64),
}

/// Reads the event-stream format from chunks split anywhere: inside a line, between CR and LF, or inside a UTF-8
/// sequence. It does no I/O.
#[derive(Debug)]
pub struct Decoder {
    limit: usize,
    skip_lf: bool,
    buffer: Vec<u8>,
    /// How many leading bytes of `buffer` are known to hold no line break, so a push scans only what is new.
    scanned: usize,
    started: bool,
    last_event_id: Option<String>,
    event_type: String,
    data: String,
    has_data: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    /// What a line, or the data of one event, may reach in a decoder made by [`Decoder::new`]. It is larger than the
    /// 64 KiB event limit the encoder applies by default, because a client reads events from servers whose limits are
    /// not ours; it is chosen, not measured. A client that expects larger events asks for them with
    /// [`Decoder::with_limit`].
    pub const DEFAULT_LIMIT: usize = 1 << 20;

    /// A decoder bounded by [`Decoder::DEFAULT_LIMIT`].
    pub fn new() -> Self {
        Self::with_limit(Self::DEFAULT_LIMIT)
    }

    /// A decoder that fails once a line, or the data of one event, passes `limit` bytes. A line is counted with its
    /// field name and without its line break; the data of an event is counted as it is delivered, with a line feed
    /// between its lines. A line or an event of exactly `limit` bytes is accepted and one more is refused, however the
    /// stream is cut into chunks, and the total over many events is not limited. After an error the decoder is
    /// finished: events completed in the same chunk are not returned, and a new decoder reads the next stream.
    /// The decoder keeps at most four limits (a partial line, the data of the event, its type and the last event id)
    /// plus the chunk being pushed, which is copied once before it is scanned, so a caller that wants a hard bound on
    /// memory bounds its chunks too. `usize::MAX` leaves
    /// it unbounded, which is only for streams you trust.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            skip_lf: false,
            buffer: Vec::new(),
            scanned: 0,
            started: false,
            last_event_id: None,
            event_type: String::new(),
            data: String::new(),
            has_data: false,
        }
    }

    /// The last `id` seen, which a client sends back as `Last-Event-ID` when it reconnects.
    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    /// Feeds one chunk and returns what it completed.
    pub fn push(&mut self, chunk: Bytes) -> Result<Vec<Item>, DecodeError> {
        self.buffer.extend_from_slice(&chunk);
        if !self.started {
            // A byte order mark at the very start is not part of the stream.
            const BOM: &[u8] = b"\xEF\xBB\xBF";
            if self.buffer.len() < BOM.len() && BOM.starts_with(&self.buffer) {
                return Ok(Vec::new());
            }
            if self.buffer.starts_with(BOM) {
                self.buffer.drain(..BOM.len());
            }
            self.started = true;
        }
        let mut items = Vec::new();
        let mut start = 0;
        let mut index = self.scanned;
        // An empty chunk says nothing about the byte after a CR.
        if self.skip_lf && !self.buffer.is_empty() {
            if self.buffer[0] == b'\n' {
                start = 1;
                index = 1;
            }
            self.skip_lf = false;
        }
        while index < self.buffer.len() {
            let byte = self.buffer[index];
            if byte != b'\n' && byte != b'\r' {
                index += 1;
                continue;
            }
            let end = index;
            // A CR ends the line at once; an LF right after it belongs to the same break, possibly in the next chunk.
            if byte == b'\r' {
                match self.buffer.get(index + 1) {
                    Some(b'\n') => index += 1,
                    Some(_) => {}
                    None => self.skip_lf = true,
                }
            }
            index += 1;
            if end - start > self.limit {
                return Err(DecodeError { limit: self.limit });
            }
            let line = String::from_utf8_lossy(&self.buffer[start..end]).into_owned();
            start = index;
            self.line(&line, &mut items);
            // The data holds a line feed after each line, which dispatch removes.
            if self.data.len() > self.limit.saturating_add(1) {
                return Err(DecodeError { limit: self.limit });
            }
        }
        self.buffer.drain(..start);
        self.scanned = self.buffer.len();
        if self.buffer.len() > self.limit {
            return Err(DecodeError { limit: self.limit });
        }
        Ok(items)
    }

    fn line(&mut self, line: &str, items: &mut Vec<Item>) {
        if line.is_empty() {
            self.dispatch(items);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => self.event_type = value.to_owned(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
                self.has_data = true;
            }
            "id" if !value.contains('\0') => self.last_event_id = Some(value.to_owned()),
            "retry" if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                if let Ok(millis) = value.parse() {
                    items.push(Item::Retry(millis));
                }
            }
            _ => {}
        }
    }

    fn dispatch(&mut self, items: &mut Vec<Item>) {
        let event_type = std::mem::take(&mut self.event_type);
        if !self.has_data {
            return;
        }
        self.has_data = false;
        let mut data = std::mem::take(&mut self.data);
        data.pop();
        items.push(Item::Event(Event {
            id: self.last_event_id.clone(),
            event: (!event_type.is_empty()).then_some(event_type),
            data,
            retry: None,
        }));
    }
}
