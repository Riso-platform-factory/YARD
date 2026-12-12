pub(crate) fn load(cx: &mut gpui::App, product: yard_product::Product) {
    if let Some(path) = std::env::var_os(format!("{}_POLICY_FILE", product.environment_prefix())) {
        yard_settings::load_policies(cx, &FileSource(path.into()));
        return;
    }
    let source = yard_settings::take_policy_source(cx, product);
    yard_settings::load_policies(cx, source.as_ref());
}

struct FileSource(std::path::PathBuf);
impl yard_settings::PolicySource for FileSource {
    fn name(&self) -> &'static str {
        "file"
    }
    fn read(&self) -> yard_settings::PolicyRead {
        use yard_settings::PolicyRead;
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
