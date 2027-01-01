# websocket: WebSocket and server-sent events over YARD's HTTP client

<p><img src="../images/tours/websocket_tour.gif" alt="Websocket: Connect to the local echo server, send text and close the connection." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>WebSocket</b>: Connect to the local echo server, send text and close the connection.</sub></p>

Chat, live dashboards, and sync need a connection that stays open: a WebSocket for both directions, or server-sent events (SSE) for a stream from the server. YARD's HTTP client reads finite bodies; an extension that needs a live connection today must build its own, outside YARD's TLS and proxy settings and without its logging. `websocket` adds a WebSocket client and an SSE client to `yard_http`, through the same client and routes, logged as HTTP is, with a fake for tests.

The research behind this contract is kept by the lead. Its sources:
- YARD's `yard_http` (the shared client, TLS, proxies including SOCKS, `read_limited`, the `http-request` group and its scrubbing), the images loader (its URL rules and loopback test), and `background-jobs`;
- Zed at the pin: the pinned `reqwest` fork (`Response::upgrade`, streaming bodies), `reqwest_client` and its Tokio runtime, the collab client's reconnect and keep-alive, and the SSE parsing in its model providers and context servers, as design only where GPL;
- `tokio-tungstenite` 0.29 and `tungstenite` 0.29 (MIT and MIT OR Apache-2.0); RFC 6455; the WHATWG server-sent events specification;
- Tauri's WebSocket plugin, Qt `QWebSocket`, .NET `ClientWebSocket`, Flutter `web_socket_channel`, and the browser `WebSocket` and `EventSource`.

## How it connects

- **Same client, same routes.** Both protocols go through the extension's `ext.http_client(cx)`: the same settings, TLS verification, HTTP and HTTPS proxies (`CONNECT`), and SOCKS. A WebSocket is an HTTP/1.1 upgrade through the pinned `reqwest` fork, on a client profile built from the same settings with HTTP/1.1 only and no redirects; `tungstenite` does the framing after it. YARD checks the handshake itself (status 101, `Upgrade` and `Connection`, the exact `Sec-WebSocket-Accept`, no extension or subprotocol it did not ask for). SSE is a streaming GET on the normal client.
- **New dependency:** `tokio-tungstenite` 0.29 (with `tungstenite` 0.29), with no TLS backend of its own. SSE uses a small parser in YARD, bounded, after the WHATWG grammar.
- **URLs:** `wss:` and `https:` only; a host, no credentials, no fragment, no control characters, at most 8 KiB. The scheme is followed directly by `//`, and a URL that the URL parser reads as carrying a user name or password is refused, whatever its raw text looks like; all of this is checked before any route is chosen. Redirects are refused. A plain `ws:` or `http:` URL is allowed only by a test and tour capability tied to one exact loopback address and port.
- **Headers:** the application may set `Authorization`, its own headers, and subprotocols, at most 16 KiB in all; `Host`, `Cookie`, `Proxy-Authorization`, hop-by-hop headers, and the WebSocket handshake headers are refused. SSE's `Last-Event-ID` is set only through its option, and counts toward the 16 KiB, checked again before every reconnect.
- **Proxy settings** apply to new connections and to SSE reconnects; an open connection keeps its route until it closes.
- **Handshake, exactly:** one `Upgrade` field whose value is `websocket` (any case) and nothing else; `Connection` is a token list that contains `upgrade`. The upgrade profile offers only HTTP/1.1 in TLS (ALPN `http/1.1`), set on its own copy of the shared TLS configuration, so the shared client is never changed.
- **The loopback capability** connects directly to its one address and port, never through a proxy, whatever the settings say. Its test trust root (a certificate the test or tour made) is honoured only for that address and only on the upgrade profile; every other connection, and every ordinary client, keeps the platform's verifier unchanged.
- **Several routes:** when the system answers with more than one route (`PROXY a; PROXY b; DIRECT`), a stream tries them in order, as an ordinary request does. The next one is tried only when the failure came before the server was reached: a `Proxy` failure, or a server that a `DIRECT` route could not connect to. A TLS failure, a response, or a refused handshake ends the walk. `DIRECT` is used only when the system offers it. The 10 seconds to open cover all routes together; each route that is not the last has a share of what is left to accept a connection, so a silent first proxy does not use it up. When every route failed, the error is the last one's. A route given up is one `WARN` with a fixed text, without a host or an address.
- **Errors say what failed:** `Proxy` only when the proxy itself refused or could not be reached; a TLS failure after a tunnel is `Tls`; the open deadline is `Timeout`; anything else is `Transport`. YARD does not guess the route the system chose. The pinned connector does not say at which step a failure happened, so a TLS failure to an `https:` proxy counts as `Tls`, a proxy that resets the connection during `CONNECT` as `Transport`, and a 407 in an HTTP/1.0 answer as a refused tunnel.
- **Cancel:** dropping the open stops every step YARD controls; a system name lookup already started may finish, but no connection is opened after the cancel.

