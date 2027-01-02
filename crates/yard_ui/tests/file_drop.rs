use support::a11y;
#[path = "support/file_drop.rs"]
mod support;

#[path = "support/quads.rs"]
mod quads;

use gpui::{
    FileDropEvent, TestAppContext, VisualTestContext,
    accesskit::{Live, Node, Role},
};
use std::fs;
use support::{
    CHOOSE, Host, LABEL, SUFFIX_REASON, Target, draw, drop_point, enter, init, status_text,
    status_text_for, submit,
};
use yard_ui::drag_drop::FileDropTarget;

const FOLDER_REASON: &str = "Folders are not accepted";

fn status(_target: &Target, visual: &mut VisualTestContext, expected: &str) {
    let update = a11y::draw_tree(visual);
    let (group_id, group) = a11y::find_in(&update, a11y::root_id(&update), Role::Group, LABEL);
    let node = |id| -> &Node { a11y::node(&update, id) };
    let direct_children: Vec<_> = group.children().iter().map(|id| node(*id)).collect();
    assert!(
        direct_children
            .iter()
            .any(|child| child.role() == Role::Button && child.label() == Some("Choose files"))
    );
    assert!(
        a11y::descendants(&update, group_id)
            .iter()
            .any(|(id, child)| {
                a11y::parent_of(&update, *id) == Some(group_id)
                    && child.role() == Role::Status
                    && child.label() == Some(expected)
                    && child.live() == Some(Live::Polite)
            }),
        "expected polite status {expected:?}: {update:?}"
    );
}

fn artwork() -> FileDropTarget {
    FileDropTarget::new("artwork", LABEL).with_suffixes([".png", ".jpg"])
}

#[gpui::test]
fn files_arrive_once_in_original_order_and_wrong_suffix_refuses_the_batch(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let good = [fixture.path().join("z.JPG"), fixture.path().join("a.PnG")];
    let wrong = fixture.path().join("private-file.txt");
    for path in good.iter().chain([&wrong]) {
        fs::write(path, []).unwrap();
    }
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);
    assert!(visual.debug_bounds(CHOOSE).is_some(), "chooser is visible");

    enter(&mut visual, &good);
    assert!(target.batches.borrow().is_empty(), "hover only");
    status(&target, &mut visual, "Release to drop files");
    let position = drop_point(&mut visual, CHOOSE);
    visual.simulate_event(FileDropEvent::Pending { position });
    draw(&mut visual);
    assert!(target.batches.borrow().is_empty(), "pending only");
    submit(&mut visual);
    assert_eq!(target.batches.borrow().as_slice(), &[good.to_vec()]);
    status(&target, &mut visual, "Files accepted");
    visual.simulate_event(FileDropEvent::Ended);
    visual.run_until_parked();
    assert_eq!(target.batches.borrow().len(), 1);

    enter(&mut visual, &[good[0].clone(), wrong]);
    status(&target, &mut visual, SUFFIX_REASON);
    assert_eq!(hover_tokens(&mut visual), (true, true));
    submit(&mut visual);
    status(&target, &mut visual, SUFFIX_REASON);
    assert_eq!(target.batches.borrow().as_slice(), &[good.to_vec()]);
}

#[gpui::test]
fn folders_require_explicit_opt_in(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let folder = fixture.path().join("folder.png");
    fs::create_dir(&folder).unwrap();
    for (allow, target) in [(false, artwork()), (true, artwork().with_folders(true))] {
        let target = Target::new(cx, target);
        let mut visual = target.show(cx);
        enter(&mut visual, std::slice::from_ref(&folder));
        submit(&mut visual);
        if allow {
            assert_eq!(target.batches.borrow().as_slice(), &[vec![folder.clone()]]);
        } else {
            assert!(target.batches.borrow().is_empty());
            status(&target, &mut visual, FOLDER_REASON);
        }
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn non_utf8_basename_is_matched_by_suffix_and_preserved(cx: &mut TestAppContext) {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join(OsStr::from_bytes(b"picture-\xff.PnG"));
    fs::write(&path, []).unwrap();
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);
    enter(&mut visual, std::slice::from_ref(&path));
    submit(&mut visual);
    assert_eq!(target.batches.borrow().as_slice(), &[vec![path]]);
}

#[cfg(unix)]
#[gpui::test]
fn symlink_spelling_survives_delivery(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture.path().join("picture.png");
    let alias = fixture.path().join("alias.JPG");
    fs::write(&original, []).unwrap();
    symlink(&original, &alias).unwrap();
    let expected = vec![alias, original];
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);
    enter(&mut visual, &expected);
    submit(&mut visual);
    assert_eq!(target.batches.borrow().as_slice(), &[expected]);
}

