use std::{borrow::Cow, error::Error, fmt};

/// The category of an error returned by [`super::HttpClient`] or [`super::read_limited`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpErrorKind {
    /// No client is installed, or it could not be initialized.
    Unavailable,
    /// YARD's own rules refused the request, its URL, its scheme, or a redirect.
    Refused,
    /// The proxy setting is invalid, no proxy could be found, or a SOCKS proxy could not be reached in time.
    Proxy,
    /// No connection to the server or HTTP proxy could be made, so nothing was sent.
    Connect,
    /// The request's time limit ran out, or connecting took too long.
    Timeout,
    /// The connection failed after it was made.
    Transport,
    /// The response body broke off or stopped arriving.
    BodyRead,
    /// The response body exceeded `read_limited`'s size limit.
    TooLarge,
}

/// A typed, URL-free error produced by [`super::HttpClient`] or [`super::read_limited`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError {
    kind: HttpErrorKind,
    reason: Cow<'static, str>,
}

impl HttpError {
    pub(crate) fn new(kind: HttpErrorKind, reason: impl Into<Cow<'static, str>>) -> Self {
        Self {
            kind,
            reason: reason.into(),
        }
    }

    /// Returns what kind of failure occurred.
    pub fn kind(&self) -> HttpErrorKind {
        self.kind
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl Error for HttpError {}
