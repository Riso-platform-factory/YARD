yard_log_capture::install_before_main!();

use gpui::{Along, AppContext, IntoElement, ParentElement, Styled};
use std::{cell::RefCell, fmt::Write, rc::Rc};
use yard_ui::{AxisChild, AxisSize};

// The minimums these tests rely on: 80 px across and 100 px down.
fn with_minimums(axis: gpui::Axis, sizes: Vec<AxisSize>) -> Vec<AxisChild> {
    let min = match axis {
        gpui::Axis::Horizontal => gpui::px(80.),
        gpui::Axis::Vertical => gpui::px(100.),
    };
    sizes
        .into_iter()
        .map(|size| AxisChild {
            size,
            min,
            collapsed: false,
        })
        .collect()
}

struct Probe {
    axis: gpui::Axis,
    count: usize,
    bounds: Rc<RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>,
}

impl gpui::Render for Probe {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.bounds.borrow_mut().clear();
        let children = (0..self.count)
            .map(|_| {
                let bounds = self.bounds.clone();
                gpui::canvas(
                    move |value, _, _| bounds.borrow_mut().push(value),
                    |_, _, _, _| {},
                )
                .size_full()
                .into_any_element()
            })
            .collect();
        gpui::div().size_full().child(yard_ui::axis(
            "probe",
            self.axis,
            Rc::new(RefCell::new(with_minimums(
                self.axis,
                vec![AxisSize::Flex(1.); self.count],
            ))),
            children,
        ))
    }
}

#[gpui::test]
fn equal_shares_and_dividers(cx: &mut gpui::TestAppContext) {
    cx.update(yard_ui::init);
    for (axis, count, width, height) in [
        (gpui::Axis::Horizontal, 3, 302., 180.),
        (gpui::Axis::Vertical, 2, 210., 181.),
        (gpui::Axis::Horizontal, 1, 302., 180.),
        (gpui::Axis::Horizontal, 0, 302., 180.),
    ] {
        let bounds = Rc::new(RefCell::new(Vec::new()));
        let window = {
            let __yard_open = {
                let bounds = bounds.clone();
                cx.update(|cx| {
                    cx.open_window(gpui::WindowOptions::default(), move |_, cx| {
                        cx.new(|_| Probe {
                            axis,
                            count,
                            bounds,
                        })
                    })
                })
            };
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let size = gpui::size(gpui::px(width), gpui::px(height));
        cx.simulate_window_resize(window.into(), size);
        let lines = yard_log_capture::capture_trace(|trace| {
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    let bounds = bounds.borrow();
                    assert_eq!(bounds.len(), count);
                    let share = if count == 0 {
                        gpui::px(0.)
                    } else {
                        (size.along(axis) / count as f32).round()
                    };
                    for (index, bounds) in bounds.iter().enumerate() {
                        assert_eq!(bounds.origin.along(axis), share * index as f32);
                        assert_eq!(bounds.size, size.apply_along(axis, |_| share));
                    }
                    let quads = window.painted_quads();
                    assert_eq!(quads.len(), count.saturating_sub(1));
                    for (index, quad) in quads.iter().enumerate() {
                        let expected = gpui::Bounds {
                            origin: gpui::point(gpui::px(0.), gpui::px(0.))
                                .apply_along(axis, |_| share * (index + 1) as f32),
                            size: size.apply_along(axis, |_| gpui::px(1.)),
                        };
                        assert_eq!(quad.bounds, expected.scale(window.scale_factor()));
                        assert_eq!(quad.background, yard_ui::palette(cx).border.into());
                    }
                })
                .unwrap();

            trace
                .lines()
                .into_iter()
                .filter(|line| line.target == "yard_ui::axis")
                .map(|line| {
                    let mut out = format!("{} message={}", line.level, line.message);
                    for (name, value) in &line.fields {
                        write!(&mut out, " {name}={value}").unwrap();
                    }
                    out
                })
                .collect::<Vec<_>>()
        });
        let share = if count == 0 {
            gpui::px(0.)
        } else {
            (size.along(axis) / count as f32).round()
        };
        let child_size = size.apply_along(axis, |_| share);
        let minimum = match axis {
            gpui::Axis::Horizontal => 80.,
            gpui::Axis::Vertical => 100.,
        };
        let expected: Vec<_> = (count > 0)
            .then(|| {
                format!(
                    "TRACE message=child minimums mins={:?} split=probe",
                    vec![minimum as f32; count]
                )
            })
            .into_iter()
            .chain((0..count).map(|index| {
                format!(
                    "TRACE message=axis child size height={} id=probe index={index} width={}",
                    child_size.height, child_size.width
                )
            }))
            .collect();
        assert_eq!(lines, expected);
    }
}