## WebSocket

- `http.connect_websocket(options).await` returns a connection: `send_text`, `send_binary`, a receiver of messages, and `close(code, reason)`. A send means written to the socket, not delivered. A close has a valid code and a reason of at most 123 bytes; the peer's close code and reason come back to the owner as the last event, and a broken connection as a typed error.
- **Limits:** 1 MiB per message, sent or received, and per frame; `max_message_bytes(n)` on the options changes it for one connection, from 1 byte to 16 MiB. Any other value is refused (`InvalidLimit`) before a connection is opened. At most 16 messages and twice the largest message (2 MiB by default) are queued each way. A full send queue refuses with `QueueFull`; a reader that does not read for 10 seconds ends the connection.
- **Timeouts:** 10 seconds to open (route, connect, TLS, and upgrade), 10 seconds for a stalled write, 2 seconds for a close. After 30 seconds without input YARD sends a ping and expects a pong within 10 seconds; quiet healthy connections live on.
- **Backpressure:** when the receive queue is full, YARD stops reading from the socket; a message being assembled counts toward the queue's limits. Beyond the queue, YARD holds at most one frame being read (as large as the largest message), and a fragmented message that would pass the message limit ends the connection at the header of the frame that would pass it.
- **Peer close:** an invalid close code from the peer, whoever closed first, is a `Protocol` error, never a close event. A valid close from the peer is delivered as the last event even when YARD's reply cannot be written.
- **Ping:** each ping carries a fresh unpredictable token and counts as answered only by a pong after it was written; the close deadline (2 s) counts from the `close()` call, and every deadline, the open's included, is measured on the same clock.
- **Close and pong:** a close the peer never answers ends after 2 seconds and still counts as closed by the owner (`result = closed`). A pong that does not answer the pending ping is ignored, as RFC 6455 says for unsolicited pongs, so the pong deadline still applies.
- **No reconnect:** one connection per call. Reconnecting, logging in again, and resubscribing are the extension's; YARD never resends.

## Server-sent events

- `http.open_event_stream(options).await` returns a stream of events (`event`, `data`, `id`) and `close()`; an optional last event id resumes.
- **Format:** status 200 and `text/event-stream`; 204 ends the stream. UTF-8 (one leading BOM dropped, invalid bytes replaced), CR, LF, and CRLF split anywhere, comments, multi-line data, `id` and `retry` as the WHATWG grammar says; an unfinished event at the end is dropped.
- **Limits:** 256 KiB per event; `max_event_bytes(n)` on the options changes it for one stream, from 1 byte to 16 MiB. Any other value is refused (`InvalidLimit`) before a connection is opened. The size counts every byte an event keeps (data, its name when not the default, its id); the default name is not stored per event. A line, a comment included, may be 16 bytes longer than an event, for its field name. An id has at most 4 KiB, since it goes back as a header. At most 16 events are queued, and at most 1 MiB, or one event of the largest size when that is more.
- **Idle:** 90 seconds without a byte ends the attempt (comments count); the owner can change or turn this off for streams that are quiet on purpose.
- **Backpressure:** a reader that does not keep up pauses the stream (YARD stops reading the body); there is no stalled-reader timeout, the idle timeout aside.
- **Reconnect** is off by default. When the owner turns it on, YARD reconnects after an end of stream, a network error, a timeout, a 429, or a 5xx, waiting the server's `retry` or 3 seconds (kept between 250 ms and 60 s) with backoff up to 60 seconds, and sends the last event id. Up to a fifth of the delay is added as jitter after that limit (at most 72 seconds), so clients do not all come back at once. A proxy that cannot be reached or does not open the tunnel, system proxy settings that give no answer, and a connection that closes during the TLS handshake are temporary too: a laptop that wakes before its VPN finds its stream again. It stops on 204, a TLS failure (certificate, version, alert), a proxy that asks for a login, an invalid proxy setting, a wrong content type, any other refusal, or `close()`. Events already received are delivered in order before a reconnect. With reconnect on, a first attempt that fails in a way that reconnects is retried inside the open; dropping the open cancels it.
  - `reconnect_limit(n)` gives up after `n` reconnects in a row with no event between them, and the stream ends with the last failure (or as an end of stream, when that was the last thing). An event starts the count and the delay again. `0` never reconnects; without it there is no limit.
  - `on_reconnect(f)` is called once before each wait, with the delay that is really waited, also while the first connection is being opened; it is the place to tell the user when the next try is. It is not called when the stream gives up or is closed.

