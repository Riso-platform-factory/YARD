# Keeping Secrets

Tokens and passwords belong in the system's credential store, not in settings or the database. YARD's own settings follow the rule: the `network.proxy` setting refuses a URL with a username or password. The extension handle stores small secrets there, under the product's identity and the extension's name.

```rust
use gpui::{App, Task};
use yard_shell::{Extension, SecretError};

fn remember(ext: &Extension, cx: &App, token: &str) -> Task<Result<(), SecretError>> {
    ext.set_secret("api-token", token.as_bytes(), cx)
}
```

- `set_secret`, `get_secret` (`Ok(None)` when there is none), and `delete_secret` (deleting a missing secret succeeds) each return a task; the system call runs off the UI thread. The system may ask the user to allow access.
- **Keys:** 1 to 128 bytes of lowercase letters, digits, `.`, `_`, and `-`. **Values:** up to 2,560 bytes (`MAX_SECRET_BYTES`), empty allowed.
- A returned `Secret` gives its bytes with `expose()` or `expose_str()`, hides them from `Debug`, and clears them when dropped.
- Errors: `InvalidKey`, `TooLarge`, `Unavailable` (no credential service, or a locked collection), `Denied`, and `Failed`.

## Where Secrets Go

| System | Store |
|---|---|
| macOS | the Keychain: service is the product identifier, account is `<extension>/<key>` |
| Windows | a generic credential named after the identifier, extension, and key |
| Linux | the Secret Service (GNOME Keyring, KWallet), with identifier, extension, and key attributes |

There is no listing, no sync, and no fallback to a plain file.

## Logging

`secret{extension, op}` surrounds each call: found or not at `debug`, refusals and denied access at `info`, service failures as `WARN`. Keys and values never appear. The contract is [`secrets.md`](../development/secrets.md).
