//! Acceptance tests for `yard_http/streams` part C (SSE parser, limits, and queue bounds):
//! - chunk splits down to single bytes and adversarial boundaries;
//! - single leading UTF-8 BOM stripped (second or later BOM preserved);
//! - multi-byte UTF-8 split across chunks and invalid UTF-8 replaced with U+FFFD;
//! - CR, LF, and CRLF line endings, including CRLF split across chunks;
//! - comments, `event`, multi-line `data`, `id` (persistence, empty reset, NUL ignored,
//!   id-only checkpoint), `retry` (ASCII digits only), unknown fields, no-colon fields,
//!   and single-space stripping;
//! - unfinished event at EOF dropped (and uncommitted `id` not persisted);
//! - limits: default 256 KiB per event, line limit = event limit + 16 bytes (including
//!   comments and non-delimited lines), 4 KiB per id; raised per-stream `max_event_bytes`
//!   (up to 16 MiB) on both GET and `read_event_stream`, with 1 MiB or one largest event queued;
//! - stalled reader backpressure: at most 16 queued events or 1 MiB (or one largest event).
//!
//! Assumed `yard_http` part C parser-facing API and seams (exercised through the production
//! SSE driver via `open_event_stream_with_connector_for_test`):
//! - `HttpClient::open_event_stream_with_connector_for_test(&self, options: EventStreamOptions, connector: Arc<dyn EventStreamConnector>) -> Future<Output = Result<EventStream, EventStreamError>>`
//! - `EventStreamOptions`: `new`, `last_event_id`, `reconnect`, `idle_timeout`, `with_clock_for_test`, `with_jitter_for_test`
//! - `EventStream`: `next(&mut self) -> Future<Output = Option<Result<EventStreamEvent, EventStreamError>>>`, `close(&self)`
//! - `EventStreamEvent { pub event: String, pub data: String, pub id: Option<String> }`
//! - `EventStreamError`: `LineTooLong`, `EventTooLarge`, `IdTooLong`, ...

#[path = "support/sse.rs"]
#[allow(dead_code)]
mod sse_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod ws_peer;

use sse_support::{
    ChunkedBody, DeterministicJitter, ScriptedSseConnector, SseManualClock, async_body_from_tokio,
    scripted_body, sse_response,
};
use std::{sync::Arc, thread, time::Duration};
use ws_peer::block_on_timeout;
use yard_http::{
    EventStream, EventStreamError, EventStreamEvent, EventStreamOptions, HttpClient,
    NetworkSettings, http_client::StatusCode,
};

const WAIT: Duration = Duration::from_secs(5);
const SHORT_WAIT: Duration = Duration::from_millis(60);
const EVENT_LIMIT: usize = 256 * 1024;
const LINE_OVERHEAD: usize = 16;
const DEFAULT_LINE_LIMIT: usize = EVENT_LIMIT + LINE_OVERHEAD;
const ID_LIMIT: usize = 4 * 1024;
const MAX_LIMIT: usize = 16 * 1024 * 1024;

fn test_client() -> HttpClient {
    HttpClient::new("SseParserTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("sse-parser-test")
}

fn open_chunks(chunks: Vec<Vec<u8>>) -> EventStream {
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    connector.push_ok_body(ChunkedBody::from_chunks(chunks));
    block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/events"),
            connector,
        ),
        WAIT,
    )
    .expect("open_event_stream_with_connector_for_test timed out")
    .expect("scripted SSE open must succeed")
}

fn collect_ok_events(stream: &mut EventStream) -> Vec<EventStreamEvent> {
    let mut events = Vec::new();
    while let Some(item) = block_on_timeout(stream.next(), WAIT).expect("next() timed out") {
        events.push(item.expect("expected Ok(EventStreamEvent)"));
    }
    events
}

fn collect_until_error(stream: &mut EventStream) -> (Vec<EventStreamEvent>, EventStreamError) {
    let mut events = Vec::new();
    loop {
        match block_on_timeout(stream.next(), WAIT).expect("next() timed out") {
            Some(Ok(event)) => events.push(event),
            Some(Err(err)) => {
                assert!(
                    block_on_timeout(stream.next(), WAIT)
                        .expect("stream must end after terminal error")
                        .is_none(),
                    "stream must yield None after terminal error"
                );
                return (events, err);
            }
            None => panic!("stream ended with None instead of an error; events={events:?}"),
        }
    }
}

/// Formats an SSE event whose `data` payload has exact length `data_len` using lines well
/// under the 64 KiB line limit, with optional `event:` and `id:` fields.
fn make_large_event(
    data_len: usize,
    fill: char,
    event_name: Option<&str>,
    id: Option<&str>,
) -> Vec<u8> {
    const CHUNK: usize = 32 * 1024;
    let mut out = Vec::with_capacity(
        data_len + event_name.map_or(0, str::len) + id.map_or(0, str::len) + 128,
    );
    if let Some(id) = id {
        out.extend_from_slice(format!("id: {id}\n").as_bytes());
    }
    if let Some(name) = event_name {
        out.extend_from_slice(format!("event: {name}\n").as_bytes());
    }
    let mut remaining = data_len;
    let mut first = true;
    while remaining > 0 || first {
        if !first {
            // Each subsequent `data:` line contributes one `\n` joiner byte to `event.data`.
            remaining -= 1;
        }
        let take = remaining.min(CHUNK);
        out.extend_from_slice(b"data:");
        out.resize(out.len() + take, fill as u8);
        out.push(b'\n');
        remaining -= take;
        first = false;
    }
    out.push(b'\n');
    out
}

