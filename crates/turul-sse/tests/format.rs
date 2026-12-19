//! The event-stream format: the encoder, the decoder on the specification's own examples, and splitting.

use bytes::Bytes;
use proptest::prelude::*;
use turul_sse::{Decoder, EncodeError, Event, Item, encode_comment};

fn decode_all(chunks: &[&[u8]]) -> Vec<Item> {
    let mut decoder = Decoder::new();
    chunks
        .iter()
        .flat_map(|chunk| decoder.push(Bytes::copy_from_slice(chunk)).unwrap())
        .collect()
}

fn event(id: Option<&str>, name: Option<&str>, data: &str) -> Item {
    Item::Event(Event {
        id: id.map(str::to_owned),
        event: name.map(str::to_owned),
        data: data.to_owned(),
        retry: None,
    })
}

#[test]
fn an_event_encodes_its_fields_then_a_blank_line() {
    let encoded = Event {
        id: Some("7".into()),
        event: Some("tick".into()),
        data: "hello".into(),
        retry: Some(1500),
    }
    .encode(1024)
    .unwrap();
    assert_eq!(
        &encoded[..],
        b"id: 7\nevent: tick\nretry: 1500\ndata: hello\n\n"
    );
}

#[test]
fn every_line_break_in_data_starts_a_data_line() {
    let encoded = Event {
        data: "a\nb\r\nc\rd".into(),
        ..Event::default()
    }
    .encode(1024)
    .unwrap();
    assert_eq!(&encoded[..], b"data: a\ndata: b\ndata: c\ndata: d\n\n");
}

#[test]
fn fields_that_could_end_or_corrupt_a_field_are_refused() {
    let with = |id: Option<&str>, name: Option<&str>| Event {
        id: id.map(str::to_owned),
        event: name.map(str::to_owned),
        ..Event::default()
    };
    for bad in ["a\nb", "a\rb", "a\0b"] {
        assert_eq!(
            with(Some(bad), None).encode(1024),
            Err(EncodeError::InvalidField { field: "id" })
        );
    }
    for bad in ["a\nb", "a\rb"] {
        assert_eq!(
            with(None, Some(bad)).encode(1024),
            Err(EncodeError::InvalidField { field: "event" })
        );
    }
}

#[test]
fn an_event_over_the_limit_is_refused_and_one_at_the_limit_is_not() {
    let event = Event {
        data: "x".repeat(10),
        ..Event::default()
    };
    let exact = event.encode(usize::MAX).unwrap().len();
    assert!(event.encode(exact).is_ok());
    assert_eq!(
        event.encode(exact - 1),
        Err(EncodeError::TooLarge { limit: exact - 1 })
    );
}

#[test]
fn a_comment_is_one_line_and_clients_ignore_it() {
    let comment = encode_comment("keep\nalive");
    assert_eq!(&comment[..], b": keep alive\n\n");
    assert!(decode_all(&[&comment]).is_empty());
}

#[test]
fn the_specification_examples_decode_as_it_says() {
    assert_eq!(
        decode_all(&[b"data: YHOO\ndata: +2\ndata: 10\n\n"]),
        [event(None, None, "YHOO\n+2\n10")]
    );
    assert_eq!(
        decode_all(&[b": test stream\n\ndata: first event\nid: 1\n\ndata:second event\nid\n\ndata:  third event\n\n"]),
        [
            event(Some("1"), None, "first event"),
            event(Some(""), None, "second event"),
            event(Some(""), None, " third event"),
        ]
    );
    assert_eq!(
        decode_all(&[b"data\n\ndata\ndata\n\ndata:"]),
        [event(None, None, ""), event(None, None, "\n")]
    );
    assert_eq!(
        decode_all(&[b"data:test\n\ndata: test\n\n"]),
        [event(None, None, "test"), event(None, None, "test")]
    );
}

#[test]
fn cr_lf_and_crlf_all_end_lines() {
    // A stream cannot end on a bare CR and be complete: the byte after it decides whether it was a CRLF, so the
    // CR stream continues with the start of another field.
    for stream in [
        &b"event: a\r\ndata: x\r\n\r\n"[..],
        b"event: a\rdata: x\r\rid",
        b"event: a\ndata: x\n\n",
    ] {
        assert_eq!(
            decode_all(&[stream]),
            [event(None, Some("a"), "x")],
            "{stream:?}"
        );
    }
}

#[test]
fn a_cr_ends_a_line_at_once_and_a_following_lf_in_the_next_chunk_is_part_of_the_break() {
    let mut decoder = Decoder::new();
    let items = decoder.push(Bytes::from_static(b"data: x\r\r")).unwrap();
    assert_eq!(
        items,
        [event(None, None, "x")],
        "a CR-only stream must dispatch without waiting for another byte"
    );
    assert!(
        decoder
            .push(Bytes::from_static(b"\ndata: y\n\n"))
            .unwrap()
            .len()
            == 1
    );
}

#[test]
fn a_line_or_event_over_the_limit_is_an_error() {
    let mut decoder = Decoder::with_limit(16);
    assert!(decoder.push(Bytes::from_static(b"data: ")).is_ok());
    assert_eq!(
        decoder.push(Bytes::from(vec![b'x'; 32])),
        Err(turul_sse::DecodeError { limit: 16 })
    );
    let mut decoder = Decoder::with_limit(16);
    for _ in 0..8 {
        let _ = decoder.push(Bytes::from_static(b"data: 0123456789\n"));
    }
    assert!(
        decoder
            .push(Bytes::from_static(b"data: 0123456789\n"))
            .is_err(),
        "data of one event grows without bound"
    );
}

