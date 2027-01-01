//! Source rules for production files, checked with `syn`.
//! Items inside function bodies and `impl` blocks are visited; tokens inside
//! `macro_rules!` and macro calls are not.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    path::{Path, PathBuf},
};
use syn::{
    AttrStyle, Attribute, Expr, ExprLit, Ident, Lit, Meta, Token,
    punctuated::Punctuated,
    visit::{self, Visit},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Rule {
    UngatedTestOrTour,
    DeadCodeWithoutReason,
    StaleDevReason,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub rule: Rule,
    pub item: String,
    pub detail: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (file, line, item, detail) = (&self.file, self.line, &self.item, &self.detail);
        write!(f, "{file}:{line}: {item}: {detail}")
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FileGate {
    pub test_only: bool,
    pub restricted_cfg: bool,
}

impl FileGate {
    fn or(self, other: Self) -> Self {
        Self {
            test_only: self.test_only || other.test_only,
            restricted_cfg: self.restricted_cfg || other.restricted_cfg,
        }
    }
}

type ChildMod = (String, Option<String>, FileGate);

/// Returns `(can_be_true, can_be_false, restricts_build)` assuming `test` and
/// `feature = "test-support"` are both false.
fn eval_cfg(meta: &Meta) -> (bool, bool, bool) {
    match meta {
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let is_all = list.path.is_ident("all");
            parse_metas(list).iter().map(eval_cfg).fold(
                (is_all, !is_all, false),
                |(t, f, r), (vt, vf, vr)| {
                    if is_all {
                        (t && vt, f || vf, r || vr)
                    } else {
                        (t || vt, f && vf, r || vr)
                    }
                },
            )
        }
        Meta::List(list) if list.path.is_ident("not") => {
            parse_metas(list).first().map_or((true, true, true), |arg| {
                let (t, f, r) = eval_cfg(arg);
                (f, t, r)
            })
        }
        Meta::Path(p) if p.is_ident("test") => (false, true, true),
        Meta::NameValue(nv) if nv.path.is_ident("feature") => {
            let is_ts = str_lit(&nv.value).is_some_and(|(v, _)| v == "test-support");
            (!is_ts, true, true)
        }
        other => {
            let os = [
                "target_os",
                "target_arch",
                "target_env",
                "target_family",
                "target_vendor",
                "target_pointer_width",
                "target_endian",
                "unix",
                "windows",
                "miri",
            ];
            let restricts = other
                .path()
                .get_ident()
                .is_some_and(|id| os.contains(&id.to_string().as_str()));
            (true, true, restricts)
        }
    }
}

fn parse_metas(list: &syn::MetaList) -> Vec<Meta> {
    list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        .map_or_else(|_| Vec::new(), |xs| xs.into_iter().collect())
}

fn str_lit(expr: &Expr) -> Option<(String, usize)> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Some((s.value(), s.span().start().line)),
        _ => None,
    }
}

fn is_test_or_tour_name(name: &str) -> bool {
    let n = name.strip_prefix("r#").unwrap_or(name);
    n.ends_with("_for_test")
        || n.ends_with("_for_tests")
        || n.ends_with("_for_tour")
        || n.starts_with("tour_")
        || (n.starts_with("Tour")
            && n.as_bytes()
                .get(4)
                .is_none_or(|b| b.is_ascii_uppercase() || !b.is_ascii_alphabetic()))
}

const STALE_PHRASES: &[&str] = &[
    "while it is in dev",
    "in development",
    "dev review",
    "under review",
    "in dev",
];

fn stale_phrase(reason: &str) -> Option<&'static str> {
    let hay = reason.to_ascii_lowercase();
    let bytes = hay.as_bytes();
    STALE_PHRASES.iter().copied().find(|p| {
        let mut from = 0;
        while let Some(rel) = hay[from..].find(p) {
            let (s, e) = (from + rel, from + rel + p.len());
            let left = s == 0 || !bytes[s - 1].is_ascii_alphanumeric();
            let right = e == bytes.len() || !bytes[e].is_ascii_alphanumeric();
            if left && right {
                return true;
            }
            from = s + 1;
        }
        false
    })
}