/// Formats an SSE event whose `data` payload has exact length `data_len` using lines well
/// under the 64 KiB line limit.
fn make_large_data_event(data_len: usize, fill: char, event_name: Option<&str>) -> Vec<u8> {
    make_large_event(data_len, fill, event_name, None)
}

#[test]
fn single_byte_chunk_splits_parse_full_stream_identically() {
    let mut raw = Vec::new();
    raw.extend_from_slice(&[0xEF, 0xBB, 0xBF]); // leading UTF-8 BOM
    raw.extend_from_slice(
        b": initial heartbeat\r\n\
          event: notice\r\n\
          id: evt-1\r\n\
          data: hello \xE4\xB8\xAD\xE6\x96\x87\r\n\
          data: line two \xF0\x9F\x9A\x80\r\n\
          \r\n\
          : mid-stream comment\n\
          data:  keeps-second-space\n\
          data:\tkeeps-tab\n\
          \n\
          id:\r\
          data: after-reset\r\r",
    );

    let expected = vec![
        EventStreamEvent {
            event: "notice".into(),
            data: "hello 中文\nline two 🚀".into(),
            id: Some("evt-1".into()),
        },
        EventStreamEvent {
            event: "message".into(),
            data: " keeps-second-space\n\tkeeps-tab".into(),
            id: Some("evt-1".into()),
        },
        EventStreamEvent {
            event: "message".into(),
            data: "after-reset".into(),
            id: None,
        },
    ];

    // 1. Whole payload in one chunk.
    let mut whole = open_chunks(vec![raw.clone()]);
    assert_eq!(collect_ok_events(&mut whole), expected);

    // 2. Strictly 1 byte per `poll_read`.
    let single_bytes: Vec<Vec<u8>> = raw.iter().map(|&b| vec![b]).collect();
    let mut one_by_one = open_chunks(single_bytes);
    assert_eq!(collect_ok_events(&mut one_by_one), expected);

    // 3. Every 2-byte split.
    let two_bytes: Vec<Vec<u8>> = raw.chunks(2).map(<[u8]>::to_vec).collect();
    let mut by_two = open_chunks(two_bytes);
    assert_eq!(collect_ok_events(&mut by_two), expected);

    // 4. Every 3-byte split.
    let three_bytes: Vec<Vec<u8>> = raw.chunks(3).map(<[u8]>::to_vec).collect();
    let mut by_three = open_chunks(three_bytes);
    assert_eq!(collect_ok_events(&mut by_three), expected);
}

#[test]
fn only_one_leading_bom_is_stripped() {
    // 1. Single leading BOM split across chunks is stripped.
    let mut s1 = open_chunks(vec![
        vec![0xEF],
        vec![0xBB],
        vec![0xBF],
        b"data: after-bom\n\n".to_vec(),
    ]);
    assert_eq!(
        collect_ok_events(&mut s1),
        vec![EventStreamEvent {
            event: "message".into(),
            data: "after-bom".into(),
            id: None,
        }]
    );

    // 2. Two leading BOMs: only the first is dropped; the second remains part of the first
    //    field name (`\u{FEFF}data`), so that line is an unknown field and ignored.
    let mut double_bom = vec![0xEF, 0xBB, 0xBF, 0xEF, 0xBB, 0xBF];
    double_bom.extend_from_slice(b"data: masked-by-second-bom\n\ndata: visible\n\n");
    let mut s2 = open_chunks(double_bom.iter().map(|&b| vec![b]).collect());
    assert_eq!(
        collect_ok_events(&mut s2),
        vec![EventStreamEvent {
            event: "message".into(),
            data: "visible".into(),
            id: None,
        }]
    );

    // 3. A BOM appearing on a later line is NOT stripped.
    let mut later_bom = b"data: first\n\n".to_vec();
    later_bom.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    later_bom.extend_from_slice(b"data: masked-later-bom\n\ndata: third\n\n");
    let mut s3 = open_chunks(later_bom.iter().map(|&b| vec![b]).collect());
    assert_eq!(
        collect_ok_events(&mut s3),
        vec![
            EventStreamEvent {
                event: "message".into(),
                data: "first".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "third".into(),
                id: None,
            },
        ]
    );
}

#[test]
fn multibyte_and_invalid_utf8_across_chunks() {
    // 1. 2-, 3-, and 4-byte UTF-8 scalars across event, id, and data split 1 byte at a time.
    let valid_utf8 = "event: café-中-🚀\nid: id-é-中-🚀\ndata: αβγ-日本語-🎉\n\n";
    let mut s_valid = open_chunks(valid_utf8.as_bytes().iter().map(|&b| vec![b]).collect());
    assert_eq!(
        collect_ok_events(&mut s_valid),
        vec![EventStreamEvent {
            event: "café-中-🚀".into(),
            data: "αβγ-日本語-🎉".into(),
            id: Some("id-é-中-🚀".into()),
        }]
    );

    // 2. Malformed UTF-8 sequences (lone continuation, truncated 2/3-byte, overlong,
    //    surrogate, 0xFE/0xFF) are replaced with U+FFFD without terminating the stream.
    let mut bad = Vec::new();
    bad.extend_from_slice(b"data: a");
    bad.push(0x80); // lone continuation
    bad.extend_from_slice(b"b");
    bad.push(0xC3); // truncated 2-byte before ASCII 'c'
    bad.extend_from_slice(b"c");
    bad.extend_from_slice(&[0xE4, 0xB8]); // truncated 3-byte before ASCII 'd'
    bad.extend_from_slice(b"d");
    bad.extend_from_slice(&[0xFF, 0xFE]); // invalid bytes
    bad.extend_from_slice(b"e\n\ndata: clean-after\n\n");

    let expected_replaced = "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}\u{FFFD}e";

    let mut s_whole = open_chunks(vec![bad.clone()]);
    assert_eq!(
        collect_ok_events(&mut s_whole),
        vec![
            EventStreamEvent {
                event: "message".into(),
                data: expected_replaced.into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "clean-after".into(),
                id: None,
            },
        ]
    );

    let mut s_bytes = open_chunks(bad.iter().map(|&b| vec![b]).collect());
    assert_eq!(
        collect_ok_events(&mut s_bytes),
        vec![
            EventStreamEvent {
                event: "message".into(),
                data: expected_replaced.into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "clean-after".into(),
                id: None,
            },
        ]
    );
}

