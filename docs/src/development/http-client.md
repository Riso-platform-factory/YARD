# http-client: one shared, logged HTTP client

<p><img src="../images/tours/http_tour.gif" alt="HTTP: fetch a local sample response served inside the recording" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>HTTP</b>: Fetch a local sample served in memory inside the recording, then read its successful status, byte count and elapsed time.</sub></p>

Today YARD's startup builds an HTTP client for `yard_update` with `ReqwestClient::user_agent`. That client trusts only the roots bundled with it, not the operating system's store, so it fails behind a corporate TLS-inspecting proxy. It ignores a proxy setting. It logs nothing on its own. And extensions have no client at all, so each would bring its own.

This slice gives the application one client:

- it trusts the system's root certificates;
- it honours the proxy;
- it logs every request without the user's data;
- `yard_update`, GPUI, and every extension share it.

The design follows Zed's `http_client`, `reqwest_client`, and `http_client_tls`, all Apache-2.0, read in the research for this slice (sources in the proposal). They are permissive, so they stay outside the GPL boundary.

## What an extension writes

```rust
let http = ext.http_client(cx);
let task = cx.background_spawn(async move {
    let response = http.get("https://api.example.com/items", AsyncBody::empty(), true).await?;
    let body = yard_http::read_limited(response, 1 << 20).await?; // at most 1 MiB
    anyhow::Ok(body)
});
```

- **`Extension::http_client(cx)`** returns the shared client, tagged with the extension's name for the logs. It implements Zed's `http_client::HttpClient`, which `yard_shell` re-exports with its request and body types, so an extension adds no HTTP dependency.
- **Requests run off the UI thread**, on the client's own runtime, as in Zed. Dropping the future cancels the request.
- **Defaults:**
  - **Timeouts:** connect 10 s; a request may set its own total timeout.
  - **A body that stops arriving:** after the headers, a wait of 60 seconds for the next bytes ends the read. Any byte starts the time again. It counts from a read that finds nothing to deliver, so a caller that is slow to take what has arrived is never cut off. A request changes this with the extension `yard_http::BodyIdleTimeout(Some(duration))`, or turns it off with `None`, for example for a long poll; it is kept over redirects. The read fails with `io::ErrorKind::TimedOut` and stays failed. Waiting for the headers has no limit of its own: a slow API may take minutes, and the total timeout covers it. SSE and WebSocket have their own idle rules ([websocket](./websocket.md)).
  - **Redirects:** up to 10. A redirect from `https` to `http` is refused.
  - **Schemes:** `http` and `https` are allowed. Any other is refused.
- **`yard_http::read_limited(response, max)`** reads a body up to a limit, and refuses a larger one.
- **Errors have a type.** Every error YARD makes for a request or its body is a `yard_http::HttpError`, reached with `error.downcast_ref::<HttpError>()` from the `anyhow::Error` of `send` and `read_limited`, and with `io::Error::get_ref` while a body is read. `kind()` says what happened; the text is for people, is fixed, carries no URL, and decides nothing.

  | `HttpErrorKind` | When |
  |---|---|
  | `Unavailable` | no client is installed, or it could not be initialized |
  | `Refused` | YARD's own rules refuse the request: its URL, its scheme, a redirect, or the redirect limit |
  | `Proxy` | the proxy setting is invalid, no proxy could be found for the request, or a SOCKS proxy could not be reached in time |
  | `Connect` | no connection to the server, or to an HTTP proxy, could be made; nothing was sent |
  | `Timeout` | the request's time limit ran out, or connecting took too long |
  | `Transport` | the connection failed after it was made |
  | `BodyRead` | the body broke off or stopped arriving |
  | `TooLarge` | `read_limited`'s limit |

## Trust and proxy