fn hover_tokens(visual: &mut VisualTestContext) -> (bool, bool) {
    visual.update(|window, cx| {
        let background =
            yard_ui::color("drop_target_background", cx).expect("drop background token");
        let border = yard_ui::color("drop_target_border", cx).expect("drop border token");
        let quads = window.painted_quads();
        (
            quads
                .iter()
                .any(|quad| quad.background == background.into()),
            quads.iter().any(|quad| {
                quad.border_color == border && quad.border_widths.top > Default::default()
            }),
        )
    })
}

#[gpui::test]
fn hover_paints_theme_tokens_and_clears_on_exit_cancel_submit_and_unmount(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("art.png");
    fs::write(&path, []).unwrap();
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);
    assert_eq!(hover_tokens(&mut visual), (false, false));
    for cancel in [false, true] {
        enter(&mut visual, std::slice::from_ref(&path));
        assert_eq!(hover_tokens(&mut visual), (true, true));
        if cancel {
            // Ended only clears platform-owned drags in GPUI. Simulate cancellation first.
            assert!(visual.update(|window, cx| cx.stop_active_drag(window)));
            visual.simulate_event(FileDropEvent::Ended);
        } else {
            visual.simulate_event(FileDropEvent::Exited);
        }
        draw(&mut visual);
        assert_eq!(hover_tokens(&mut visual), (false, false));
        submit(&mut visual);
        assert!(target.batches.borrow().is_empty());
    }

    enter(&mut visual, std::slice::from_ref(&path));
    assert_eq!(hover_tokens(&mut visual), (true, true));
    submit(&mut visual);
    assert_eq!(hover_tokens(&mut visual), (false, false));

    enter(&mut visual, std::slice::from_ref(&path));
    assert_eq!(hover_tokens(&mut visual), (true, true));
    let host = visual.update(|window, _| window.root::<Host>().unwrap().unwrap());
    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.0 = None;
            cx.notify();
        })
    });
    draw(&mut visual);
    assert!(visual.debug_bounds(CHOOSE).is_none());
    assert_eq!(hover_tokens(&mut visual), (false, false));
    visual.simulate_event(FileDropEvent::Pending {
        position: gpui::point(gpui::px(-1.), gpui::px(-1.)),
    });
    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.0 = Some(target.entity.clone().into());
            cx.notify();
        })
    });
    draw(&mut visual);
    assert_eq!(hover_tokens(&mut visual), (false, false));
    visual.simulate_event(FileDropEvent::Exited);
    visual.simulate_event(FileDropEvent::Ended);
    assert_eq!(target.batches.borrow().as_slice(), &[vec![path]]);
}

