pub(crate) fn load(cx: &mut gpui::App, product: yard_product::Product) {
    if let Some(path) = std::env::var_os(format!("{}_POLICY_FILE", product.environment_prefix())) {
        yard_settings::load_policies(cx, &FileSource(path.into()));
        return;
    }
    crate::startup::managed_config::load(cx, product);
}

struct FileSource(std::path::PathBuf);
impl yard_settings::PolicySource for FileSource {
    fn name(&self) -> &'static str {
        "file"
    }
    fn read(&self) -> yard_settings::PolicyRead {
        use yard_settings::PolicyRead;
        // TODO(foreground-blocking): Loading a policy fixture blocks the UI thread. Read it on a worker before applying policies.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): policy fixture"
        )]
        let bytes = match std::fs::read(&self.0) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return PolicyRead::Missing;
            }
            Err(_) => return PolicyRead::Unreadable("read"),
        };
        let Ok(serde_json::Value::Object(mut root)) = serde_json::from_slice(&bytes) else {
            return PolicyRead::Unreadable("json");
        };
        match root.remove("policies") {
            Some(serde_json::Value::Object(entries)) => {
                PolicyRead::Loaded(entries.into_iter().collect())
            }
            _ => PolicyRead::Unreadable("shape"),
        }
    }
}