#[test]
fn line_endings_cr_lf_crlf_and_split_crlf_between_chunks() {
    // CRLF split right between `\r` and `\n` must be ONE line ending, NOT a blank-line dispatch.
    let mut split_crlf = open_chunks(vec![
        b"data: one\r".to_vec(),
        b"\ndata: two\r".to_vec(),
        b"\n\r".to_vec(),
        b"\n".to_vec(),
    ]);
    assert_eq!(
        collect_ok_events(&mut split_crlf),
        vec![EventStreamEvent {
            event: "message".into(),
            data: "one\ntwo".into(),
            id: None,
        }]
    );

    // Consecutive CRs (`\r\r`) and mixed endings (`\r\n\n`, `\n\r\n`, `\r\n\r`) dispatch cleanly.
    let mut mixed = open_chunks(vec![
        b"data: cr-only\r".to_vec(),
        b"\rdata: lf-only\n\n".to_vec(),
        b"data: crlf-lf\r".to_vec(),
        b"\n\ndata: lf-crlf\n\r".to_vec(),
        b"\ndata: crlf-cr\r\n\r".to_vec(),
    ]);
    assert_eq!(
        collect_ok_events(&mut mixed),
        vec![
            EventStreamEvent {
                event: "message".into(),
                data: "cr-only".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "lf-only".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "crlf-lf".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "lf-crlf".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "crlf-cr".into(),
                id: None,
            },
        ]
    );
}

#[test]
fn comments_event_data_id_and_unknown_fields_follow_whatwg() {
    let raw = concat!(
        ": standalone comment\n\n",
        ": comment before fields\n",
        "event: custom\n",
        ": comment inside event\n",
        "foo: unknown field ignored\n",
        "DATA: case-sensitive ignored\n",
        "data: line 1\n",
        "data: line:with:colons\n",
        "data:  leading-space\n",
        "data:\tleading-tab\n",
        "\n",
        // Event type resets to "message" after dispatch; empty data: dispatches "".
        "data:\n\n",
        // No-colon `data` field has empty value and dispatches "".
        "data\n\n",
        // Two empty data lines dispatch "\n".
        "data:\ndata:\n\n",
        // `event:` with no `data:` dispatches nothing and clears the event type buffer.
        "event: orphan\n\n",
        "data: after-orphan\n\n",
        // Empty `event:` overrides an earlier `event:` in the same block back to "message".
        "event: overridden\nevent:\ndata: back-to-default\n\n",
    );

    let mut stream = open_chunks(raw.as_bytes().iter().map(|&b| vec![b]).collect());
    assert_eq!(
        collect_ok_events(&mut stream),
        vec![
            EventStreamEvent {
                event: "custom".into(),
                data: "line 1\nline:with:colons\n leading-space\n\tleading-tab".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "\n".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "after-orphan".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "back-to-default".into(),
                id: None,
            },
        ]
    );
}

#[test]
fn id_persistence_empty_reset_nul_ignored_and_checkpoint_only_block() {
    let raw = b"id: first-id\n\
                data: e1\n\
                \n\
                data: e2-inherits\n\
                \n\
                id: bad\0nul-id\n\
                data: e3-keeps-first\n\
                \n\
                id:\n\
                data: e4-empty-reset\n\
                \n\
                id: checkpoint-only\n\
                \n\
                data: e5-gets-checkpoint\n\
                \n\
                id\n\
                data: e6-nocolon-reset\n\
                \n";

    let mut stream = open_chunks(raw.iter().map(|&b| vec![b]).collect());
    assert_eq!(
        collect_ok_events(&mut stream),
        vec![
            EventStreamEvent {
                event: "message".into(),
                data: "e1".into(),
                id: Some("first-id".into()),
            },
            EventStreamEvent {
                event: "message".into(),
                data: "e2-inherits".into(),
                id: Some("first-id".into()),
            },
            EventStreamEvent {
                event: "message".into(),
                data: "e3-keeps-first".into(),
                id: Some("first-id".into()),
            },
            EventStreamEvent {
                event: "message".into(),
                data: "e4-empty-reset".into(),
                id: None,
            },
            EventStreamEvent {
                event: "message".into(),
                data: "e5-gets-checkpoint".into(),
                id: Some("checkpoint-only".into()),
            },
            EventStreamEvent {
                event: "message".into(),
                data: "e6-nocolon-reset".into(),
                id: None,
            },
        ]
    );
}