- **Certificates** come from the system's store through `rustls-platform-verifier`, as Zed's `http_client_tls` does: Security framework on macOS, CryptoAPI on Windows, the system bundle on Linux. A corporate root the user's system trusts is trusted.
- **Proxy:**
  - The new settings section `network` holds `proxy`, a URL (`http://`, `https://`, `socks5://`, `socks5h://`), as Zed's `proxy` setting does. A missing value, `null`, or an empty string means no proxy is set.
  - `network.no_proxy` names the hosts to reach without a proxy, as `NO_PROXY` does: entries separated by commas. An entry is a host name (it and its subdomains; a leading `.` or `*.` means the same), an IP address (IPv6 with or without brackets), a network in CIDR form, or `*` for every host. Case and a final dot do not matter, and an entry that is none of these matches nothing. A name with letters outside ASCII is written in its `xn--` form. Zed reads only the variable; a desktop user has no environment to edit, so YARD has the setting too.

    | Where the proxy comes from | Exceptions that apply |
    |---|---|
    | the administrator's `ProxyUrl` | none |
    | `network.proxy` | `network.no_proxy` and `NO_PROXY`, together |
    | the environment or the system | the same two, together, before the system is asked |

  - An excepted host is reached directly, and a SOCKS proxy's name is not looked up for it. This is decided for each request, each hop of a redirect, and each stream. Loopback is not an exception by itself.
  - Without it, the standard variables apply as `reqwest` reads them: `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`.
  - Without those, the system's proxy applies, read off the UI thread within the request's open deadline:
    - **macOS:** the HTTP, HTTPS, and SOCKS proxies and a PAC file or WPAD, through CFNetwork.
    - **Windows:** the same, through WinHTTP, with one WinHTTP session kept for the client's life so its auto-proxy cache applies. When "Automatically detect settings" finds no WPAD script, the manual proxy applies, else `DIRECT`, as Windows browsers do. An explicit PAC URL is authoritative: a PAC that cannot be downloaded or run fails closed. When the per-user settings cannot be read, the machine's WinHTTP default applies. Bypass entries follow Windows: exact host names, `*.domain` wildcards that do not match the domain itself, `*`, `<local>`, IP literals compared by value, separated by semicolons or spaces. A protocol map (`http=…;https=…;ftp=…`) with no entry for the request's scheme goes `DIRECT`.
    - **Linux:** the desktop's manual proxy settings, GNOME (`gsettings`) or KDE (`kioslaverc`). A KDE file without `ProxyType` means no proxy. On GNOME an HTTPS request takes the HTTPS proxy, then the HTTP proxy, then the SOCKS proxy; an HTTP request takes the HTTP proxy, then the SOCKS proxy; `use-same-proxy` is ignored. On KDE a request takes the proxy for its scheme, then the SOCKS proxy. A proxy with an empty host is not set. A KDE proxy URL without a port uses its scheme's default port, as today (port 80 for `http://`). A GNOME proxy with a host and an empty or `0` port, a KDE proxy with port `0`, an unparsable host, or a port out of range is set but invalid. GNOME reads `gsettings` first and KDE reads `kioslaverc` first; the other source is read only when the first is absent, and a first source that cannot be read fails closed. `kioslaverc` may start with a byte-order mark; lines starting with `#` are comments; spaces around `=` are ignored. Its `[$i]` (immutable) markers on the section or a key are read as if absent; any other bracketed suffix on a proxy key (a locale such as `[en]`, or another `[$…]` marker), in any order, makes the file unreadable. A KDE proxy value is a URL, optionally followed by one space and a port of digits only; anything else after the host, such as a path, a tab, or a second value, makes it invalid. In manual mode the first proxy in that order that is set applies; if it is invalid the request fails closed, and if none is set the request goes direct.
    
    On Linux, reading the desktop's settings starts a process, so one read serves the requests that come together: a request uses settings that were read less than 5 seconds ago, and a request that asks while they are being read waits for that read and takes its answer, a failure too. A failure is never kept for a later request. The proxy itself is chosen for each request, since its scheme and host decide. On macOS and Windows the system is asked for each request, redirect hop, and stream: a PAC script may answer by path, so YARD keeps no answer of its own. Windows keeps the downloaded script in the WinHTTP session, and lookups through that session run one after another.

    A SOCKS proxy is used with remote name resolution (`socks5h`). YARD runs no PAC JavaScript of its own: on Linux, a desktop set to a PAC file or automatic configuration fails closed with one `WARN` asking for `network.proxy`.
  - **An unusable system answer fails closed:** a resolver failure, an empty or invalid answer, a set but invalid desktop proxy, or desktop settings that exist but cannot be read (`gsettings` times out or fails, `kioslaverc` cannot be read) fail the request with a proxy error and one `WARN` per cause, never sending it direct. Each cause has its own text. Only an explicit `DIRECT` from the system, a manual mode with no proxy set for the request's scheme, or no proxy configured anywhere goes direct, with no `WARN`. On a GNOME or KDE desktop, no settings source (no `kioslaverc`, and no `gsettings` program or no `org.gnome.system.proxy` schema) is no proxy configured, except inside a Flatpak sandbox (`/.flatpak-info` exists), where the host's settings cannot be seen and the request fails closed.
  - A change to the section rebuilds the client for the next requests.
  - **An invalid `proxy` value fails closed:** an unparsable URL, another scheme, a username or password in the URL ([proxy-credentials](./proxy-credentials.md)), or a value that is not a string. The settings editor refuses these before writing them. Requests fail with a proxy error until it is fixed, and a `WARN` names the problem. Nothing goes out unproxied by mistake: an excepted host is refused too. A `no_proxy` that is not a string counts as no exceptions, with a `WARN`, and leaves `proxy` in force.
  - A SOCKS proxy's host name, set or from the environment, is resolved off the UI thread, at the request. Each resolved address is tried in order, and the first that accepts a connection is used. A failure fails that request, never sends it direct, and is tried again at the next one.
  - **When the system names more than one proxy,** the next one is tried after a failure, within the same time limit. `GET`, `HEAD`, `OPTIONS`, `TRACE`, `PUT`, and `DELETE` go on after any failure. Another method, such as `POST`, goes on only when nothing was sent (`Proxy` and `Connect`), since the server may already have acted on it. A body that is a stream is never sent twice.
  - A request's time limit covers building the connection too. Requests that arrive while one is being built for the same setting wait for it.