fn apply_cfg(attr: &Attribute, gate: &mut FileGate) {
    if let Meta::List(list) = &attr.meta
        && list.path.is_ident("cfg")
    {
        for arg in parse_metas(list) {
            let (can_be_true, _, restricts) = eval_cfg(&arg);
            gate.test_only |= !can_be_true;
            gate.restricted_cfg |= restricts;
        }
    }
}

fn is_dead_code(p: &syn::Path) -> bool {
    p.is_ident("dead_code")
        || (p.segments.len() == 2
            && p.segments[0].ident == "rust"
            && p.segments[1].ident == "dead_code")
}

struct Checker<'a> {
    file: &'a str,
    gate: FileGate,
    check_names: bool,
    check_allowances: bool,
    findings: Vec<Finding>,
    child_mods: Vec<ChildMod>,
}

impl<'a> Checker<'a> {
    fn new(file: &'a str, gate: FileGate, check_names: bool, check_allowances: bool) -> Self {
        Self {
            file,
            gate,
            check_names,
            check_allowances,
            findings: Vec::new(),
            child_mods: Vec::new(),
        }
    }

    fn push(&mut self, line: usize, rule: Rule, item: String, detail: String) {
        self.findings.push(Finding {
            file: self.file.to_owned(),
            line,
            rule,
            item,
            detail,
        });
    }

    fn check_lint(&mut self, meta: &Meta, line: usize, label: &str, cond: bool, gate: FileGate) {
        let (false, Meta::List(list)) = (!self.check_allowances, meta) else {
            return;
        };
        if list.path.is_ident("cfg_attr") {
            for arg in parse_metas(list).into_iter().skip(1) {
                self.check_lint(&arg, line, label, true, gate);
            }
            return;
        }
        let Some(kind) = ["allow", "expect"]
            .into_iter()
            .find(|k| list.path.is_ident(k))
        else {
            return;
        };
        let (mut dead, mut reason) = (false, None);
        for arg in parse_metas(list) {
            match arg {
                Meta::Path(p) if is_dead_code(&p) => dead = true,
                Meta::NameValue(nv) if nv.path.is_ident("reason") => reason = str_lit(&nv.value),
                _ => {}
            }
        }
        if let Some((text, rline)) = reason {
            if let Some(phrase) = stale_phrase(&text) {
                let d = format!("allowance reason speaks of review time ({phrase:?}): {text:?}");
                self.push(rline, Rule::StaleDevReason, format!("{kind}({label})"), d);
            }
        } else if dead && !cond && !gate.restricted_cfg {
            let d = "dead_code allowance holds on every system and has no reason".to_owned();
            self.push(
                line,
                Rule::DeadCodeWithoutReason,
                format!("{kind}(dead_code) on {label}"),
                d,
            );
        }
    }

    fn check_inner(&mut self, attrs: &[Attribute], label: &str) {
        for attr in attrs
            .iter()
            .filter(|a| matches!(a.style, AttrStyle::Inner(_)))
        {
            apply_cfg(attr, &mut self.gate);
            self.check_lint(
                &attr.meta,
                attr.pound_token.span.start().line,
                label,
                false,
                self.gate,
            );
        }
    }

    fn enter(
        &mut self,
        attrs: &[Attribute],
        kind: &str,
        ident: Option<&Ident>,
        f: impl FnOnce(&mut Self),
    ) {
        let prev = self.gate;
        let mut next = prev;
        for attr in attrs.iter().filter(|a| matches!(a.style, AttrStyle::Outer)) {
            apply_cfg(attr, &mut next);
        }
        let label = ident.map_or_else(|| kind.to_owned(), |id| format!("{kind} {id}"));
        if let Some(id) = ident
            && self.check_names
            && !next.test_only
            && is_test_or_tour_name(&id.to_string())
        {
            let noun = if kind == "method" { "function" } else { kind };
            let d = format!(
                "test- or tour-only {noun} is not behind #[cfg(any(test, feature = \"test-support\"))]"
            );
            self.push(
                id.span().start().line,
                Rule::UngatedTestOrTour,
                label.clone(),
                d,
            );
        }
        let attr_label = if kind == "method" {
            ident.map_or_else(|| "fn".to_owned(), |id| format!("fn {id}"))
        } else {
            label
        };
        for attr in attrs.iter().filter(|a| matches!(a.style, AttrStyle::Outer)) {
            self.check_lint(
                &attr.meta,
                attr.pound_token.span.start().line,
                &attr_label,
                false,
                next,
            );
        }
        self.gate = next;
        f(self);
        self.gate = prev;
    }
}