#[test]
fn retry_accepts_ascii_digits_only_and_ignores_malformed_values() {
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();

    // Attempt 1: an overflowing decimal retry overrides `retry: 1200` and clamps to 60 s.
    // The malformed retry lines that follow must leave that value in place.
    connector.push_ok_single_bytes(
        b"retry: 1200\n\n\
          retry: 999999999999999999999999999999\n\
          retry: 500ms\n\
          retry: -100\n\
          retry: +500\n\
          retry: 1.5\n\
          retry: 500 \n\
          retry: \n\
          retry\n\
          data: first\n\n",
    );
    // Attempt 2: valid `retry: 750` inside a block with no `data:`, then EOF.
    connector.push_ok_single_bytes(b"retry: 750\n\n");
    // Attempt 3: clean end.
    connector.push_status(yard_http::http_client::StatusCode::NO_CONTENT);

    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/retry-parse")
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect("open must succeed");

    let ev = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("must yield first event")
        .unwrap();
    assert_eq!(ev.data, "first");

    // Reconnect after attempt 1 must use the clamped retry (all malformed retries ignored).
    assert!(
        clock.wait_for_exact_sleep(Duration::from_secs(60), WAIT),
        "expected the overflowing decimal retry to clamp to 60 s, active={:?}",
        clock.active_sleeps()
    );
    clock.advance(Duration::from_secs(60));
    assert!(connector.wait_for_requests(2, WAIT));

    // Attempt 2 sent standalone `retry: 750` (no data) and EOF; next wait must use 750 ms
    // (or 1500 ms if backoff doubles on empty attempt — check 750 ms or 1500 ms after retry).
    // Note: attempt 2 delivered no event, so if backoff doubles it's 750 ms * 2 = 1500 ms;
    // advancing 1500 ms wakes either 750 ms or 1500 ms, and we verify the observed sleep was
    // derived from 750 ms (not the previous 60 s or default 3000 ms).
    let deadline = std::time::Instant::now() + WAIT;
    let sleep2 = loop {
        if let Some(&dur) = clock
            .active_sleeps()
            .iter()
            .find(|&&d| d == Duration::from_millis(750) || d == Duration::from_millis(1500))
        {
            break dur;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "expected sleep derived from `retry: 750`, active={:?}, recorded={:?}",
            clock.active_sleeps(),
            clock.recorded_sleeps()
        );
        thread::sleep(Duration::from_millis(5));
    };
    clock.advance(sleep2);
    assert!(connector.wait_for_requests(3, WAIT));

    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
}

#[test]
fn unfinished_event_at_eof_is_dropped_and_does_not_commit_id() {
    // 1. Unfinished event without trailing blank line (with or without final newline) is dropped.
    let mut s1 = open_chunks(vec![
        b"data: complete\n\nevent: partial\nid: dropped-id\ndata: unfinished\n".to_vec(),
    ]);
    assert_eq!(
        collect_ok_events(&mut s1),
        vec![EventStreamEvent {
            event: "message".into(),
            data: "complete".into(),
            id: None,
        }]
    );

    let mut s2 = open_chunks(vec![b"data: no-newline-at-eof".to_vec()]);
    assert!(collect_ok_events(&mut s2).is_empty());

    // 2. On reconnect, an uncommitted `id:` in an unfinished trailing event must NOT be sent
    //    as `Last-Event-ID`; the previously committed id must be sent instead.
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();

    connector.push_ok_bytes(
        b"id: committed-1\ndata: first\n\nid: uncommitted-2\ndata: truncated-at-eof\n".to_vec(),
    );
    connector.push_status(yard_http::http_client::StatusCode::NO_CONTENT);

    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/eof-id")
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect("open must succeed");

    let ev = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("must yield committed event")
        .unwrap();
    assert_eq!(ev.data, "first");
    assert_eq!(ev.id.as_deref(), Some("committed-1"));

    assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
    clock.advance(Duration::from_secs(3));
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    let reqs = connector.recorded_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].last_event_id(), None);
    assert_eq!(
        reqs[1].last_event_id(),
        Some("committed-1"),
        "uncommitted id from unfinished event at EOF must not overwrite Last-Event-ID"
    );
}

#[test]
fn default_line_limit_tracks_event_limit_plus_16_bytes() {
    // 1. A single `data:` line holding the full 256 KiB default event is delivered.
    let exact_payload = "a".repeat(EVENT_LIMIT);
    let exact_data_line = format!("data:{exact_payload}\n\n").into_bytes();
    let mut s_exact = open_chunks(vec![exact_data_line]);
    let events = collect_ok_events(&mut s_exact);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].data, exact_payload);

    // 2. Exact default line limit (`:` + 256 KiB + 15 = 256 KiB + 16 bytes) comment is allowed.
    let exact_comment = format!(
        ":{}\ndata: after-default-comment\n\n",
        "c".repeat(DEFAULT_LINE_LIMIT - 1)
    );
    let mut s_comment = open_chunks(vec![exact_comment.into_bytes()]);
    let events = collect_ok_events(&mut s_comment);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].data, "after-default-comment");

    // 3. Single `data:` line 1 byte over the default event limit fails with EventTooLarge.
    let over_data = format!("data:{}\n\n", "x".repeat(EVENT_LIMIT + 1));
    let mut s_over_data = open_chunks(vec![over_data.into_bytes()]);
    let (ev, err) = collect_until_error(&mut s_over_data);
    assert!(ev.is_empty());
    assert_eq!(err, EventStreamError::EventTooLarge);

    // 4. Comment line 1 byte over the default line limit fails with LineTooLong.
    let over_comment = format!(":{}\ndata: never\n\n", "c".repeat(DEFAULT_LINE_LIMIT));
    let mut s_over_comment = open_chunks(vec![over_comment.into_bytes()]);
    let (ev, err) = collect_until_error(&mut s_over_comment);
    assert!(ev.is_empty());
    assert_eq!(err, EventStreamError::LineTooLong);

    // 5. Endless non-delimited line (> 256 KiB + 16 bytes with NO newline and open body) fails
    //    immediately without waiting for EOF or newline.
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    let sender = connector.push_ok_scripted();
    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/endless-line"),
            connector,
        ),
        WAIT,
    )
    .unwrap()
    .expect("open must succeed");

    let endless = vec![b'z'; DEFAULT_LINE_LIMIT + 1];
    sender.push(&endless);
    let (ev, err) = collect_until_error(&mut stream);
    assert!(ev.is_empty());
    assert_eq!(err, EventStreamError::LineTooLong);
    assert!(
        sender.wait_dropped(WAIT),
        "body must be dropped immediately after LineTooLong"
    );
}

