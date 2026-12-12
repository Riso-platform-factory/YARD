//! Fixed startup policies and native machine policy readers.
mod readers;
use gpui::App;
use http_client::{Url, http::uri::Authority};
pub use readers::*;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Privacy-safe startup results for developer diagnostics.
#[derive(Clone, Default)]
pub struct PolicyReport {
    pub accepted: Vec<&'static str>,
    pub refused: Vec<&'static str>,
    pub unknown: usize,
}
impl gpui::Global for PolicyReport {}
pub fn policy_report(cx: &App) -> PolicyReport {
    cx.try_global::<PolicyReport>().cloned().unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub enum PolicyRead {
    Missing,
    Loaded(BTreeMap<String, Value>),
    /// A source may supply a reason for callers, but it is never logged.
    Unreadable(&'static str),
}

/// Names are static source kinds, never paths or administrator supplied input.
pub trait PolicySource: 'static {
    fn name(&self) -> &'static str;
    fn read(&self) -> PolicyRead;
}

/// Reads policies once, before the first section registration, on either side of load.
pub fn load_policies(cx: &mut App, source: &dyn PolicySource) {
    if crate::sections::policies_loaded(cx) {
        return;
    }
    let _group = tracing::info_span!("managed-config-load", source = source.name()).entered();
    let mut policies = Map::new();
    let mut report = PolicyReport::default();
    match source.read() {
        PolicyRead::Missing => tracing::debug!(accepted = 0, outcome = "missing"),
        PolicyRead::Unreadable(_) => {
            tracing::warn!(accepted = 0, outcome = "unreadable");
            log::warn!("managed-config-load outcome=unreadable accepted=0");
        }
        PolicyRead::Loaded(entries) => {
            let mut accepted = 0_u64;
            let mut refused = 0_u64;
            for (name, value) in entries {
                let target = match name.as_str() {
                    "ThemeMode"
                        if value
                            .as_str()
                            .is_some_and(|v| matches!(v, "system" | "dark" | "light")) =>
                    {
                        Some(("theme", "mode"))
                    }
                    "ProxyUrl" if value.as_str().is_some_and(valid_proxy) => {
                        Some(("network", "proxy"))
                    }
                    "AutomaticUpdates" if value.is_boolean() => Some(("updates", "automatic")),
                    _ => None,
                };
                if let Some((section, field)) = target {
                    report.accepted.push(match name.as_str() {
                        "ThemeMode" => "ThemeMode",
                        "ProxyUrl" => "ProxyUrl",
                        _ => "AutomaticUpdates",
                    });
                    policies
                        .entry(section)
                        .or_insert_with(|| Value::Object(Map::new()))
                        .as_object_mut()
                        .unwrap()
                        .insert(field.into(), value);
                    accepted += 1;
                } else {
                    match name.as_str() {
                        "ThemeMode" => report.refused.push("ThemeMode"),
                        "ProxyUrl" => report.refused.push("ProxyUrl"),
                        "AutomaticUpdates" => report.refused.push("AutomaticUpdates"),
                        _ => report.unknown += 1,
                    }
                    refused += 1;
                }
            }
            tracing::debug!(accepted, refused, outcome = "loaded");
            if refused > 0 {
                tracing::warn!(accepted, refused, outcome = "entries-refused");
                log::warn!(
                    "managed-config-load outcome=entries-refused accepted={accepted} refused={refused}"
                );
            }
        }
    }
    crate::sections::install_policies(cx, policies);
    cx.set_global(report);
}

fn valid_proxy(value: &str) -> bool {
    if value.bytes().any(|byte| byte.is_ascii_control()) {
        return false;
    }
    let value = value.trim();
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let address = value.split_once("://").map(|(_, address)| address);
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
        || address.is_none_or(|address| address.starts_with('/') || address.contains('@'))
        || value
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str().filter(|host| !host.is_empty()) else {
        return false;
    };
    let port = url.port_or_known_default().unwrap_or(1080);
    port != 0 && format!("{host}:{port}").parse::<Authority>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::{cell::Cell, rc::Rc};

    struct Fake(Rc<Cell<usize>>);
    impl PolicySource for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn read(&self) -> PolicyRead {
            self.0.set(self.0.get() + 1);
            PolicyRead::Loaded(BTreeMap::from([(
                "AutomaticUpdates".into(),
                Value::Bool(false),
            )]))
        }
    }

    #[derive(Default, serde::Deserialize)]
    struct Updates {
        automatic: bool,
    }
    impl crate::Settings for Updates {
        const KEY: &'static str = "updates";
    }

    #[gpui::test]
    fn policies_can_precede_user_load(cx: &mut TestAppContext) {
        let reads = Rc::new(Cell::new(0));
        let fake = Fake(reads.clone());
        let temp =
            std::env::temp_dir().join(format!("yard-policy-before-load-{}", std::process::id()));
        cx.update(|cx| {
            crate::init(cx);
            load_policies(cx, &fake);
            crate::load(cx, temp);
            load_policies(cx, &fake);
            crate::register::<Updates>(cx);
            assert!(crate::is_managed(cx, "updates", "automatic"));
            assert!(!crate::get::<Updates>(cx).automatic);
        });
        assert_eq!(reads.get(), 1);
    }
}