#[test]
fn a_cr_at_the_end_of_a_chunk_waits_for_the_byte_after_it() {
    assert_eq!(
        decode_all(&[b"data: x\r", b"\n\r", b"\n"]),
        [event(None, None, "x")]
    );
}

#[test]
fn a_leading_byte_order_mark_is_dropped_even_when_split() {
    assert_eq!(
        decode_all(&[b"\xEF\xBB\xBFdata: x\n\n"]),
        [event(None, None, "x")]
    );
    assert_eq!(
        decode_all(&[b"\xEF", b"\xBB", b"\xBFdata: x\n\n"]),
        [event(None, None, "x")]
    );
    assert_eq!(
        decode_all(&[b"\xEF\xBBdata: x\n\n"]).len(),
        0,
        "a partial mark is not a mark"
    );
}

#[test]
fn a_multibyte_character_may_be_split_between_chunks() {
    let bytes = "data: caf\u{e9} \u{1F600}\n\n".as_bytes();
    for split in 0..bytes.len() {
        assert_eq!(
            decode_all(&[&bytes[..split], &bytes[split..]]),
            [event(None, None, "caf\u{e9} \u{1F600}")],
            "split at {split}"
        );
    }
}

#[test]
fn an_id_with_nul_is_ignored_and_an_id_persists_across_events() {
    assert_eq!(
        decode_all(&[b"id: 1\ndata: a\n\nid: b\0c\ndata: b\n\ndata: c\n\n"]),
        [
            event(Some("1"), None, "a"),
            event(Some("1"), None, "b"),
            event(Some("1"), None, "c"),
        ]
    );
}

#[test]
fn a_block_with_only_an_id_sets_it_and_dispatches_nothing() {
    let mut decoder = Decoder::new();
    assert!(
        decoder
            .push(Bytes::from_static(b"id: 9\n\n"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(decoder.last_event_id(), Some("9"));
    assert_eq!(
        decoder.push(Bytes::from_static(b"data: x\n\n")).unwrap(),
        [event(Some("9"), None, "x")]
    );
}

#[test]
fn retry_counts_only_when_it_is_all_digits() {
    assert_eq!(
        decode_all(&[b"retry: 2500\n\nretry: 12ab\n\nretry:\n\nretry: -5\n\n"]),
        [Item::Retry(2500)]
    );
}

#[test]
fn the_event_name_applies_to_one_event_only() {
    assert_eq!(
        decode_all(&[b"event: a\ndata: 1\n\ndata: 2\n\n"]),
        [event(None, Some("a"), "1"), event(None, None, "2")]
    );
}

fn arbitrary_event() -> impl Strategy<Value = Event> {
    (
        proptest::option::of("[a-z0-9 ]{0,8}"),
        proptest::option::of("[a-z]{1,8}"),
        "[a-z \u{e9}\u{1F600}\n]{0,40}",
    )
        .prop_map(|(id, event, data)| Event {
            id,
            event,
            data,
            retry: None,
        })
}

proptest! {
    /// Any split of a stream with mixed line endings, comments and retries decodes as the whole stream does.
    #[test]
    fn any_split_of_mixed_line_endings_decodes_the_same(cuts in proptest::collection::vec(0usize..60, 0..6)) {
        let stream: &[u8] = b"\xEF\xBB\xBF: hi\r\nid: 1\revent: a\ndata: x\r\ndata: y\r\r\nretry: 5\n\ndata: z\n\n";
        let whole = decode_all(&[stream]);
        let mut points: Vec<usize> = cuts.into_iter().map(|cut| cut % (stream.len() + 1)).collect();
        points.sort_unstable();
        let mut pieces = Vec::new();
        let mut from = 0;
        for point in points {
            pieces.push(&stream[from..point]);
            from = point;
        }
        pieces.push(&stream[from..]);
        prop_assert_eq!(decode_all(&pieces), whole);
    }

    /// Splitting a valid stream anywhere decodes to what the whole stream decodes to, and to what was encoded.
    #[test]
    fn any_split_of_a_valid_stream_decodes_the_same(events in proptest::collection::vec(arbitrary_event(), 1..6),
                                                     cuts in proptest::collection::vec(0usize..400, 0..6)) {
        let mut stream = Vec::new();
        for event in &events {
            stream.extend_from_slice(&event.encode(usize::MAX).unwrap());
        }
        let whole = decode_all(&[&stream]);
        let mut points: Vec<usize> = cuts.into_iter().map(|cut| cut % (stream.len() + 1)).collect();
        points.sort_unstable();
        let mut pieces = Vec::new();
        let mut from = 0;
        for point in points {
            pieces.push(&stream[from..point]);
            from = point;
        }
        pieces.push(&stream[from..]);
        prop_assert_eq!(decode_all(&pieces), whole.clone());
        // An id that never changes carries over to events that name none, so compare data and names only.
        let seen: Vec<(Option<String>, String)> = whole
            .into_iter()
            .filter_map(|item| match item { Item::Event(e) => Some((e.event, e.data)), Item::Retry(_) => None })
            .collect();
        let sent: Vec<(Option<String>, String)> = events.into_iter().map(|e| (e.event, e.data)).collect();
        prop_assert_eq!(seen, sent);
    }
}