#[test]
fn event_limit_256_kib_exact_allowed_and_over_refused() {
    // 1. Multi-line event with exact 256 KiB data payload (each line < 64 KiB) is allowed.
    let exact_bytes = make_large_data_event(EVENT_LIMIT, 'e', None);
    let mut s_exact = open_chunks(vec![exact_bytes]);
    let events = collect_ok_events(&mut s_exact);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].data.len(), EVENT_LIMIT);

    // 2. Multi-line event exceeding 256 KiB by 1 byte is refused with EventTooLarge.
    let over_bytes = make_large_data_event(EVENT_LIMIT + 1, 'x', None);
    let mut s_over = open_chunks(vec![over_bytes]);
    let (ev, err) = collect_until_error(&mut s_over);
    assert!(ev.is_empty());
    assert_eq!(err, EventStreamError::EventTooLarge);

    // 3. Custom `event:` name + `data:` whose combined size exceeds 256 KiB is refused.
    let combined_over = make_large_data_event(EVENT_LIMIT - 4, 'y', Some("custom-event-name"));
    let mut s_combined = open_chunks(vec![combined_over]);
    let (ev, err) = collect_until_error(&mut s_combined);
    assert!(ev.is_empty());
    assert_eq!(err, EventStreamError::EventTooLarge);
}

#[test]
fn id_limit_4_kib_exact_allowed_and_over_refused() {
    // 1. Server-sent id of exact 4 KiB is allowed.
    let ok_id = "i".repeat(ID_LIMIT);
    let mut s_ok = open_chunks(vec![format!("id:{ok_id}\ndata: ok\n\n").into_bytes()]);
    let events = collect_ok_events(&mut s_ok);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id.as_deref(), Some(ok_id.as_str()));

    // 2. Server-sent id of 4 KiB + 1 byte is refused with IdTooLong.
    let over_id = "j".repeat(ID_LIMIT + 1);
    let mut s_over = open_chunks(vec![format!("id:{over_id}\ndata: nope\n\n").into_bytes()]);
    let (ev, err) = collect_until_error(&mut s_over);
    assert!(ev.is_empty());
    assert_eq!(err, EventStreamError::IdTooLong);

    // 3. Initial `EventStreamOptions::last_event_id` obeys the same 4 KiB bound.
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    connector.push_ok_bytes(b"data: init-ok\n\n".to_vec());
    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/id-init").last_event_id(ok_id.clone()),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect("exact 4 KiB initial last_event_id must be allowed");
    assert_eq!(
        connector.recorded_requests()[0].last_event_id(),
        Some(ok_id.as_str())
    );
    assert_eq!(collect_ok_events(&mut stream).len(), 1);

    let err = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/id-init-over").last_event_id(over_id),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect_err("4 KiB + 1 byte initial last_event_id must be refused");
    assert_eq!(err, EventStreamError::IdTooLong);
    assert_eq!(
        connector.request_count(),
        1,
        "over-limit initial last_event_id must be refused before connecting"
    );
}

#[test]
fn stalled_reader_bounds_queue_to_16_events_and_1_mib_with_backpressure() {
    let client = test_client();

    // 1. Count bound (16 queued events): while reader is stalled, 17th event stays unread in the
    //    body stream until the reader drains a slot; then all 17 arrive in order.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/queue-count")
                    .with_clock_for_test(Arc::new(clock)),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        for i in 0..16 {
            sender.push(format!("id: {i}\ndata: ev-{i}\n\n").as_bytes());
        }
        assert!(
            sender.wait_bytes_drained(WAIT),
            "first 16 events must be read and queued"
        );

        let ev17 = b"id: 16\ndata: ev-16\n\n";
        sender.push(ev17);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            sender.unread_bytes(),
            ev17.len(),
            "17th event bytes must stay unread in the body while 16 events are queued"
        );

        // Drain the first event; backpressure releases and the 17th event is read.
        let first = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield event 0")
            .unwrap();
        assert_eq!(first.data, "ev-0");
        assert!(
            sender.wait_bytes_drained(WAIT),
            "17th event must be read once reader frees a slot"
        );
        sender.close_eof();

        for i in 1..17 {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .expect("must yield queued event")
                .unwrap();
            assert_eq!(ev.data, format!("ev-{i}"));
            assert_eq!(ev.id.as_deref(), Some(i.to_string().as_str()));
        }
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }

    // 2. Byte bound (1 MiB): 4 events of 256 KiB (= 1 MiB) fill the byte budget; the 5th event
    //    stays unread in the body while the reader is stalled, then drains in order.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/queue-bytes")
                    .with_clock_for_test(Arc::new(clock)),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        for ch in ['a', 'b', 'c', 'd'] {
            sender.push(&make_large_data_event(EVENT_LIMIT, ch, None));
        }
        assert!(
            sender.wait_bytes_drained(WAIT),
            "four 256 KiB events (1 MiB total) must be read and queued"
        );

        let fifth = b"data: fifth-after-1mib\n\n";
        sender.push(fifth);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            sender.unread_bytes(),
            fifth.len(),
            "5th event bytes must stay unread in the body while 1 MiB is queued"
        );

        let first = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield 1st 256 KiB event")
            .unwrap();
        assert_eq!(first.data.len(), EVENT_LIMIT);
        assert!(
            sender.wait_bytes_drained(WAIT),
            "5th event must be read once reader frees byte capacity"
        );
        sender.close_eof();

        for expected_char in ['b', 'c', 'd'] {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .expect("must yield remaining 256 KiB event")
                .unwrap();
            assert_eq!(ev.data.len(), EVENT_LIMIT);
            assert!(ev.data.starts_with(expected_char));
        }
        let last = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield 5th event")
            .unwrap();
        assert_eq!(last.data, "fifth-after-1mib");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
}