## Events from any response

`open_event_stream` sends a GET. An API that answers another request with events (a language model that answers a POST, for example) is read from its response:

```rust
let response = http.send(request).await?;
let mut events = http.read_event_stream(response, 1 << 20)?; // at most 1 MiB per event
while let Some(event) = events.next().await { /* … */ }
```

- **The request is the application's.** It is sent with the ordinary client, with its method, body, headers, redirects, and total timeout, which covers the events too. `read_event_stream` sends nothing, never reconnects, and never repeats a request: whether a POST may be sent again is the application's decision. A `retry` from the server is ignored; ids are given with their events.
- **The response** follows the rules above: status 200 and `text/event-stream`; 204 is a stream that has ended; any other status or type is refused at once, with the same errors as a GET. An application that wants the text of an error answer looks at `response.status()` first.
- **The largest event** is the second argument, with the limits above.
- **Idle time** is the request's: 60 seconds without a byte by default, changed or turned off with `yard_http::BodyIdleTimeout` ([http-client](./http-client.md)). The reader has no timer of its own.
- **Everything else is the same `EventStream`:** the queue and its backpressure, `close()`, and the owner: the stream ends with the client's window or with the application, and dropping it, or ending it in any other way, drops the response.

## Lifetime

- A connection belongs to its owner: dropping it, or `close()`, ends it; a window's connections (opened through `ext.http_client_for_window(window, cx)`) end with the window, as `cancelled`; an application's live on as the application does. Committed quit ends all of them within GPUI's shutdown time.
- **Installed explicitly:** the window ownership and the quit ending are installed by the review entry point (by startup once promoted); without them, `http_client_for_window` gives a client whose opens are refused as unavailable, with one `WARN`, and installs nothing itself.
- **No pooled leftovers:** SSE runs on its own transport with the same route and TLS rules but no connection pool, so an ended stream leaves no socket behind; finite requests keep their pool.
- **What may outlive a stream:** only a system name lookup already running, or the shared client being prepared for everyone; nothing that belongs to the stream.
- A standing connection is not a background job and does not hold quit; a finite job may use one and cancel it with the job.
- **Runtime:** every network step, a SOCKS hostname lookup included, runs on YARD's HTTP runtime, whatever executor polls the open.
- Sleep and offline need no special handling: the timeouts above end a dead connection; SSE reconnects if asked to.

## Logging

| Group | When |
|---|---|
| `websocket-connection{caller, host}` | a WebSocket opens and lives, until it ends; it ends with a `debug` line carrying `result` (`closed`, `peer-closed`, `failed`, `refused`, `cancelled`) and the close code |
| `sse-stream{caller, host}` | an SSE subscription lives, until it ends; each attempt is a child `sse-connect{attempt}`; it ends with a `debug` line carrying `result` (`ended` by the server, `closed` by the owner, `failed`, `refused`, `cancelled`). For a response the application gives, there is no `host` and no `sse-connect`: its `http-request` group has them |

Messages, frames (each continuation frame too), pings, and events log at `trace` with only their direction and type. The public message types print without their content (`Debug` shows the kind and size only). Expected refusals are an `info` with a fixed reason; a transport failure is one sanitized `WARN`. A body that fails or goes silent while `read_event_stream` reads it is reported once, by its `http-request` group. A server that breaks a limit (an oversized frame, message, line, event, or id) is a handled problem: one sanitized `WARN` with a fixed reason. An option the application gives that breaks a rule (an over-long last event id, for example) is a refusal: an `info`. No URL path or query, header, event id, event name, data, message content, close reason, or raw error appears in any line; `tungstenite`'s own logs, and the TLS verifier's (which carry the raw certificate error), are filtered as HTTP's are, so a refused certificate is exactly one sanitized `WARN` and no `ERROR`. The host is logged as `http-request` logs it today.

