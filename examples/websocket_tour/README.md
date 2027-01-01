# WebSocket tour

This tour exercises `websocket` (#69): the upgrade (part A), the WebSocket client (part B), server-sent events (part C), and their lifetime and logging (part D).

In `cargo run -p yard dev` it is the **WebSocket** tab: open it from the Tours list, or with **Tours: Open WebSocket** in the command palette. It does nothing until its tab is first selected. `WEBSOCKET_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "WebSocket". An unknown case logs a `WARN` and draws nothing.

Its server listens on a loopback address the system chooses, only while the card is shown, and the tour's loopback capability reaches only that address. Nothing leaves the machine; no proxy setting is used for it.

## Running it

```sh
WEBSOCKET_TOUR=<case> YARD_LIFECYCLE=trace YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `echo` | Press "Connect", then "Send text" and "Send binary", then "Close". | The card shows Connected, then each reply (the text, and the binary length), then Closed with code 1000. The trace has one `websocket-connection` group ending with `result = closed` and `close_code = 1000`; messages and frames at `trace` with direction and kind only; no message text anywhere. |
| `events` | Press "Subscribe". | Two events arrive (one with two lines of data; a comment is skipped). The server ends the first response; the stream reconnects and resumes from the last id; then the server answers 204 and the card shows Ended. The trace has one `sse-stream` group with two `sse-connect` attempts and `result = ended`; no id, event name, or data in any line. |
| `post` | Press "Ask". | The question goes out in an ordinary `POST`; its response is read as events, and the answer grows on the card, a piece about every 300 ms, until "Stream ended." The trace has one `http-request` group and one `sse-stream` group with `result = ended`, and no `sse-connect`, since a response that was already sent is not asked for again. |
| `limits` | Press "Send an oversized frame" and "Send an oversized line". | The WebSocket ends with a typed reason (message too large) and the SSE stream ends with a typed reason (line too long); each is exactly one `WARN` with a fixed reason, no `ERROR`. |
| `disconnect` | Press "Connect both", then "Stop the server". Then press "Close the card" while SSE is waiting to retry. | The WebSocket ends with a typed error (`result = failed`). SSE retries a bounded number of times with growing delays, shown on the card; closing the card cancels the wait at once (`result = cancelled`). |