#[gpui::test]
fn only_the_innermost_target_receives_a_nested_drop(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("nested.jpg");
    fs::write(&path, []).unwrap();
    let inner = Target::new(cx, FileDropTarget::new("inner", "Nested artwork"));
    let outer = Target::new(cx, artwork().with_content(inner.entity.clone().into()));
    let mut visual = outer.show(cx);
    enter(&mut visual, std::slice::from_ref(&path));
    submit(&mut visual);
    assert_eq!(outer.batches.borrow_mut().pop(), Some(vec![path.clone()]));
    assert!(inner.batches.borrow().is_empty());
    // Dispatch at the inner target's actual button, which is also within the outer target.
    let position = drop_point(&mut visual, "inner/choose-files");
    visual.simulate_event(FileDropEvent::Entered {
        position,
        paths: gpui::ExternalPaths([path.clone()].into_iter().collect()),
    });
    visual.simulate_event(FileDropEvent::Pending { position });
    draw(&mut visual);
    visual.simulate_event(FileDropEvent::Submit { position });
    visual.simulate_event(FileDropEvent::Ended);
    draw(&mut visual);
    assert!(outer.batches.borrow().is_empty());
    assert_eq!(inner.batches.borrow().as_slice(), &[vec![path]]);
}

#[gpui::test]
fn polite_drop_status_exposes_its_text_as_name_and_value(cx: &mut TestAppContext) {
    init(cx);
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("picture.png");
    fs::write(&path, []).unwrap();
    enter(&mut visual, &[path]);
    submit(&mut visual);

    let update = a11y::draw_tree(&mut visual);
    let (_, node) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Status)
        .unwrap();
    assert_eq!(node.live(), Some(Live::Polite));
    assert_eq!(node.label(), Some("Files accepted"));
    assert_eq!(node.value(), node.label());
}

#[gpui::test]
fn only_inner_target_shows_hover_when_nested_policies_conflict(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("nested.jpg");
    fs::write(&path, []).unwrap();
    let inner = Target::new(
        cx,
        FileDropTarget::new("inner", "Nested artwork").with_suffixes([".png"]),
    );
    let outer = Target::new(cx, artwork().with_content(inner.entity.clone().into()));
    let mut visual = outer.show(cx);
    let idle = status_text(&outer, &mut visual);
    let position = drop_point(&mut visual, "inner/choose-files");
    visual.simulate_event(FileDropEvent::Entered {
        position,
        paths: gpui::ExternalPaths([path].into_iter().collect()),
    });
    visual.simulate_event(FileDropEvent::Pending { position });
    draw(&mut visual);

    assert_eq!(
        status_text_for("Nested artwork", &mut visual),
        SUFFIX_REASON
    );
    assert_eq!(status_text(&outer, &mut visual), idle);
    let outer_button = drop_point(&mut visual, CHOOSE);
    visual.update(|window, cx| {
        let background = yard_ui::color("drop_target_background", cx).unwrap();
        let border = yard_ui::color("drop_target_border", cx).unwrap();
        let quads = quads::reconstruct_quads(&window.painted_quads());
        let backgrounds: Vec<_> = quads
            .iter()
            .filter(|quad| quad.background == background.into())
            .map(|quad| quad.bounds)
            .collect();
        let borders: Vec<_> = quads
            .iter()
            .filter(|quad| {
                quad.border_color == border && quad.border_widths.top > Default::default()
            })
            .map(|quad| quad.bounds)
            .collect();
        assert_eq!(backgrounds.len(), 1, "only the inner target paints hover");
        assert_eq!(borders, backgrounds);
        assert!(backgrounds[0].contains(&position.scale(window.scale_factor())));
        assert!(!backgrounds[0].contains(&outer_button.scale(window.scale_factor())));
    });

    visual.simulate_event(FileDropEvent::Submit { position });
    draw(&mut visual);
    assert!(inner.batches.borrow().is_empty());
    assert!(outer.batches.borrow().is_empty());
    assert_eq!(
        status_text_for("Nested artwork", &mut visual),
        SUFFIX_REASON
    );
    assert_eq!(status_text(&outer, &mut visual), idle);
}

