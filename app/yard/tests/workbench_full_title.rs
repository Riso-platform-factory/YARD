mod workbench_support;

use gpui::{
    App, AppContext, Bounds, Global, IntoElement, ParentElement, Pixels, Render, Styled,
    TestAppContext, canvas, div, px,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use workbench_support::*;
use yard_shell::Extension;
use yard_ui::h_flex;

type HorizontalPaint = (Pixels, Pixels, Pixels, Pixels);

#[derive(Clone, Default)]
struct Paint(Rc<RefCell<BTreeMap<&'static str, HorizontalPaint>>>);

impl Global for Paint {}

fn measured_item(id: &'static str, width: f32, paint: &Paint) -> impl IntoElement {
    let paint = paint.clone();
    div().w(px(width)).h(px(20.)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                let visible = bounds.intersect(&window.content_mask().bounds);
                paint.0.borrow_mut().insert(
                    id,
                    (
                        bounds.left(),
                        bounds.right(),
                        visible.left(),
                        visible.right(),
                    ),
                );
            },
        )
        .size_full(),
    )
}

const SLOTS: [(&str, f32); 3] = [("left", 90.), ("center", 430.), ("right", 110.)];

struct Item(usize);

impl Render for Item {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let (slot, width) = SLOTS[self.0];
        measured_item(slot, width, cx.global::<Paint>())
    }
}

struct Baseline;

impl Render for Baseline {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let paint = cx.global::<Paint>();
        let item = |id, index: usize| {
            h_flex()
                .h_full()
                .gap_1()
                .child(measured_item(id, SLOTS[index].1, paint))
        };
        // 3223616's title slot layout on GPUI's server-decorated test window.
        // The macOS SDK determines the traffic-light clearance independently of rem.
        let padding = if cfg!(target_os = "macos") {
            let (_, right, _, _) = paint
                .0
                .borrow()
                .get("wide-left")
                .copied()
                .unwrap_or_default();
            right - px(SLOTS[0].1)
        } else {
            window.rem_size() / 2.
        };
        let side = || h_flex().h_full().flex_1();
        let windows = cfg!(target_os = "windows");
        let right = h_flex().h_full().child(item("baseline-right", 2));
        h_flex()
            .w_full()
            .h(px(34.))
            .flex_none()
            .child(
                side().child(
                    h_flex()
                        .h_full()
                        .pl(padding)
                        .child(item("baseline-left", 0)),
                ),
            )
            .child(item("baseline-center", 1))
            .child(
                side()
                    .justify_end()
                    .child(if windows { right } else { right.pr_2() })
                    .children(windows.then(|| h_flex().children((0..3).map(|_| div().w(px(36.)))))),
            )
    }
}

fn long_title(cx: &mut App, ext: &Extension) {
    ext.place_root(cx, "app-root", "yard.row");
    cx.set_global(Paint::default());
    for (index, (slot, _)) in SLOTS.into_iter().enumerate() {
        let component = format!("probe.title-{slot}");
        ext.register(cx, &component, &[], move |_, _, _, cx| {
            cx.new(|_| Item(index)).into()
        });
        ext.place(cx, &format!("title-{slot}"), &component, TITLE, slot);
    }
    ext.register(cx, "probe.baseline", &[], |_, _, _, cx| {
        cx.new(|_| Baseline).into()
    });
    ext.place(
        cx,
        "full-title-baseline",
        "probe.baseline",
        "app-root",
        "children",
    );
}

#[gpui::test]
fn full_title_slots_keep_their_part_a_layout_at_constrained_widths(cx: &mut TestAppContext) {
    for workbench in [None, Some(yard_app::Arrangement::default())] {
        let mut cx = cx.new_app();
        let app = builder(long_title)
            .application(yard_app::Application {
                workbench,
                ..yard::startup::application()
            })
            .boot(&mut cx);
        resize(app.window().into(), &mut cx, 1200., 900.);
        cx.read(|cx| {
            let mut values = cx.global::<Paint>().0.borrow_mut();
            let wide_left = values["left"];
            if cfg!(target_os = "macos") {
                assert!([px(71.), px(78.)].contains(&wide_left.0));
            }
            values.insert("wide-left", wide_left);
        });
        for width in [500., 300.] {
            resize(app.window().into(), &mut cx, width, 900.);
            cx.read(|cx| {
                let values = cx.global::<Paint>().0.borrow();
                let actual = ["left", "center", "right"].map(|slot| values[slot]);
                let baseline = ["baseline-left", "baseline-center", "baseline-right"].map(|slot| values[slot]);
                assert_eq!(actual, baseline, "viewport {width}px, workbench {workbench:?} (item left and right, visible left and right)");
            });
        }
    }
}
