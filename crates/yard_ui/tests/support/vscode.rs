use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct ThemeHome(PathBuf);

impl ThemeHome {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "yard-vscode-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(path.join("themes")).unwrap();
        Self(path)
    }

    pub fn write(&self, path: &str, content: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    pub fn themes(&self) -> PathBuf {
        self.0.join("themes")
    }

    pub fn add(&self, name: &str, content: &str) {
        self.write(&format!("themes/{name}"), content);
    }

    #[cfg(unix)]
    pub fn link(&self, name: &str, target: &str) {
        let link = self.themes().join(name);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(self.0.join(target), link).unwrap();
    }

    pub fn add_refused_themes(&self) {
        self.add("cycle.json", include_str!("../fixtures/vscode/cycle.json"));
        self.add(
            "escaping.json",
            include_str!("../fixtures/vscode/escaping.json"),
        );
        self.write(
            "outside.json",
            include_str!("../fixtures/vscode/outside.json"),
        );
        self.add("depth.json", include_str!("../fixtures/vscode/depth.json"));
        self.add(
            "at-limit.json",
            r#"{"name":"At Limit","include":"./deep/2.json"}"#,
        );
        // From depth.json there are nine include edges, from at-limit.json eight.
        for level in 1..9 {
            self.add(
                &format!("deep/{level}.json"),
                &format!(r#"{{"include":"./{}.json"}}"#, level + 1),
            );
        }
        self.add("deep/9.json", r#"{"colors":{}}"#);
        let absolute = self.themes().canonicalize().unwrap().join("deep/9.json");
        self.add(
            "absolute.json",
            &serde_json::json!({"name":"Absolute Sample","include":absolute}).to_string(),
        );
        #[cfg(unix)]
        {
            self.link("deep/outside-link.json", "outside.json");
            self.add(
                "symlink-include.json",
                r#"{"name":"Symlink Include","include":"./deep/outside-link.json"}"#,
            );
        }
    }
}

impl Drop for ThemeHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(Path::new(&self.0));
    }
}
