use bytes::{BufMut, Bytes, BytesMut};
use thiserror::Error;

/// One server-sent event. `data` may hold line breaks; each becomes its own `data:` line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Event {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: String,
    /// Milliseconds the client should wait before reconnecting.
    pub retry: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EncodeError {
    #[error("the encoded event is larger than the limit of {limit} bytes")]
    TooLarge { limit: usize },
    #[error("the `{field}` field holds a character that cannot appear in it")]
    InvalidField { field: &'static str },
}

impl Event {
    /// The wire form: fields, then a blank line. Fails when it exceeds `limit` bytes, or when `id` holds NUL, CR or
    /// LF, or `event` holds CR or LF, which would end or corrupt the field.
    pub fn encode(&self, limit: usize) -> Result<Bytes, EncodeError> {
        if let Some(id) = &self.id
            && id.contains(['\0', '\r', '\n'])
        {
            return Err(EncodeError::InvalidField { field: "id" });
        }
        if let Some(event) = &self.event
            && event.contains(['\r', '\n'])
        {
            return Err(EncodeError::InvalidField { field: "event" });
        }
        let mut out = BytesMut::new();
        if let Some(id) = &self.id {
            put_field(&mut out, "id", id);
        }
        if let Some(event) = &self.event {
            put_field(&mut out, "event", event);
        }
        if let Some(retry) = self.retry {
            put_field(&mut out, "retry", &retry.to_string());
        }
        // A line break is CRLF, CR or LF; each starts a new `data:` line, so a lone CR comes back as LF.
        let data = self.data.replace("\r\n", "\n").replace('\r', "\n");
        for line in data.split('\n') {
            put_field(&mut out, "data", line);
        }
        out.put_u8(b'\n');
        within(out, limit)
    }
}

fn put_field(out: &mut BytesMut, name: &str, value: &str) {
    out.put_slice(name.as_bytes());
    out.put_slice(b": ");
    out.put_slice(value.as_bytes());
    out.put_u8(b'\n');
}

fn within(out: BytesMut, limit: usize) -> Result<Bytes, EncodeError> {
    if out.len() > limit {
        Err(EncodeError::TooLarge { limit })
    } else {
        Ok(out.freeze())
    }
}

/// A comment line, which clients ignore: the usual keep-alive. Line breaks in `text` become spaces.
pub fn encode_comment(text: &str) -> Bytes {
    let mut out = BytesMut::new();
    out.put_slice(b": ");
    out.put_slice(text.replace(['\r', '\n'], " ").as_bytes());
    out.put_slice(b"\n\n");
    out.freeze()
}