fn repeated_file_results(cx: &mut TestAppContext, filename: &str, expected: &str, accepted: bool) {
    init(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(filename);
    fs::write(&path, []).unwrap();
    let mut artwork = artwork();
    if accepted {
        let chosen = path.clone();
        artwork =
            artwork.with_chooser(move |_, cx, reply| reply(Ok(Some(vec![chosen.clone()])), cx));
    }
    let target = Target::new(cx, artwork);
    let mut visual = target.show(cx);
    let mut results = Vec::new();
    for _ in 0..2 {
        if accepted {
            // Exercise the same completion path without a drag-hover update between results.
            let button = drop_point(&mut visual, CHOOSE);
            visual.simulate_click(button, Default::default());
        } else {
            enter(&mut visual, std::slice::from_ref(&path));
            submit(&mut visual);
            visual.simulate_event(FileDropEvent::Ended);
        }
        draw(&mut visual);
        let update = a11y::draw_tree(&mut visual);
        let (id, node) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Status)
            .expect("file drop status");
        assert_eq!(node.live(), Some(Live::Polite));
        assert_eq!(node.label(), node.value());
        let value = node.value().expect("nonempty status value");
        assert!(!value.is_empty());
        results.push((*id, value.to_owned()));
    }
    assert_eq!(target.batches.borrow().len(), if accepted { 2 } else { 0 });
    assert_eq!(results[0].1, expected);
    assert_ne!(
        results[0], results[1],
        "each completed file drop must publish a status update"
    );
}

#[gpui::test]
fn identical_file_chooser_successes_each_update_polite_status(cx: &mut TestAppContext) {
    repeated_file_results(cx, "artwork.png", "Files accepted", true);
}

#[gpui::test]
fn identical_file_refusals_each_update_polite_status(cx: &mut TestAppContext) {
    repeated_file_results(cx, "artwork.txt", SUFFIX_REASON, false);
}

#[gpui::test]
fn file_drop_feedback_has_exactly_one_live_region_and_readable_text(cx: &mut TestAppContext) {
    init(cx);
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("picture.png");
    fs::write(&path, []).unwrap();
    enter(&mut visual, &[path]);
    submit(&mut visual);

    let drawn = a11y::draw_tree(&mut visual);
    let live_nodes: Vec<_> = drawn
        .nodes
        .iter()
        .filter(|(_, node)| node.live().is_some())
        .collect();
    assert_eq!(live_nodes.len(), 1);
    let (_, status) = live_nodes[0];
    assert_eq!(status.role(), Role::Status);
    assert_eq!(status.live(), Some(Live::Polite));
    assert_eq!(status.label(), Some("Files accepted"));
    assert_eq!(status.value(), Some("Files accepted"));
    assert!(
        a11y::descendants(&drawn, live_nodes[0].0)
            .iter()
            .all(|(_, child)| child.live().is_none()),
        "the status node owns the announcement; child text must not add a live region"
    );
}

#[gpui::test]
fn file_drop_status_contains_a_label_node_with_the_status_text(cx: &mut TestAppContext) {
    init(cx);
    let target = Target::new(cx, artwork());
    let mut visual = target.show(cx);

    let assert_status_label = |visual: &mut VisualTestContext, expected: &str| {
        let drawn = a11y::draw_tree(visual);
        let (status_id, status) = drawn
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Status)
            .expect("file drop status node");
        assert_eq!(status.label(), Some(expected));
        assert_eq!(status.value(), Some(expected));
        assert_eq!(status.live(), Some(Live::Polite));
        assert!(status.is_live_atomic());
        let labels: Vec<_> = status
            .children()
            .iter()
            .map(|id| a11y::node(&drawn, *id))
            .filter(|child| child.role() == Role::Label)
            .collect();
        assert_eq!(
            labels.len(),
            1,
            "expected one Label child under status {status_id:?}: {drawn:?}"
        );
        let label = labels[0];
        assert_eq!(label.label(), Some(expected));
        assert_eq!(label.value(), Some(expected));
        assert_eq!(label.live(), None);
        assert_eq!(label.level(), None);
    };

    assert_status_label(&mut visual, "Drop files here");

    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("picture.png");
    fs::write(&path, []).unwrap();
    enter(&mut visual, &[path]);
    submit(&mut visual);

    assert_status_label(&mut visual, "Files accepted");
}
