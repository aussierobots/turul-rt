//! `turul-rt-native`: Reference native backend for turul-rt on async-executor and async-io, with no tokio dependency.
//!
//! Unlike the other crates, this one does not forbid `unsafe`. Each `unsafe` block carries a `SAFETY:` comment.
