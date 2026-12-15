//! Shared validation for stored proxy settings and managed policy.
use http_client::{Url, http::uri::Authority};

/// Why a stored proxy URL cannot be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProxyProblem {
    Credentials,
    Invalid,
}

impl ProxyProblem {
    /// Privacy-safe English diagnostic for transport logs.
    pub fn diagnostic(self) -> &'static str {
        match self {
            Self::Credentials => "network.proxy must not contain a username or password",
            Self::Invalid => "invalid network.proxy URL",
        }
    }

    /// Catalog key for a settings editor refusal.
    pub fn key(self) -> &'static str {
        match self {
            Self::Credentials => "settings_editor.error.proxy_credentials",
            Self::Invalid => "settings_editor.error.proxy_invalid",
        }
    }
}

/// Checks the URL rules shared by the transport and managed settings reader.
pub fn proxy_problem(value: &str) -> Option<ProxyProblem> {
    if value.bytes().any(|byte| byte.is_ascii_control()) {
        return Some(ProxyProblem::Invalid);
    }
    let value = value.trim();
    let Ok(url) = Url::parse(value) else {
        return Some(ProxyProblem::Invalid);
    };
    let address = value.split_once("://").map(|(_, address)| address);
    if !url.username().is_empty()
        || url.password().is_some()
        || address.is_some_and(|address| {
            let end = address.find(['/', '?', '#']).unwrap_or(address.len());
            address[..end].contains('@')
        })
    {
        return Some(ProxyProblem::Credentials);
    }
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
        || address.is_none_or(|address| address.starts_with('/'))
        || value
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Some(ProxyProblem::Invalid);
    }
    let Some(host) = url.host_str().filter(|host| !host.is_empty()) else {
        return Some(ProxyProblem::Invalid);
    };
    let port = url.port_or_known_default().unwrap_or(1080);
    if port == 0 || format!("{host}:{port}").parse::<Authority>().is_err() {
        return Some(ProxyProblem::Invalid);
    }
    None
}
