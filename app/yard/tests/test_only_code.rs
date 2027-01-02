//! Source checks enforcing that production files carry no ungated test- or
//! tour-only items, no unjustified or stale `dead_code` allowances, and no
//! ungated `doc(hidden)` attributes outside the exception list.

#[allow(
    dead_code,
    reason = "each test binary uses only part of stages_support"
)]
mod stages_support;

use stages_support::{
    code_rules::{
        Checks, FileGate, Finding, Rule, check_crate_sources, check_source_text,
        check_virtual_tree, promote_rejection,
    },
    files_under, is_test_file, relative, root_files, staged_crates,
};
use std::path::PathBuf;

const NAMES_AND_ALLOWANCES: Checks = Checks {
    names: true,
    allowances: true,
    doc_hidden: false,
};

const DOC_HIDDEN: Checks = Checks {
    names: false,
    allowances: false,
    doc_hidden: true,
};

const DOC_HIDDEN_EXCEPTIONS: &[(&str, &str, &str)] = &[
    (
        "crates/yard_app/src/startup.rs",
        "use yard_product::Product",
        "expanded by yard_app::application!()",
    ),
    (
        "crates/yard_app/src/yard_app.rs",
        "use startup::Product",
        "expanded by yard_app::application!()",
    ),
    (
        "crates/yard_log_capture/src/capture.rs",
        "use ctor as __ctor",
        "expanded by yard_log_capture::install_before_main!()",
    ),
    (
        "crates/yard_log_capture/src/capture.rs",
        "fn __install_before_main",
        "expanded by yard_log_capture::install_before_main!()",
    ),
];

fn apply_doc_hidden_exceptions<'a>(
    findings: Vec<Finding>,
    exceptions: &'a [(&'a str, &'a str, &'a str)],
) -> (Vec<Finding>, Vec<(&'a str, &'a str, &'a str)>) {
    let mut matched = vec![false; exceptions.len()];
    let mut unexpected = Vec::new();
    for finding in findings {
        if let Some(index) = exceptions
            .iter()
            .position(|(path, item, _)| *path == finding.file && *item == finding.item)
        {
            matched[index] = true;
        } else {
            unexpected.push(finding);
        }
    }
    let stale = exceptions
        .iter()
        .zip(matched)
        .filter(|(_, was_matched)| !was_matched)
        .map(|(entry, _)| *entry)
        .collect();
    (unexpected, stale)
}

fn scan_all_production_files(checks: Checks) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (name, folder) in staged_crates() {
        let source = folder.join("src");
        let roots: Vec<PathBuf> = root_files(&name, &folder)
            .into_iter()
            .filter(|path| path.file_name().and_then(|n| n.to_str()) != Some("dev.rs"))
            .collect();
        let mut all_files = Vec::new();
        files_under(&source, &mut all_files);
        let prod_rs: Vec<PathBuf> = all_files
            .into_iter()
            .filter(|path| {
                path.extension().is_some_and(|ext| ext == "rs")
                    && (checks.doc_hidden || !roots.contains(path))
                    && !is_test_file(path)
                    && !path.starts_with(source.join("dev"))
                    && path.file_name().and_then(|n| n.to_str()) != Some("dev.rs")
            })
            .collect();
        findings.extend(check_crate_sources(&roots, &prod_rs, checks, relative));
    }
    findings.sort();
    findings
}

#[test]
fn production_files_have_no_ungated_test_or_tour_code() {
    let findings = scan_all_production_files(Checks {
        names: true,
        ..Checks::default()
    });
    assert!(
        findings.is_empty(),
        "production files contain ungated test- or tour-only code ({} findings):\n  {}",
        findings.len(),
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n  ")
    );
}

#[test]
fn production_files_have_no_unjustified_or_stale_dead_code_allowances() {
    let findings = scan_all_production_files(Checks {
        allowances: true,
        ..Checks::default()
    });
    assert!(
        findings.is_empty(),
        "production files contain dead_code allowances without reason or stale review reasons ({} findings):\n  {}",
        findings.len(),
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n  ")
    );
}