- **The user agent** is `<Name>/<version> (<os>; <arch>)`, from the product. The engine hardcodes no name.
- `network` is a section name an extension cannot take, like `yard` and `extensions`.

## Who uses it

- **`yard_log/diagnostic_log`** (production, changed): drops the HTTP stack's records below `WARN`.
- **The startup** builds the client from the product and the `network` section, and gives it to the shell and to GPUI (`cx.set_http_client`).
- **`yard_update`** gets the same client tagged `update`, instead of building its own. Its rules do not change: no redirect, HTTPS only (loopback allowed in tests), and its size and time limits.

## Logging

- **`http-configure{proxy, no_proxy_entries}`:** on start and on every change. `proxy` gives only the scheme, host, and port, never the username or password; `no_proxy_entries` is how many exceptions the setting has, never which. If the platform verifier fails to start, Zed's `http_client_tls` logs that itself and falls back to bundled roots.
- **`http-request{caller, method, host}`:** around each request, with `status` and `elapsed_ms` at `debug`.
  - A failure is logged once, through `log` (the trace receives it through the bridge). An error returned to the caller, including one while reading the body, carries a fixed text and never the URL.
  - `yard_log` drops records and `tracing` events and spans below `WARN` from the HTTP stack's own crates (`reqwest`, `zed_reqwest`, `hyper`, `hyper_util`, `hyper_rustls`, `h2`, `rustls`; matched by crate name), in both logs, since their debug lines carry URLs. Their `WARN` and `ERROR` lines are kept with a fixed text, `HTTP stack warning` or `HTTP stack error`, since even those can carry a path.
  - It never logs the path, query, headers, or body.
  - An HTTP error status is not a failure of the client: `debug`.
  - A transport, TLS, timeout, proxy, or size failure: `WARN`.
  - A refused scheme or redirect: `info`.