// Named and unnamed items share the same gate/attribute handling.
macro_rules! visit_named {
    ($($method:ident($ty:ty, $kind:literal $(, $($field:ident).+)?)),+ $(,)?) => {
        $(fn $method(&mut self, i: &'ast $ty) {
            let id = visit_named!(@id i $(, $($field).+)?);
            self.enter(&i.attrs, $kind, id, |s| visit::$method(s, i));
        })+
    };
    (@id $i:ident, $($field:ident).+) => { Some(&$i.$($field).+) };
    (@id $i:ident) => { None };
}

impl<'ast> Visit<'ast> for Checker<'_> {
    fn visit_file(&mut self, i: &'ast syn::File) {
        self.check_inner(&i.attrs, "module");
        visit::visit_file(self, i);
    }
    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        self.enter(&i.attrs, "mod", None, |s| {
            if i.content.is_none() {
                let path = i.attrs.iter().find_map(|a| match &a.meta {
                    Meta::NameValue(nv) if nv.path.is_ident("path") => {
                        str_lit(&nv.value).map(|(v, _)| v)
                    }
                    _ => None,
                });
                s.child_mods.push((i.ident.to_string(), path, s.gate));
            } else {
                s.check_inner(&i.attrs, "module");
                visit::visit_item_mod(s, i);
            }
        });
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        self.enter(&i.attrs, "impl", None, |s| {
            s.check_inner(&i.attrs, "impl");
            visit::visit_item_impl(s, i);
        });
    }
    fn visit_field(&mut self, i: &'ast syn::Field) {
        self.enter(&i.attrs, "field", i.ident.as_ref(), |s| {
            visit::visit_field(s, i)
        });
    }

    visit_named!(
        visit_item_fn(syn::ItemFn, "fn", sig.ident),
        visit_impl_item_fn(syn::ImplItemFn, "method", sig.ident),
        visit_trait_item_fn(syn::TraitItemFn, "method", sig.ident),
        visit_item_struct(syn::ItemStruct, "struct", ident),
        visit_item_enum(syn::ItemEnum, "enum", ident),
        visit_item_union(syn::ItemUnion, "union", ident),
        visit_item_trait(syn::ItemTrait, "trait", ident),
        visit_item_type(syn::ItemType, "type", ident),
        visit_impl_item_type(syn::ImplItemType, "type", ident),
        visit_trait_item_type(syn::TraitItemType, "type", ident),
        visit_variant(syn::Variant, "variant"),
        visit_item_const(syn::ItemConst, "const"),
        visit_item_static(syn::ItemStatic, "static"),
        visit_item_use(syn::ItemUse, "use"),
        visit_item_foreign_mod(syn::ItemForeignMod, "extern"),
    );
}

fn parse_source(file: &str, source: &str) -> syn::File {
    syn::parse_file(source).unwrap_or_else(|e| panic!("{file}: failed to parse Rust source: {e}"))
}

fn mod_candidates(
    parent: &Path,
    is_root: bool,
    name: &str,
    path_attr: Option<&str>,
) -> Vec<PathBuf> {
    let dir = parent.parent().unwrap_or_else(|| Path::new("."));
    if let Some(rel) = path_attr {
        return vec![dir.join(rel)];
    }
    let stem = parent.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let base = if is_root || stem == "mod" {
        dir.to_path_buf()
    } else {
        dir.join(stem)
    };
    vec![
        base.join(format!("{name}.rs")),
        base.join(name).join("mod.rs"),
    ]
}