#[test]
fn production_files_have_no_ungated_doc_hidden() {
    let findings = scan_all_production_files(DOC_HIDDEN);
    let (unexpected, stale) = apply_doc_hidden_exceptions(findings, DOC_HIDDEN_EXCEPTIONS);
    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "production files contain ungated doc(hidden) or stale exceptions ({} unexpected, {} stale):\n  unexpected:\n    {}\n  stale exceptions:\n    {}",
        unexpected.len(),
        stale.len(),
        if unexpected.is_empty() {
            "(none)".to_owned()
        } else {
            unexpected
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n    ")
        },
        if stale.is_empty() {
            "(none)".to_owned()
        } else {
            stale
                .iter()
                .map(|(path, item, reason)| format!("{path}: {item} ({reason})"))
                .collect::<Vec<_>>()
                .join("\n    ")
        }
    );
}

// ---------------------------------------------------------------------------
// Fixtures for item / impl / module gating and allowances
// ---------------------------------------------------------------------------

#[test]
fn fixture_ungated_functions_methods_types_and_fields_are_refused() {
    let src = r#"
pub struct Options {
    pub tour_retries: Option<TourRetries>,
    normal_field: usize,
}

struct TourRetries {
    limit: u32,
}

pub type TourAlias = u32;

pub fn helper_for_test() {}
pub fn helpers_for_tests() {}
pub fn tour_helper() {}

impl Options {
    pub fn with_retries_for_tour(self) -> Self {
        Self { tour_retries: None, normal_field: 0 }
    }
    pub async fn connect_for_test(&self) {}
}

pub fn normal_fn() {
    let _ = Options {
        tour_retries: None,
        normal_field: 1,
    };
}
"#;
    let findings = check_source_text("fixture.rs", src, FileGate::default(), NAMES_AND_ALLOWANCES);
    let items: Vec<&str> = findings.iter().map(|f| f.item.as_str()).collect();
    assert_eq!(
        items,
        vec![
            "field tour_retries",
            "struct TourRetries",
            "type TourAlias",
            "fn helper_for_test",
            "fn helpers_for_tests",
            "fn tour_helper",
            "method with_retries_for_tour",
            "method connect_for_test",
        ],
        "unexpected findings: {findings:#?}"
    );
    assert!(findings.iter().all(|f| f.rule == Rule::UngatedTestOrTour));
}

#[test]
fn fixture_gates_on_item_impl_and_parent_module_are_accepted() {
    let root = r#"
#[cfg(any(test, feature = "test-support"))]
mod gated_mod;
mod ungated_mod;
"#;
    let gated_mod = r#"
pub struct TourState {
    pub value_for_test: u32,
}
pub fn helper_for_tests() {}
"#;
    let ungated_mod = r#"
#[cfg(test)]
pub fn item_for_test() {}

#[cfg(feature = "test-support")]
pub fn item_for_tests() {}

#[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
pub fn linux_only_for_test() {}

pub struct Widget;

#[cfg(any(test, feature = "test-support"))]
impl Widget {
    pub fn hook_for_test(&self) {}
    pub fn tour_reset(&mut self) {}
}

#[cfg(any(test, feature = "test-support"))]
mod inner {
    pub fn nested_for_tour() {}
}
"#;
    let findings = check_virtual_tree(
        &["src/lib.rs"],
        &[
            ("src/lib.rs", root),
            ("src/gated_mod.rs", gated_mod),
            ("src/ungated_mod.rs", ungated_mod),
        ],
        NAMES_AND_ALLOWANCES,
    );
    assert!(
        findings.is_empty(),
        "expected gated items to pass, got: {findings:#?}"
    );
}

#[test]
fn fixture_debug_assertions_gate_is_refused() {
    let src = r#"
#[cfg(any(test, debug_assertions))]
pub fn helper_for_test() {}

#[cfg(any(test, feature = "dev"))]
pub fn helper_for_tour() {}

#[cfg(not(any(test, feature = "test-support")))]
pub fn tour_only() {}
"#;
    let findings = check_source_text(
        "fixture.rs",
        src,
        FileGate::default(),
        Checks {
            names: true,
            ..Checks::default()
        },
    );
    let items: Vec<&str> = findings.iter().map(|f| f.item.as_str()).collect();
    assert_eq!(
        items,
        vec!["fn helper_for_test", "fn helper_for_tour", "fn tour_only"],
        "unexpected findings: {findings:#?}"
    );
}

#[test]
fn fixture_multiline_attributes_and_names_in_comments_or_strings_work() {
    let src = r##"
// pub fn commented_for_test() {}
/*
   struct TourIgnored { tour_field: usize }
   /* nested pub fn also_commented_for_tour() {} */
*/

pub fn real_fn() -> &'static str {
    let _a = "fn string_for_test() {}";
    let _b = r#"
        struct TourRawString {
            tour_raw_field: usize,
        }
    "#;
    "ok"
}