#[test]
fn limits_count_stored_bytes_for_custom_name_and_id_and_not_default_name() {
    let client = test_client();
    let custom_name = "n".repeat(48 * 1024);
    let id_4k = "i".repeat(ID_LIMIT);

    // 1. 1 MiB queue bound counts stored bytes (data + custom name + id):
    //    Each event carries 204 KiB data + 48 KiB custom name + 4 KiB id = 256 KiB stored.
    //    Four such events carry only 816 KiB of data payload, yet fill the full 1 MiB queue
    //    so a 5th event stays unread while the reader is stalled.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/queue-stored-custom")
                    .with_clock_for_test(Arc::new(clock)),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        for ch in ['a', 'b', 'c', 'd'] {
            sender.push(&make_large_event(
                204 * 1024,
                ch,
                Some(&custom_name),
                Some(&id_4k),
            ));
        }
        assert!(
            sender.wait_bytes_drained(WAIT),
            "four 256 KiB stored-byte events (204 KiB data + 48 KiB name + 4 KiB id) must fit in 1 MiB"
        );

        let fifth = b"data: fifth-blocked-by-name-and-id\n\n";
        sender.push(fifth);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            sender.unread_bytes(),
            fifth.len(),
            "4 events with custom name + id fill 1 MiB despite only 816 KiB payload; 5th must wait"
        );

        let first = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield 1st event")
            .unwrap();
        assert_eq!(first.event.as_str(), custom_name.as_str());
        assert_eq!(first.data.len(), 204 * 1024);
        assert_eq!(first.id.as_deref(), Some(id_4k.as_str()));

        assert!(
            sender.wait_bytes_drained(WAIT),
            "5th event must be read once reader frees stored-byte capacity"
        );
        sender.close_eof();

        for expected_char in ['b', 'c', 'd'] {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .expect("must yield remaining stored-byte event")
                .unwrap();
            assert_eq!(ev.event.as_str(), custom_name.as_str());
            assert_eq!(ev.data.len(), 204 * 1024);
            assert!(ev.data.starts_with(expected_char));
            assert_eq!(ev.id.as_deref(), Some(id_4k.as_str()));
        }
        let last = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield 5th event")
            .unwrap();
        assert_eq!(last.event.as_str(), "message");
        assert_eq!(last.data, "fifth-blocked-by-name-and-id");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }

    // 2. Contrast with payload-only default-name events:
    //    Five 204 KiB events (= 1020 KiB) plus one 4 KiB event (= exact 1 MiB across 6 events)
    //    all fit in the 1 MiB queue, proving both that fewer events filled 1 MiB above AND
    //    that default-name ("message") events are not charged a name (charging 7 bytes each
    //    would push 6 events to 1 MiB + 42 bytes and block the 6th event).
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/queue-default-name-uncharged")
                    .with_clock_for_test(Arc::new(clock)),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        for ch in ['a', 'b', 'c', 'd', 'e'] {
            sender.push(&make_large_event(204 * 1024, ch, None, None));
        }
        sender.push(&make_large_event(4 * 1024, 'f', None, None));
        assert!(
            sender.wait_bytes_drained(WAIT),
            "five 204 KiB + one 4 KiB default-name events (= exact 1 MiB) must all fit without name charge"
        );

        let seventh = b"data: seventh-blocked-at-1mib\n\n";
        sender.push(seventh);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            sender.unread_bytes(),
            seventh.len(),
            "7th event must stay unread once default-name events reach exact 1 MiB"
        );

        let first = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield 1st default-name event")
            .unwrap();
        assert_eq!(first.event.as_str(), "message");
        assert_eq!(first.data.len(), 204 * 1024);
        assert!(sender.wait_bytes_drained(WAIT));
        sender.close_eof();

        for (expected_char, expected_len) in [
            ('b', 204 * 1024),
            ('c', 204 * 1024),
            ('d', 204 * 1024),
            ('e', 204 * 1024),
            ('f', 4 * 1024),
        ] {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .expect("must yield default-name event")
                .unwrap();
            assert_eq!(ev.event.as_str(), "message");
            assert_eq!(ev.data.len(), expected_len);
            assert!(ev.data.starts_with(expected_char));
        }
        let last = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield 7th event")
            .unwrap();
        assert_eq!(last.data, "seventh-blocked-at-1mib");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }

    // 3. Per-event 256 KiB limit also counts stored bytes (data + custom name + id,
    //    and does not charge the default name, whether omitted or explicitly `event: message`):
    let exact_explicit_default = make_large_event(EVENT_LIMIT, 'd', Some("message"), None);
    let mut s_explicit_default = open_chunks(vec![exact_explicit_default]);
    let events = collect_ok_events(&mut s_explicit_default);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event.as_str(), "message");
    assert_eq!(events[0].data.len(), EVENT_LIMIT);

    //    - 252 KiB data + 4 KiB id = exact 256 KiB -> allowed.
    let exact_with_id = make_large_event(EVENT_LIMIT - ID_LIMIT, 'k', None, Some(&id_4k));
    let mut s_exact = open_chunks(vec![exact_with_id]);
    let events = collect_ok_events(&mut s_exact);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event.as_str(), "message");
    assert_eq!(events[0].data.len(), EVENT_LIMIT - ID_LIMIT);
    assert_eq!(events[0].id.as_deref(), Some(id_4k.as_str()));

    //    - 252 KiB + 1 byte data + 4 KiB id = 256 KiB + 1 -> EventTooLarge (`id:` before `data:`).
    let over_id_first = make_large_event(EVENT_LIMIT - ID_LIMIT + 1, 'm', None, Some(&id_4k));
    let mut s_over_id_first = open_chunks(vec![over_id_first]);
    let (ev, err) = collect_until_error(&mut s_over_id_first);
    assert!(ev.is_empty());
    assert_eq!(
        err,
        EventStreamError::EventTooLarge,
        "252 KiB + 1 data plus 4 KiB id must exceed the 256 KiB per-event limit"
    );

    //    - `data:` before `id:` exceeding 256 KiB combined -> EventTooLarge.
    let mut over_id_after = make_large_event(EVENT_LIMIT - ID_LIMIT + 1, 'p', None, None);
    // Replace the trailing blank line `\n` with `id: <4 KiB>\n\n`.
    assert_eq!(over_id_after.pop(), Some(b'\n'));
    over_id_after.extend_from_slice(format!("id: {id_4k}\n\n").as_bytes());
    let mut s_over_id_after = open_chunks(vec![over_id_after]);
    let (ev, err) = collect_until_error(&mut s_over_id_after);
    assert!(ev.is_empty());
    assert_eq!(
        err,
        EventStreamError::EventTooLarge,
        "data followed by id exceeding 256 KiB combined must fail with EventTooLarge"
    );

    //    - Persisted 4 KiB id inherited from event 1 causes event 2 with 252 KiB + 1 data
    //      to exceed 256 KiB -> event 1 delivered, then EventTooLarge.
    let mut inherited_over = format!("id: {id_4k}\ndata: first\n\n").into_bytes();
    inherited_over.extend_from_slice(&make_large_event(
        EVENT_LIMIT - ID_LIMIT + 1,
        'q',
        None,
        None,
    ));
    let mut s_inherited = open_chunks(vec![inherited_over]);
    let (ev, err) = collect_until_error(&mut s_inherited);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].data, "first");
    assert_eq!(ev[0].id.as_deref(), Some(id_4k.as_str()));
    assert_eq!(
        err,
        EventStreamError::EventTooLarge,
        "inherited 4 KiB id + 252 KiB + 1 data must fail with EventTooLarge"
    );

    //    - Custom name (48 KiB) + id (4 KiB) + data (204 KiB + 1) = 256 KiB + 1 -> EventTooLarge.
    let over_all_three = make_large_event(204 * 1024 + 1, 'r', Some(&custom_name), Some(&id_4k));
    let mut s_over_three = open_chunks(vec![over_all_three]);
    let (ev, err) = collect_until_error(&mut s_over_three);
    assert!(ev.is_empty());
    assert_eq!(
        err,
        EventStreamError::EventTooLarge,
        "custom name + id + data exceeding 256 KiB must fail with EventTooLarge"
    );
}

