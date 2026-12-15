# proxy-credentials: no password in the proxy setting

Stability row S26 (design review finding P1).

## Problem

`network.proxy` is an ordinary setting. `http-client.md` says credentials can be put in its URL (`http://user:secret@proxy:8080`), so a password ends up in clear text in `settings.json`. The settings editor then shows it in a text field, and the field's accessible value reads it out. The HTTP logs already hide it, but the file and the editor do not.

The editor also accepts any string: the transport refuses an invalid URL only when it builds the client. The user sees nothing wrong until requests fail.

Secrets belong in the OS credential store (`building/secrets.md`), not in settings.

## Contract

1. **The transport refuses credentials.** A `network.proxy` with a username or a password is invalid. It fails closed like any other invalid value: requests fail with a proxy error, never go out direct. The `WARN` says `network.proxy must not contain a username or password` and never shows the value. The managed-policy reader already refuses such a value. Both use one check, `yard_settings::proxy_problem`, which lives in `yard_settings` because `yard_http` already depends on it.
2. **A section can check a value before it is written.** `yard_settings::Settings` gains `fn validate(&self) -> Result<(), &'static str>`, `Ok(())` by default. The settings writer calls it on the section as it would be after the change. A failure refuses the write with `WriteRefusal::Invalid(reason)`, and the file is not touched. Loading never calls it, so an invalid value in the file still reaches the section and fails closed as today. `NetworkSettings` implements it with the transport's own check, so the editor refuses exactly what the transport would.
3. **The editor shows why, in the user's language.** `validate`'s reason is a catalog key (for the proxy: `settings_editor.error.proxy_credentials` and `settings_editor.error.proxy_invalid`). The editor shows the key's text when its catalog has it, and its generic invalid-value text otherwise. The `WARN` lines stay in English, as every diagnostic line does. The user's text stays in the field so it can be corrected.
4. **A saved password is never shown.** A string field whose schema has `"x-yard-url-credentials": "hide"` is displayed with everything before its last `@` replaced by `•••` (keeping a leading `scheme:` and the slashes right after it, so `http://jane:pw@host` shows as `http://•••@host`), in the field, its accessible value, and the managed row. The rule is deliberately cruder than URL parsing, so a malformed value such as `http:///user:pw@host` or `http:user:pw@host` is masked too. `NetworkSettings::proxy` carries it. A saved value with credentials is therefore shown masked; the user can replace it or reset it.
5. **The environment is the user's own.** `HTTP_PROXY`, `HTTPS_PROXY`, and `ALL_PROXY` are not stored by YARD and are used as `reqwest` reads them, credentials included. The ban covers what YARD stores: the setting and the managed policy.
6. **No proxy authentication yet.** An app that needs an authenticated proxy waits for a later row that keeps the password in the OS credential store. Until then the docs say credentials are not supported.

## Tests (before the code)

- `yard_http`: proxies with `user@`, `user:pass@`, `:pass@`, and percent-encoded credentials are refused, and nothing goes out direct (a local listener sees no request); the `WARN` holds none of the synthetic strings (`jane`, `S3cret`). A plain `http://proxy.example:8080` still works.
- `yard_settings`: a section whose `validate` refuses: `write_value` returns `Refused(Invalid(..))`, the file is byte-for-byte unchanged; `reset_value` and loading are not affected. A section without `validate` writes as before.
- `settings_editor`: typing `http://jane:S3cret@proxy.example:8080` into the proxy field shows the refusal reason, in Vietnamese when the language is Vietnamese, and writes nothing. A `settings.json` that already holds that value shows `http://•••@proxy.example:8080` in the field and in its accessible value; neither contains `jane` or `S3cret`. The same holds for `http:///jane:S3cret@proxy.example:8080`, `http:jane:S3cret@proxy.example:8080`, and a backslash form.

## Parts

`yard_http/client`, `yard_settings` (the trait, the writer, the policy check if it moves), and `settings_editor/editor`. `http-client.md` and `building/secrets.md` are updated: credentials in the proxy URL are refused, and authenticated proxies are a later row.