#[cfg(
    any(
        test,
        feature = "test-support",
    )
)]
pub fn multiline_gated_for_test() {}

#[allow(
    dead_code,
)]
fn multiline_allow_no_reason() {}

#[allow(
    dead_code,
    reason = "used while it is in dev",
)]
fn multiline_allow_stale_reason() {}
"##;
    let findings = check_source_text("fixture.rs", src, FileGate::default(), NAMES_AND_ALLOWANCES);
    assert_eq!(findings.len(), 2, "unexpected findings: {findings:#?}");
    assert_eq!(findings[0].rule, Rule::DeadCodeWithoutReason);
    assert!(findings[0].item.contains("multiline_allow_no_reason"));
    assert_eq!(findings[1].rule, Rule::StaleDevReason);
    assert!(findings[1].item.contains("multiline_allow_stale_reason"));
}

#[test]
fn fixture_legitimate_and_forbidden_allowances_are_classified_correctly() {
    let src = r#"
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_only() {}

#[cfg(target_os = "linux")]
#[allow(dead_code)]
fn linux_cfg_item() {}

#[allow(dead_code, reason = "the optional documents part installs this hook")]
fn optional_part_hook() {}

#[expect(dead_code, reason = "Registry documentation for reviewing upstream errors")]
fn registry_doc_field() {}

#[allow(dead_code, reason = "used in device mode for developer tooling")]
fn word_boundary_ok() {}

#[allow(dead_code)]
fn bare_allow() {}

#[expect(dead_code)]
fn bare_expect() {}

#[allow(dead_code, reason = "the policy loader is under dev review")]
fn stale_dev_review() {}

#[allow(dead_code, reason = "used by the printing part in development")]
fn stale_in_development() {}

#[allow(dead_code, reason = "used by the background jobs item under review")]
fn stale_under_review() {}

#[allow(dead_code, reason = "kept while it is in dev")]
fn stale_while_in_dev() {}

#[allow(dead_code, reason = "only used in dev")]
fn stale_in_dev() {}

#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "under review"))]
fn conditional_stale_reason() {}
"#;
    let findings = check_source_text("fixture.rs", src, FileGate::default(), NAMES_AND_ALLOWANCES);
    let summary: Vec<(Rule, &str)> = findings.iter().map(|f| (f.rule, f.item.as_str())).collect();
    assert_eq!(
        summary,
        vec![
            (
                Rule::DeadCodeWithoutReason,
                "allow(dead_code) on fn bare_allow"
            ),
            (
                Rule::DeadCodeWithoutReason,
                "expect(dead_code) on fn bare_expect"
            ),
            (Rule::StaleDevReason, "allow(fn stale_dev_review)"),
            (Rule::StaleDevReason, "allow(fn stale_in_development)"),
            (Rule::StaleDevReason, "allow(fn stale_under_review)"),
            (Rule::StaleDevReason, "allow(fn stale_while_in_dev)"),
            (Rule::StaleDevReason, "allow(fn stale_in_dev)"),
            (Rule::StaleDevReason, "allow(fn conditional_stale_reason)"),
        ],
        "unexpected findings: {findings:#?}"
    );
}

#[test]
fn fixture_promote_refuses_parts_breaking_allowance_rules_without_writing_ledger() {
    let bare_dead_code = [(
        "crates/example/src/part.rs",
        "#[allow(dead_code)]\nfn unused() {}\n",
    )];
    let err = promote_rejection("example/part", &bare_dead_code)
        .expect_err("part with bare allow(dead_code) must be refused");
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].rule, Rule::DeadCodeWithoutReason);

    let stale_reason = [(
        "crates/example/src/part.rs",
        "#[allow(dead_code, reason = \"used while it is in dev\")]\nfn unused() {}\n",
    )];
    let err = promote_rejection("example/part", &stale_reason)
        .expect_err("part with stale dev reason must be refused");
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].rule, Rule::StaleDevReason);

    let clean = [
        (
            "crates/example/src/part.rs",
            "#[cfg_attr(not(target_os = \"linux\"), allow(dead_code))]\nfn linux_only() {}\n#[allow(dead_code, reason = \"the optional part installs this hook\")]\nfn hook() {}\n",
        ),
        ("crates/example/src/part/data.json", "{}"),
    ];
    assert!(
        promote_rejection("example/part", &clean).is_ok(),
        "clean part with legitimate allowances must be accepted"
    );
}

