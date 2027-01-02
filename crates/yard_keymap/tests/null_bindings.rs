use gpui::{
    InteractiveElement, IntoElement, KeyBinding, NoAction, ParentElement, Styled, TestAppContext,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, load_user_keymap, rebuild_bindings, register_bindings,
};

gpui::actions!(
    null_test,
    [ShellAction, OtherExtAction, UserAction, DirectAction]
);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-null-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct NestedView {
    focus_handle: gpui::FocusHandle,
    ran: Rc<RefCell<Vec<&'static str>>>,
}

impl gpui::Render for NestedView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let shell = self.ran.clone();
        let other_ext = self.ran.clone();
        let user = self.ran.clone();
        let direct = self.ran.clone();
        gpui::div().key_context("Outer").size_full().child(
            gpui::div()
                .key_context("Inner")
                .track_focus(&self.focus_handle)
                .size_full()
                .on_action(move |_: &ShellAction, _, _| shell.borrow_mut().push("shell"))
                .on_action(move |_: &OtherExtAction, _, _| other_ext.borrow_mut().push("other_ext"))
                .on_action(move |_: &UserAction, _, _| user.borrow_mut().push("user"))
                .on_action(move |_: &DirectAction, _, _| direct.borrow_mut().push("direct")),
        )
    }
}

#[derive(Clone, Copy, Debug)]
enum NullSource {
    Extension,
    User,
}

#[derive(Clone, Copy, Debug)]
enum Target {
    Shell,
    OtherExtension,
    UserSameContext,
    UserShallowerContext,
    Direct,
}

struct Case {
    name: &'static str,
    null_source: NullSource,
    target: Target,
    before_rebuild: &'static [&'static str],
    after_rebuild: &'static [&'static str],
}

fn run_case(case: &Case, cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    let mut user_sections: Vec<String> = Vec::new();

    cx.update(|cx| {
        match case.target {
            Target::Shell => {
                register_bindings(
                    cx,
                    vec![BindingSpec::new(
                        "ctrl-a",
                        Box::new(ShellAction),
                        Some("Inner"),
                        BindingSource::Shell,
                    )],
                );
            }
            Target::OtherExtension => {
                register_bindings(
                    cx,
                    vec![BindingSpec::new(
                        "ctrl-a",
                        Box::new(OtherExtAction),
                        Some("Inner"),
                        BindingSource::Extension("ext_other".into()),
                    )],
                );
            }
            Target::UserSameContext => {
                user_sections.push(
                    r#"{"context": "Inner", "bindings": {"ctrl-a": "null_test::UserAction"}}"#
                        .into(),
                );
            }
            Target::UserShallowerContext => {
                user_sections.push(
                    r#"{"context": "Outer", "bindings": {"ctrl-a": "null_test::UserAction"}}"#
                        .into(),
                );
            }
            Target::Direct => {
                cx.bind_keys([KeyBinding::new("ctrl-a", DirectAction, Some("Inner"))]);
            }
        }

        match case.null_source {
            NullSource::Extension => {
                register_bindings(
                    cx,
                    vec![BindingSpec::new(
                        "ctrl-a",
                        Box::new(NoAction),
                        Some("Inner"),
                        BindingSource::Extension("ext_null".into()),
                    )],
                );
            }
            NullSource::User => {
                user_sections.push(r#"{"context": "Inner", "bindings": {"ctrl-a": null}}"#.into());
            }
        }

        if !user_sections.is_empty() {
            fs::write(&path, format!("[{}]", user_sections.join(","))).unwrap();
            load_user_keymap(cx, &path);
        }
    });

    let ran = Rc::new(RefCell::new(Vec::new()));
    let (view, visual) = cx.add_window_view({
        let ran = ran.clone();
        move |_, cx| NestedView {
            focus_handle: cx.focus_handle(),
            ran,
        }
    });
    let focus_handle = visual.update(|_, cx| view.read(cx).focus_handle.clone());
    visual.update(|window, cx| {
        window.focus(&focus_handle, cx);
        window.activate_window();
    });

    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(
        ran.borrow().as_slice(),
        case.before_rebuild,
        "case `{}` before rebuild",
        case.name
    );

    ran.borrow_mut().clear();
    visual.update(|_, cx| rebuild_bindings(cx));
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(
        ran.borrow().as_slice(),
        case.after_rebuild,
        "case `{}` after rebuild",
        case.name
    );
}

const CASES: [Case; 10] = [
    Case {
        name: "extension null over shell default",
        null_source: NullSource::Extension,
        target: Target::Shell,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "extension null over another extension",
        null_source: NullSource::Extension,
        target: Target::OtherExtension,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "extension null meets user binding in same context",
        null_source: NullSource::Extension,
        target: Target::UserSameContext,
        before_rebuild: &["user"],
        after_rebuild: &["user"],
    },
    Case {
        name: "extension null meets user binding in shallower context",
        null_source: NullSource::Extension,
        target: Target::UserShallowerContext,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "extension null meets direct binding",
        null_source: NullSource::Extension,
        target: Target::Direct,
        before_rebuild: &["direct"],
        after_rebuild: &["direct"],
    },
    Case {
        name: "user null over shell default",
        null_source: NullSource::User,
        target: Target::Shell,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "user null over another extension",
        null_source: NullSource::User,
        target: Target::OtherExtension,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "user null meets user binding in same context",
        null_source: NullSource::User,
        target: Target::UserSameContext,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "user null meets user binding in shallower context",
        null_source: NullSource::User,
        target: Target::UserShallowerContext,
        before_rebuild: &[],
        after_rebuild: &[],
    },
    Case {
        name: "user null meets direct binding",
        null_source: NullSource::User,
        target: Target::Direct,
        before_rebuild: &[],
        after_rebuild: &[],
    },
];

macro_rules! null_case_test {
    ($fn_name:ident, $index:expr) => {
        #[gpui::test]
        fn $fn_name(cx: &mut TestAppContext) {
            run_case(&CASES[$index], cx);
        }
    };
}

null_case_test!(extension_null_over_shell_default, 0);
null_case_test!(extension_null_over_another_extension, 1);
null_case_test!(extension_null_meets_user_same_context, 2);
null_case_test!(extension_null_meets_user_shallower_context, 3);
null_case_test!(extension_null_meets_direct_binding, 4);
null_case_test!(user_null_over_shell_default, 5);
null_case_test!(user_null_over_another_extension, 6);
null_case_test!(user_null_meets_user_same_context, 7);
null_case_test!(user_null_meets_user_shallower_context, 8);
null_case_test!(user_null_meets_direct_binding, 9);