## Parts

- **`yard_http/client`** (new engine crate `crates/yard_http`, `src/dev/client.rs`):
  - the client, wrapping Zed's `reqwest_client` with the `http_client_tls` verifier;
  - the `network` settings type;
  - reconfiguring;
  - the caller tag;
  - the limits;
  - `read_limited`;
  - the logging.

  It depends on Zed's `http_client` and `reqwest_client`, both Apache-2.0, and on `yard_settings` for the section type, which brings GPUI in.
- **`yard_shell/http`** (`crates/yard_shell/src/dev/http.rs`): `set_http_client`, which is called once (a second call is refused with an `ERROR`), and `Extension::http_client`. A handle looks up the shared client at each request, so a handle taken before `set_http_client` works once it is set. Until a client is set, it returns a client that refuses every request, with one `ERROR`, as `yard_shell/data` does.
- **The startup and `yard_update`:**
  - The startup is production, so while the parts are under review, the review extension in `review.rs` builds the client, sets it, and gives it to GPUI.
  - `yard_update` keeps the startup's client until promotion.
  - At promotion, the startup builds it, `yard_update` takes it, and both are shown to the user and stamped again.
- **Acceptance tests**, written first by a worker that does not write the code, against a local HTTP server in the test (no network):
  - a request reaches the server, with the user agent;
  - the caller tag appears in the log;
  - redirects up to 10 are followed, and an `https`-to-`http` redirect is refused;
  - a body over the limit is refused;
  - a request through a local proxy goes through the proxy;
  - an invalid `proxy` refuses requests;
  - changing the section switches the proxy for the next request;
  - an unknown scheme is refused;
  - dropping the future cancels the request;
  - in their own files, the groups, fields, and levels above, and that no path, query, header, or body appears in either log.
- **Test extension `examples/http_tour`**, named in `review.rs`. In `cargo run -p yard dev` it is the **HTTP** tab, opened from the Tours list or with **Tours: Open HTTP**; it does nothing until the tab is first selected, and `HTTP_TOUR=<case>` opens the tab on that case at startup. With `HTTP_TOUR=<url>` it places a card with a **Fetch** button; the card shows the status, the byte count, and the time.

  The README walks through:

  - a public `https` URL;
  - a URL whose server sends a redirect to `http` (refused);
  - a local proxy, with `mitmproxy` or `python -m http.server` as the target, and `network.proxy` set: the proxy sees the request;
  - an invalid `proxy` (refused, `WARN`);
  - changing `proxy` while running;
  - `HTTPS_PROXY` set in the environment.

## Known limits

- **On Windows, a SOCKS proxy from the environment ignores the Internet Options exclusion list (`ProxyOverride`).** `NO_PROXY` applies.
- **Native `WARN` and `ERROR` events of the HTTP stack (`hyper`, `h2`) reach the diagnostic log only while the lifecycle trace is on**, as before this slice. Their `log` records reach it always.
- **The SOCKS slow-build test uses the system resolver** (an unresolvable `.local` name), so it proves the behaviour on macOS, and elsewhere may pass without exercising it. The address-order test follows whatever order the resolver gives `localhost`, and says SKIP when it gives one address ([YARD#23](https://github.com/Riso-platform-factory/YARD/issues/23)).

## Not in this slice

- Evaluating a PAC file on Linux (it needs a JavaScript engine), and desktops other than GNOME and KDE.
- Proxy authentication. Credentials in the proxy URL are refused, so a password never sits in `settings.json`; an authenticated proxy waits for a row that keeps the password in the system's credential store. The environment variables are the user's own and are used as `reqwest` reads them.
- A per-extension allow-list of hosts, as Tauri's scope has.
- Moving `yard_update`'s own rules into the client.