#[test]
fn fixture_ungated_doc_hidden_items_are_refused() {
    let src = r#"
#![doc(hidden)]

#[doc(hidden)]
pub mod hidden_mod {
    pub fn inside() {}
}

#[doc(hidden)]
pub use hidden_mod::inside;

#[doc(hidden)]
pub struct HiddenStruct {
    #[doc(hidden)]
    pub hidden_field: u32,
}

impl HiddenStruct {
    #[doc(hidden)]
    pub fn hidden_method(&self) {}
}

#[doc(hidden, alias = "alt")]
pub fn list_hidden() {}

#[cfg_attr(target_os = "linux", doc(hidden))]
pub fn cfg_attr_hidden() {}

#[cfg_attr(not(test), doc(hidden))]
pub fn not_test_cfg_attr_hidden() {}

#[doc(hidden)]
#[macro_export]
macro_rules! hidden_macro {
    () => {};
}

#[doc(hidden)]
pub const HIDDEN_CONST: u32 = 1;

#[doc(alias = "hidden")]
pub fn alias_is_not_hidden() {}
"#;
    let findings = check_source_text("fixture.rs", src, FileGate::default(), DOC_HIDDEN);
    let items: Vec<&str> = findings.iter().map(|f| f.item.as_str()).collect();
    assert_eq!(
        items,
        vec![
            "module",
            "mod hidden_mod",
            "use hidden_mod::inside",
            "struct HiddenStruct",
            "field hidden_field",
            "method hidden_method",
            "fn list_hidden",
            "fn cfg_attr_hidden",
            "fn not_test_cfg_attr_hidden",
            "macro hidden_macro",
            "const HIDDEN_CONST",
        ],
        "unexpected findings: {findings:#?}"
    );
    assert!(findings.iter().all(|f| f.rule == Rule::UngatedDocHidden));
}

#[test]
fn fixture_doc_hidden_behind_gate_or_in_gated_mod_or_impl_is_accepted() {
    let root = r#"
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod gated_mod;
mod ungated_mod;
"#;
    let gated_mod = r#"
#![doc(hidden)]

#[doc(hidden)]
pub struct HiddenInGatedMod {
    #[doc(hidden)]
    pub value: u32,
}

impl HiddenInGatedMod {
    #[doc(hidden)]
    pub fn helper(&self) {}
}
"#;
    let ungated_mod = r#"
#[cfg(test)]
#[doc(hidden)]
pub fn item_for_test() {}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use item_for_test as reexported;

#[cfg_attr(any(test, feature = "test-support"), doc(hidden))]
pub fn cfg_attr_gated() {}

#[cfg_attr(all(unix, feature = "test-support"), doc(hidden))]
pub fn cfg_attr_platform_gated() {}

pub struct Widget;

#[cfg(any(test, feature = "test-support"))]
impl Widget {
    #[doc(hidden)]
    pub fn hook(&self) {}
}

#[cfg(any(test, feature = "test-support"))]
mod inner {
    #![doc(hidden)]
    #[doc(hidden)]
    pub fn nested() {}
}

mod inner_file_cfg_after_doc_hidden {
    #![doc(hidden)]
    #![cfg(any(test, feature = "test-support"))]
    pub fn nested() {}
}
"#;
    let findings = check_virtual_tree(
        &["src/lib.rs"],
        &[
            ("src/lib.rs", root),
            ("src/gated_mod.rs", gated_mod),
            ("src/ungated_mod.rs", ungated_mod),
        ],
        DOC_HIDDEN,
    );
    assert!(
        findings.is_empty(),
        "expected gated doc(hidden) items to pass, got: {findings:#?}"
    );
}

#[test]
fn fixture_doc_hidden_exceptions_match_and_refuse_stale_entries() {
    let src = r#"
#[doc(hidden)]
pub fn allowed_fn() {}

#[doc(hidden)]
pub fn unexpected_fn() {}
"#;
    let findings = check_source_text("src/lib.rs", src, FileGate::default(), DOC_HIDDEN);
    let exceptions = &[
        ("src/lib.rs", "fn allowed_fn", "macro expansion"),
        ("src/lib.rs", "fn removed_fn", "no longer present"),
    ];
    let (unexpected, stale) = apply_doc_hidden_exceptions(findings, exceptions);
    assert_eq!(unexpected.len(), 1, "unexpected: {unexpected:#?}");
    assert_eq!(unexpected[0].item, "fn unexpected_fn");
    assert_eq!(
        stale,
        vec![("src/lib.rs", "fn removed_fn", "no longer present")]
    );
}