fn resolve_and_check(
    roots: &BTreeSet<PathBuf>,
    targets: &[PathBuf],
    parsed: &BTreeMap<PathBuf, (String, syn::File)>,
    check_names: bool,
    check_allowances: bool,
) -> Vec<Finding> {
    let edges: BTreeMap<_, _> = parsed
        .iter()
        .map(|(p, (rel, ast))| {
            let mut c = Checker::new(rel, FileGate::default(), false, false);
            c.visit_file(ast);
            (p.clone(), c.child_mods)
        })
        .collect();
    let mut parents: BTreeMap<PathBuf, Vec<FileGate>> = BTreeMap::new();
    for (p, kids) in &edges {
        for (name, pa, gate) in kids {
            for cand in mod_candidates(p, roots.contains(p), name, pa.as_deref()) {
                if parsed.contains_key(&cand) {
                    parents.entry(cand).or_default().push(*gate);
                }
            }
        }
    }
    let mut gates: BTreeMap<PathBuf, FileGate> = parents
        .into_iter()
        .map(|(p, gs)| {
            (
                p,
                FileGate {
                    test_only: gs.iter().all(|g| g.test_only),
                    restricted_cfg: gs.iter().all(|g| g.restricted_cfg),
                },
            )
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (p, kids) in &edges {
            let Some(&pg) = gates.get(p) else { continue };
            for (name, pa, _) in kids {
                for cand in mod_candidates(p, roots.contains(p), name, pa.as_deref()) {
                    if parsed.contains_key(&cand) {
                        let e = gates.entry(cand).or_default();
                        let next = e.or(pg);
                        changed |= next != *e;
                        *e = next;
                    }
                }
            }
        }
    }
    targets
        .iter()
        .flat_map(|p| {
            let (rel, ast) = &parsed[p];
            let mut c = Checker::new(
                rel,
                gates.get(p).copied().unwrap_or_default(),
                check_names,
                check_allowances,
            );
            c.visit_file(ast);
            c.findings
        })
        .collect()
}

pub fn check_crate_sources(
    roots: &[PathBuf],
    source_files: &[PathBuf],
    check_names: bool,
    check_allowances: bool,
    rel_name: impl Fn(&Path) -> String,
) -> Vec<Finding> {
    let root_set: BTreeSet<PathBuf> = roots.iter().cloned().collect();
    let parsed: BTreeMap<_, _> = source_files
        .iter()
        .chain(roots)
        .map(|p| {
            let rel = rel_name(p);
            let text =
                fs::read_to_string(p).unwrap_or_else(|e| panic!("{rel}: failed to read: {e}"));
            (p.clone(), (rel.clone(), parse_source(&rel, &text)))
        })
        .collect();
    resolve_and_check(
        &root_set,
        source_files,
        &parsed,
        check_names,
        check_allowances,
    )
}

pub fn check_source_text(
    file: &str,
    source: &str,
    gate: FileGate,
    check_names: bool,
    check_allowances: bool,
) -> Vec<Finding> {
    let mut c = Checker::new(file, gate, check_names, check_allowances);
    c.visit_file(&parse_source(file, source));
    c.findings
}

pub fn check_virtual_tree(
    roots: &[&str],
    files: &[(&str, &str)],
    check_names: bool,
    check_allowances: bool,
) -> Vec<Finding> {
    let root_set: BTreeSet<PathBuf> = roots.iter().map(PathBuf::from).collect();
    let parsed: BTreeMap<_, _> = files
        .iter()
        .map(|(p, s)| (PathBuf::from(p), (p.replace('\\', "/"), parse_source(p, s))))
        .collect();
    let targets: Vec<_> = parsed.keys().cloned().collect();
    resolve_and_check(&root_set, &targets, &parsed, check_names, check_allowances)
}

/// Refuses when any `.rs` file in the part breaks rule (b) or rule (c).
pub fn promote_rejection(_part: &str, files: &[(&str, &str)]) -> Result<(), Vec<Finding>> {
    let findings: Vec<_> = files
        .iter()
        .filter(|(p, _)| p.ends_with(".rs"))
        .flat_map(|(p, s)| check_source_text(p, s, FileGate::default(), false, true))
        .collect();
    if findings.is_empty() {
        Ok(())
    } else {
        Err(findings)
    }
}