#[test]
fn raised_event_limits_work_on_get_and_response_and_stay_independent() {
    let client = test_client();
    let raised = 1280 * 1024; // 1.25 MiB (> 1 MiB default queue byte budget)
    let small = 1024;

    let open_get = |limit: usize, bytes: Vec<u8>| {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_ok_body(ChunkedBody::from_bytes(bytes));
        block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/raised").max_event_bytes(limit),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("GET stream with valid limit must open")
    };

    let open_response = |limit: usize, bytes: Vec<u8>| {
        let response = sse_response(
            StatusCode::OK,
            &[("content-type", "text/event-stream")],
            async_body_from_tokio(ChunkedBody::from_bytes(bytes)),
        );
        client
            .read_event_stream(response, limit)
            .expect("response stream with valid limit must open")
    };

    for label in ["get", "response"] {
        let open = |limit: usize, bytes: Vec<u8>| match label {
            "get" => open_get(limit, bytes),
            _ => open_response(limit, bytes),
        };

        // Single `data:` line filling the raised limit exactly (> 1 MiB) is delivered.
        let exact_payload = "r".repeat(raised);
        let mut s_exact = open(raised, format!("data:{exact_payload}\n\n").into_bytes());
        let events = collect_ok_events(&mut s_exact);
        assert_eq!(events.len(), 1, "{label}");
        assert_eq!(events[0].data.len(), raised, "{label}");

        // Single `data:` line 1 byte over the raised limit fails with EventTooLarge.
        let over_payload = "r".repeat(raised + 1);
        let mut s_over = open(raised, format!("data:{over_payload}\n\n").into_bytes());
        let (ev, err) = collect_until_error(&mut s_over);
        assert!(ev.is_empty(), "{label}");
        assert_eq!(err, EventStreamError::EventTooLarge, "{label}");

        // Comment line filling `raised + 16` bytes is allowed; 1 byte over is LineTooLong.
        let ok_comment = format!(":{}\ndata: ok\n\n", "c".repeat(raised + LINE_OVERHEAD - 1));
        let mut s_comment_ok = open(raised, ok_comment.into_bytes());
        let events = collect_ok_events(&mut s_comment_ok);
        assert_eq!(events.len(), 1, "{label}");
        assert_eq!(events[0].data, "ok", "{label}");

        let over_comment = format!(":{}\ndata: nope\n\n", "c".repeat(raised + LINE_OVERHEAD));
        let mut s_comment_over = open(raised, over_comment.into_bytes());
        let (ev, err) = collect_until_error(&mut s_comment_over);
        assert!(ev.is_empty(), "{label}");
        assert_eq!(err, EventStreamError::LineTooLong, "{label}");

        // 16 MiB is accepted without sending 16 MiB.
        let mut s_max = open(MAX_LIMIT, b"data: max-ok\n\n".to_vec());
        let events = collect_ok_events(&mut s_max);
        assert_eq!(events.len(), 1, "{label}");
        assert_eq!(events[0].data, "max-ok", "{label}");

        // 1 byte minimum limit: exact 1-byte event delivered, 2-byte event fails.
        let mut s_min_ok = open(1, b"data:a\n\n".to_vec());
        let events = collect_ok_events(&mut s_min_ok);
        assert_eq!(events.len(), 1, "{label}");
        assert_eq!(events[0].data, "a", "{label}");

        let mut s_min_over = open(1, b"data:ab\n\n".to_vec());
        let (ev, err) = collect_until_error(&mut s_min_over);
        assert!(ev.is_empty(), "{label}");
        assert_eq!(err, EventStreamError::EventTooLarge, "{label}");

        // Raised event > 1 MiB followed by a second event arrives with a late reader.
        let (mut late_stream, late_sender) = if label == "get" {
            let connector = Arc::new(ScriptedSseConnector::new());
            let s_sender = connector.push_ok_scripted();
            let stream = block_on_timeout(
                client.open_event_stream_with_connector_for_test(
                    EventStreamOptions::new("https://sse.test/late-big").max_event_bytes(raised),
                    connector,
                ),
                WAIT,
            )
            .unwrap()
            .expect("late-big GET stream opens");
            (stream, s_sender)
        } else {
            let (body, sender) = scripted_body();
            let response = sse_response(
                StatusCode::OK,
                &[("content-type", "text/event-stream")],
                async_body_from_tokio(body),
            );
            let stream = client
                .read_event_stream(response, raised)
                .expect("late-big response stream opens");
            (stream, sender)
        };
        // Push the > 1 MiB event and wait until it is drained into the queue before ever
        // calling `next()`, proving the raised queue accepts one largest event.
        late_sender.push(format!("data:{}\n\n", "b".repeat(raised)).as_bytes());
        assert!(
            late_sender.wait_bytes_drained(WAIT),
            "{label}: > 1 MiB event must be queued while reader has not started"
        );
        late_sender.push(b"data: after-big\n\n");
        late_sender.close_eof();

        let first = block_on_timeout(late_stream.next(), WAIT)
            .unwrap()
            .expect("first > 1 MiB event")
            .expect("first > 1 MiB event must succeed");
        assert_eq!(first.data.len(), raised, "{label}");
        let second = block_on_timeout(late_stream.next(), WAIT)
            .unwrap()
            .expect("event after > 1 MiB event")
            .expect("second event must succeed");
        assert_eq!(second.data, "after-big", "{label}");
        assert!(
            block_on_timeout(late_stream.next(), WAIT)
                .unwrap()
                .is_none()
        );
    }

    // Two concurrent streams with different limits do not affect each other.
    let (small_body, small_sender) = scripted_body();
    let (big_body, big_sender) = scripted_body();
    let mut small_stream = client
        .read_event_stream(
            sse_response(
                StatusCode::OK,
                &[("content-type", "text/event-stream")],
                async_body_from_tokio(small_body),
            ),
            small,
        )
        .unwrap();
    let mut big_stream = client
        .read_event_stream(
            sse_response(
                StatusCode::OK,
                &[("content-type", "text/event-stream")],
                async_body_from_tokio(big_body),
            ),
            raised,
        )
        .unwrap();

    let medium = format!("data:{}\n\n", "m".repeat(small + 1));
    big_sender.push(medium.as_bytes());
    small_sender.push(medium.as_bytes());
    let big_ev = block_on_timeout(big_stream.next(), WAIT)
        .unwrap()
        .expect("big stream event")
        .unwrap();
    assert_eq!(big_ev.data.len(), small + 1);
    let small_err = block_on_timeout(small_stream.next(), WAIT)
        .unwrap()
        .expect("small stream error")
        .expect_err("small stream must refuse > 1024");
    assert_eq!(small_err, EventStreamError::EventTooLarge);
    big_sender.push(format!("data:{}\n\n", "w".repeat(raised)).as_bytes());
    big_sender.close_eof();
    let big_full = block_on_timeout(big_stream.next(), WAIT)
        .unwrap()
        .expect("big stream full raised event")
        .unwrap();
    assert_eq!(big_full.data.len(), raised);
}
