//! Round-3 acceptance tests for `#86 markdown` task check marks under
//! Windows forced colors, copying the `SceneHarness` fixture from
//! `forced_colors_components.rs`.

#![cfg(feature = "dev")]
#![cfg(feature = "test-support")]

#[path = "support/forced_colors.rs"]
mod support;

use gpui::{
    AppContext, Bounds, Entity, Hsla, IntoElement, ParentElement, Pixels, Styled, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use support::*;
use theme::ActiveTheme;
use yard_ui::{CheckState, Checkbox, Markdown, h_flex, v_flex};

type SharedMarkdownSlot = Rc<RefCell<Option<Entity<Markdown>>>>;

fn all_palettes() -> Vec<(&'static str, Roles)> {
    let mut list = vec![("Sentinels", SENTINELS)];
    list.extend(AUDITED_PALETTES);
    list
}

fn check_contrast_if_audited(label: &str, roles: Roles, fg: Hsla, bg: Hsla, minimum: f64) {
    if roles == SENTINELS {
        return;
    }
    let root = role_rgba(roles, RoleSlot::Window);
    assert_contrast(fg, bg, root, minimum, label);
}

/// Collects the distinct indicator box bounds (sorted top to bottom) inside a
/// Markdown task list region. GPUI splits normal CSS `.border_1()` into 4
/// masked quads with identical bounds, while `forced_indicator_surface` paints
/// one combined filled+bordered quad at that bounds.
fn distinct_indicator_bounds(scene: &SceneSnapshot, region: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let mut boxes: Vec<Bounds<Pixels>> = Vec::new();
    for quad in scene.border_quads_in(region) {
        if !quad.has_all_borders() {
            continue;
        }
        let already = boxes.iter().any(|existing| {
            (existing.origin.x - quad.bounds.origin.x).abs() <= px(0.5)
                && (existing.origin.y - quad.bounds.origin.y).abs() <= px(0.5)
                && (existing.size.width - quad.bounds.size.width).abs() <= px(0.5)
                && (existing.size.height - quad.bounds.size.height).abs() <= px(0.5)
        });
        if !already {
            boxes.push(quad.bounds);
        }
    }
    boxes.sort_by(|a, b| f32::from(a.top()).total_cmp(&f32::from(b.top())));
    boxes
}

#[test]
fn markdown_task_check_marks_match_checkbox_under_forced_colors_and_restore_normal_theme() {
    for (palette_name, roles) in all_palettes() {
        let md_slot: SharedMarkdownSlot = Rc::default();
        let mut harness = SceneHarness::open_forced(
            roles,
            size(px(640.), px(420.)),
            move |bounds, window, cx| {
                let md = md_slot
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            Markdown::new("- [x] Done task\n- [ ] Open task", window, cx)
                                .label("Forced tasks")
                        })
                    })
                    .clone();
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "ref_cb_checked",
                                Checkbox::new("md-fc-ref-c", "Ref checked", CheckState::Checked),
                            ))
                            .child(probe_box(
                                bounds,
                                "ref_cb_unchecked",
                                Checkbox::new(
                                    "md-fc-ref-u",
                                    "Ref unchecked",
                                    CheckState::Unchecked,
                                ),
                            )),
                    )
                    .child(probe_box(bounds, "md_tasks", div().w(px(360.)).child(md)))
                    .into_any_element()
            },
        );

        let scene = harness.draw();
        let button_face = role_bytes(roles, RoleSlot::ButtonFace);
        let button_text = role_bytes(roles, RoleSlot::ButtonText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let win_hsla = Hsla::from(role_rgba(roles, RoleSlot::Window));

        // Capture reference Checkbox checked & unchecked indicator visuals.
        let ref_c_region = harness.box_bounds("ref_cb_checked");
        let ref_u_region = harness.box_bounds("ref_cb_unchecked");
        let ref_c_quad = scene
            .border_quads_in(ref_c_region)
            .into_iter()
            .find(|q| q.has_all_borders() && q.solid_bg().is_some())
            .unwrap_or_else(|| {
                panic!("{palette_name}: missing reference checked Checkbox forced_indicator_surface quad")
            });
        let ref_u_quad = scene
            .border_quads_in(ref_u_region)
            .into_iter()
            .find(|q| q.has_all_borders() && q.solid_bg().is_some())
            .unwrap_or_else(|| {
                panic!("{palette_name}: missing reference unchecked Checkbox forced_indicator_surface quad")
            });
        let ref_c_icon = scene
            .icons_in(ref_c_region)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{palette_name}: missing reference checked Checkbox icon"));

        // Locate the 2 task indicator boxes (checked on top, unchecked below).
        let md_region = harness.box_bounds("md_tasks");
        assert_no_opacity_fade_in(&scene, md_region, &format!("{palette_name}: md_tasks"));
        let task_boxes = distinct_indicator_bounds(&scene, md_region);
        assert_eq!(
            task_boxes.len(),
            2,
            "{palette_name}: expected 2 distinct task indicator boxes, got {task_boxes:#?}"
        );
        let checked_box = task_boxes[0];
        let unchecked_box = task_boxes[1];

        // Checked task indicator: painted with Checkbox's forced_indicator_surface
        // (one combined opaque Highlight fill + ButtonText border quad) and HighlightText icon tint.
        let checked_quad = scene
            .border_quads_in(checked_box)
            .into_iter()
            .find(|q| q.has_all_borders() && q.solid_bg().is_some())
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: checked task indicator must paint forced_indicator_surface (combined fill + border quad like Checkbox), got {:?}",
                    scene.quads_in(checked_box)
                )
            });
        let checked_fill = checked_quad.solid_bg().unwrap();
        assert_eq!(
            hsla_bytes(checked_fill),
            highlight,
            "{palette_name}: checked task fill must use Highlight (matching Checkbox)"
        );
        assert_eq!(
            hsla_bytes(checked_fill),
            hsla_bytes(ref_c_quad.solid_bg().unwrap()),
            "{palette_name}: checked task fill must match reference Checkbox fill"
        );
        assert_eq!(
            hsla_bytes(checked_quad.border_color),
            button_text,
            "{palette_name}: checked task border must use ButtonText via forced_indicator_surface (matching Checkbox)"
        );
        assert_eq!(
            hsla_bytes(checked_quad.border_color),
            hsla_bytes(ref_c_quad.border_color),
            "{palette_name}: checked task border must match reference Checkbox border"
        );

        let checked_icons = scene.icons_in(checked_box);
        assert_eq!(
            checked_icons.len(),
            1,
            "{palette_name}: checked task indicator must paint 1 check icon, found {checked_icons:#?}"
        );
        let check_icon = checked_icons[0];
        assert_eq!(
            hsla_bytes(check_icon.color),
            highlight_text,
            "{palette_name}: checked task icon must tint with HighlightText (matching Checkbox)"
        );
        assert_eq!(
            hsla_bytes(check_icon.color),
            hsla_bytes(ref_c_icon.color),
            "{palette_name}: checked task icon tint must match reference Checkbox icon tint"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: checked task icon/fill"),
            roles,
            check_icon.color,
            checked_fill,
            4.5,
        );
        check_contrast_if_audited(
            &format!("{palette_name}: checked task border/Window"),
            roles,
            checked_quad.border_color,
            win_hsla,
            3.0,
        );

        // Unchecked task indicator: forced_indicator_surface (ButtonFace fill + ButtonText border), no check icon.
        let unchecked_quad = scene
            .border_quads_in(unchecked_box)
            .into_iter()
            .find(|q| q.has_all_borders() && q.solid_bg().is_some())
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: unchecked task indicator must paint forced_indicator_surface (combined fill + border quad like Checkbox), got {:?}",
                    scene.quads_in(unchecked_box)
                )
            });
        let unchecked_fill = unchecked_quad.solid_bg().unwrap();
        assert_eq!(
            hsla_bytes(unchecked_fill),
            button_face,
            "{palette_name}: unchecked task fill must use ButtonFace (matching Checkbox)"
        );
        assert_eq!(
            hsla_bytes(unchecked_fill),
            hsla_bytes(ref_u_quad.solid_bg().unwrap()),
            "{palette_name}: unchecked task fill must match reference Checkbox fill"
        );
        assert_eq!(
            hsla_bytes(unchecked_quad.border_color),
            button_text,
            "{palette_name}: unchecked task border must use ButtonText via forced_indicator_surface (matching Checkbox)"
        );
        assert_eq!(
            hsla_bytes(unchecked_quad.border_color),
            hsla_bytes(ref_u_quad.border_color),
            "{palette_name}: unchecked task border must match reference Checkbox border"
        );
        assert!(
            scene.icons_in(unchecked_box).is_empty(),
            "{palette_name}: unchecked task indicator must not paint a check icon"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: unchecked task border/Window"),
            roles,
            unchecked_quad.border_color,
            win_hsla,
            3.0,
        );

        // Round-trip back to normal theme on SENTINELS restores normal theme colors.
        if roles == SENTINELS {
            harness.disable_forced_colors();
            let normal_scene = harness.draw();
            let (theme_border, theme_selected, theme_bg, theme_icon) =
                harness.update_window(|_, cx| {
                    let c = cx.theme().colors();
                    (c.border, c.element_selected, c.element_background, c.icon)
                });
            let md_region_normal = harness.box_bounds("md_tasks");
            let normal_boxes = distinct_indicator_bounds(&normal_scene, md_region_normal);
            assert_eq!(normal_boxes.len(), 2);
            let normal_checked_box = normal_boxes[0];
            let normal_unchecked_box = normal_boxes[1];

            assert!(
                normal_scene
                    .border_quads_in(normal_checked_box)
                    .iter()
                    .any(|q| hsla_bytes(q.border_color) == hsla_bytes(theme_border)),
                "normal theme checked task border must restore theme border token"
            );
            assert!(
                normal_scene
                    .fills_in(normal_checked_box)
                    .iter()
                    .any(|&bg| hsla_bytes(bg) == hsla_bytes(theme_selected)),
                "normal theme checked task fill must restore element_selected"
            );
            assert!(
                normal_scene
                    .fills_in(normal_unchecked_box)
                    .iter()
                    .any(|&bg| hsla_bytes(bg) == hsla_bytes(theme_bg)),
                "normal theme unchecked task fill must restore element_background"
            );
            let normal_icons = normal_scene.icons_in(normal_checked_box);
            assert_eq!(normal_icons.len(), 1);
            assert_eq!(hsla_bytes(normal_icons[0].color), hsla_bytes(theme_icon));
        }
    }
}
