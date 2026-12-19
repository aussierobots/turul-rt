/// Message size limits, the same on every host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of request or response head.
    pub max_header_bytes: usize,
    /// Number of header fields.
    pub max_headers: usize,
    /// Bytes of a request body.
    pub max_body_bytes: usize,
    /// Bytes in one body frame; larger writes are split.
    pub max_frame_bytes: usize,
    /// Bytes of one encoded server-sent event.
    pub max_sse_event_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_header_bytes: 64 * 1024,
            max_headers: 100,
            max_body_bytes: 8 * 1024 * 1024,
            max_frame_bytes: 64 * 1024,
            max_sse_event_bytes: 64 * 1024,
        }
    }
}
