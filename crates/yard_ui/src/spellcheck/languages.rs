use gpui::SharedString;

pub(super) struct Languages {
    pub installed: Vec<String>,
    pub preferred: Vec<String>,
    pub ordered: bool,
}

pub(super) struct Language {
    // The provider receives the original spelling of its identifier.
    pub native: String,
    pub tag: SharedString,
}

pub(super) fn canonical(tag: &str) -> Option<String> {
    let mut parts = tag.split(['-', '_']);
    let first = parts.next()?;
    if !(2..=8).contains(&first.len()) || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut tag = first.to_ascii_lowercase();
    let mut extension = false;
    for part in parts {
        if part.is_empty() || part.len() > 8 || !part.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        extension |= part.len() == 1;
        tag.push('-');
        if !extension && part.len() == 2 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            tag.push_str(&part.to_ascii_uppercase());
        } else {
            let mut part = part.to_ascii_lowercase();
            if !extension && part.len() == 4 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
                part[..1].make_ascii_uppercase();
            }
            tag.push_str(&part);
        }
    }
    Some(tag)
}

impl Languages {
    pub fn tags(&self) -> Vec<SharedString> {
        let mut tags = Vec::new();
        for tag in self
            .installed
            .iter()
            .filter_map(|tag| canonical(tag))
            .map(SharedString::from)
        {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        tags
    }

    pub fn resolve(&self, requested: &str) -> Option<Language> {
        let requested = canonical(requested)?;
        let mut prefix = requested.clone();
        prefix.push('-');
        let installed = || {
            self.installed.iter().filter_map(|native| {
                let tag = canonical(native)?;
                Some(Language {
                    native: native.clone(),
                    tag: tag.into(),
                })
            })
        };
        installed()
            .find(|lang| lang.tag.as_str() == requested)
            .or_else(|| {
                if requested.contains('-') {
                    return None;
                }
                for preferred in self.preferred.iter().filter_map(|tag| canonical(tag)) {
                    if preferred.starts_with(&prefix)
                        && let Some(language) =
                            installed().find(|lang| lang.tag.as_str() == preferred)
                    {
                        return Some(language);
                    }
                }
                let mut variants = installed().filter(|language| language.tag.starts_with(&prefix));
                let first = variants.next()?;
                (self.ordered || variants.all(|language| language.tag == first.tag))
                    .then_some(first)
            })
    }
}