## Tests

- **Upgrade:** a real loopback HTTP/1.1 upgrade with a frame arriving with the 101; bad status, accept key, headers (an extra `Upgrade` token, a repeated `Upgrade` field), and subprotocol; refused redirects; cancel and the open deadline, including during route setup; TLS with a test trust root, refused without it (one `WARN`, no `ERROR`, through the production log filter), and the trust root ignored for any other address; the loopback capability never using a configured proxy; through loopback HTTP and HTTPS CONNECT and SOCKS proxies, with no direct fallback, `NO_PROXY` as the ordinary client treats it, and a tunnel followed by a TLS failure (`Tls`) or a silent origin (`Timeout`); an open connection keeping its route after the settings change; plain HTTP unchanged.
- **WebSocket:** a scripted peer with a fake clock: text and binary, both closes, close with a full queue, ping and pong (late or wrong), stalled reader and writer, over-limit and fragmented messages, owner drop, cancel racing close, no reconnect; one real loopback echo.
- **SSE:** every chunk split down to single bytes, BOM, multi-byte and invalid UTF-8, all line endings, comments, `event`/`data`/`id`/`retry`, empty and NUL ids, end before a blank line, over-limit lines and events, a stalled reader, idle; reconnect with its delays, `Last-Event-ID`, stops on 204 and refusals, cancel during connect, read, and wait; one real loopback stream that resumes.
- **Events from a response:** one POST answered with split events, exactly one request on every way out, the refusals, a failed and a silent body with one `WARN`, the queue, close, drop, window and application end; every limit at its edge, for the default and for a raised value, on all three readers.
- **Lifetime:** two window owners and an application owner, quit ending active and waiting connections, a settings change applying to the next open.
- **Logging,** in a file of its own with worker-thread capture, run 20 times, with planted URL paths, queries, headers, proxy credentials, ids, data, message text, and close reasons that must not appear.

### The test extension

`examples/websocket_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **WebSocket** tab, opened from the Tours list or with **Tours: Open WebSocket**; it does nothing until the tab is first selected, and `WEBSOCKET_TOUR=<case>` opens the tab on that case at startup. Its server listens on a loopback address chosen by the system and lives while the card is shown; the tour's capability reaches only that address. Nothing leaves the machine.

| Case | What it shows |
|---|---|
| `echo` | Connect, send a text and a binary message, show both replies, close with a code. |
| `events` | Two events with a comment and multi-line data; the server ends the first response, the stream resumes from the last id, then stops on 204. |
| `limits` | An over-limit WebSocket frame and an over-limit SSE line end their connections with a typed reason. |
| `disconnect` | The server stops while connected: the WebSocket ends; SSE retries a bounded number of times; closing the card cancels the wait. |

## Stages

Done. `yard_http/streams` (the upgrade, the WebSocket and SSE clients, the parser) and `yard_shell/http_streams` (window ownership and the quit ending) were written in `src/dev/` and promoted (`37f2b54`); production startup installs `install_http_streams`. The production parts it changed were stamped after review: `yard_http/client` (the shared route and TLS construction for the upgrade, the crate-private streaming hook and owner scope, parts A, C, and D), `yard_log/diagnostic_log` and `yard_log/lifecycle_trace` (filtering the TLS verifier's and `tungstenite`'s targets, parts A and B), and `yard_app/startup` (the installation at promotion). `yard_shell/http` did not change.

## Parts

- **A:** the upgrade: the profile, the handshake check, URL and header rules, the loopback capability.
- **B:** the WebSocket client.
- **C:** the SSE client and its parser.
- **D:** lifetime, logging, and the tour.

## Not in this slice

- WebSocket reconnect and resend, compression and other extensions, and HTTP/2 WebSockets.
- Browser-like redirects and cookies, a saved SSE position, and an offline queue.
- A visible job for standing connections, system sleep and reachability events, and more system proxy discovery.
