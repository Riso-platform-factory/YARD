#![cfg(windows)]
mod printing_print_support;
mod printing_windows_support;

use gpui::TestAppContext;
use printing_print_support::{close_window, sample_document, setup_app, start_print};
use printing_windows_support::{TEST_PRODUCT_NAME, drawing, install, wait};
use yard_shell::{
    PrintFailure, PrintResult, WindowsSpoolOperation as Op, windows_layout_for_tests,
};
use yard_ui::{
    RichText,
    print_layout::{Paper, PrintDocument, PrintOptions, layout},
};

fn device_x(point: f32) -> i32 {
    (point * 300.0 / 72.0).round() as i32 - 37
}
fn device_y(point: f32) -> i32 {
    (point * 600.0 / 72.0).round() as i32 - 53
}

#[gpui::test]
fn emf_contains_the_layout_glyphs_positions_and_underlines(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let hooks = install(cx);
    let rich = RichText::new()
        .text("PRIVATE-DOCUMENT\n")
        .bold("Office ffi ")
        .italic("Tiếng Việt ")
        .link("underlined", "https://private.invalid")
        .text("\n")
        .text("next page\n".repeat(150));
    let document = PrintDocument::from_rich_text(&rich);
    let options = PrintOptions {
        paper: Paper::A4,
        page_numbers: true,
    };
    let pages = layout(&document, options).unwrap();
    assert!(pages.page_count() > 1);
    // This seam exposes the already-shaped layout in points; the expectation
    // does its own conversion and never calls the GDI drawing converter.
    let expected = windows_layout_for_tests(&pages);
    assert_eq!(expected.len(), pages.page_count());
    let results = start_print(&ext, window, cx, document, options);
    wait(cx, || !results.borrow().is_empty());
    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    hooks.assert_fonts_removed();
    let bytes = hooks.emf();
    let (glyphs, rectangles) = drawing(&bytes);
    let expected_glyphs: Vec<_> = expected
        .iter()
        .flat_map(|(glyphs, _)| glyphs)
        .map(|&(id, x, y)| (id, device_x(x), device_y(y)))
        .collect();
    assert!(!expected_glyphs.is_empty());
    assert_eq!(glyphs, expected_glyphs);
    let expected_rects: Vec<_> = expected
        .iter()
        .flat_map(|(_, rects)| rects)
        .map(|&(l, t, r, b)| (device_x(l), device_y(t), device_x(r), device_y(b)))
        .collect();
    assert!(!expected_rects.is_empty());
    for rect in expected_rects {
        assert!(
            rectangles.contains(&rect),
            "missing underline {rect:?}: {rectangles:?}"
        );
    }
    let state = hooks.state.lock().unwrap();
    assert_ne!(state.thread, Some(std::thread::current().id()));
    assert!(state.com_sta, "print worker uses a COM STA");
    assert_eq!(
        state
            .operations
            .iter()
            .filter(|op| matches!(op, Op::StartPage))
            .count(),
        pages.page_count()
    );
    assert_eq!(
        state
            .operations
            .iter()
            .filter(|op| matches!(op, Op::EndPage))
            .count(),
        pages.page_count()
    );
    assert!(
        matches!(state.operations.first(), Some(Op::StartDoc(name)) if name == TEST_PRODUCT_NAME)
    );
    assert!(matches!(state.operations.last(), Some(Op::EndDoc)));
    // StartDoc, then exactly one StartPage/EndPage pair for each layout page.
    assert_eq!(state.operations.len(), 2 + pages.page_count() * 2);
    for pair in state.operations[1..state.operations.len() - 1]
        .as_chunks::<2>()
        .0
    {
        assert!(matches!(pair, [Op::StartPage, Op::EndPage]));
    }
}

#[gpui::test]
fn dialog_records_flags_paper_orientation_cancel_apply_and_failure(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let hooks = install(cx);
    for (paper, expected_paper) in [(Paper::A4, 9), (Paper::Letter, 1)] {
        for (answer, expected) in [
            (0, PrintResult::Cancelled),
            (2, PrintResult::Cancelled),
            (3, PrintResult::Failed(PrintFailure::Native)),
        ] {
            hooks.state.lock().unwrap().answer = answer;
            let results = start_print(
                &ext,
                window,
                cx,
                sample_document("dialog", 0),
                PrintOptions {
                    paper,
                    page_numbers: false,
                },
            );
            wait(cx, || !results.borrow().is_empty());
            assert_eq!(*results.borrow(), vec![expected]);
            let state = hooks.state.lock().unwrap();
            let dialog = state.requests.last().unwrap();
            assert_eq!(dialog.window, gpui::AnyWindowHandle::from(window));
            // PD_NOSELECTION | PD_NOPAGENUMS | PD_NOCURRENTPAGE |
            // PD_USEDEVMODECOPIESANDCOLLATE.
            let required = 0x4 | 0x8 | 0x800000 | 0x40000;
            assert_eq!(dialog.flags & required, required);
            assert_eq!(dialog.flags & (0x1 | 0x2 | 0x400000), 0);
            assert_eq!(dialog.paper, expected_paper);
            assert_eq!(dialog.orientation, 1);
            assert!(state.operations.is_empty());
        }
    }
}

#[gpui::test]
fn failed_gdi_page_aborts_and_removes_fonts(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let hooks = install(cx);
    hooks.state.lock().unwrap().fail_page = true;
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("failure", 0),
        PrintOptions::default(),
    );
    wait(cx, || !results.borrow().is_empty());
    assert_eq!(
        *results.borrow(),
        vec![PrintResult::Failed(PrintFailure::Native)]
    );
    hooks.assert_fonts_removed();
    let state = hooks.state.lock().unwrap();
    assert_eq!(
        state
            .operations
            .iter()
            .filter(|op| matches!(op, Op::AbortDoc))
            .count(),
        1
    );
    assert!(!state.operations.iter().any(|op| matches!(op, Op::EndDoc)));
}

#[gpui::test]
fn close_before_startdoc_cancels_once_and_never_starts_job(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let hooks = install(cx);
    hooks.state.lock().unwrap().gate_dialog = true;
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("before", 0),
        PrintOptions::default(),
    );
    wait(cx, || hooks.state.lock().unwrap().blocked);
    close_window(window, cx);
    wait(cx, || !results.borrow().is_empty());
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    hooks.release();
    // A barrier seam reports the worker has finished even when UI cancellation
    // won first; no timing sleep is needed for cleanup assertions.
    wait(cx, || hooks.state.lock().unwrap().done);
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    assert!(hooks.state.lock().unwrap().operations.is_empty());
}

#[gpui::test]
fn close_during_drawing_aborts_removes_fonts_and_cancels_once(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let hooks = install(cx);
    hooks.state.lock().unwrap().gate_page = true;
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("during", 150),
        PrintOptions::default(),
    );
    wait(cx, || hooks.state.lock().unwrap().blocked);
    close_window(window, cx);
    wait(cx, || !results.borrow().is_empty());
    hooks.release();
    wait(cx, || hooks.state.lock().unwrap().done);
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    hooks.assert_fonts_removed();
    let state = hooks.state.lock().unwrap();
    assert_eq!(
        state
            .operations
            .iter()
            .filter(|op| matches!(op, Op::AbortDoc))
            .count(),
        1
    );
    assert!(!state.operations.iter().any(|op| matches!(op, Op::EndDoc)));
}

#[test]
#[ignore = "not run: no Microsoft Print to PDF printer (select explicitly on a Windows runner with this printer)"]
fn microsoft_print_to_pdf_has_the_layout_page_count_and_size() {
    use windows::{
        Win32::Graphics::Printing::{ClosePrinter, OpenPrinterW, PRINTER_HANDLE},
        core::w,
    };
    let mut printer = PRINTER_HANDLE::default();
    if let Err(error) = unsafe { OpenPrinterW(w!("Microsoft Print to PDF"), &mut printer, None) } {
        // ERROR_INVALID_PRINTER_NAME is the only optional-printer skip.
        assert_eq!(
            error.code(),
            windows::core::HRESULT::from_win32(1801),
            "printer enumeration failed: {error}"
        );
        eprintln!("not run: no Microsoft Print to PDF printer");
        return;
    }
    unsafe {
        ClosePrinter(printer).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("native.pdf");
    let document = sample_document("pdf-driver", 150);
    for paper in [Paper::A4, Paper::Letter] {
        let options = PrintOptions {
            paper,
            page_numbers: false,
        };
        let pages = layout(&document, options).unwrap();
        assert_eq!(
            yard_shell::windows_print_to_pdf_for_tests(&pages, "YARD test", &path),
            PrintResult::HandedOff
        );
        let pdf = lopdf::Document::load(&path).unwrap();
        assert_eq!(pdf.get_pages().len(), pages.page_count());
        let (width, height) = paper.size_pt();
        for id in pdf.get_pages().values() {
            let page = pdf.get_object(*id).unwrap().as_dict().unwrap();
            let media = page.get(b"MediaBox").unwrap().as_array().unwrap();
            assert!((media[2].as_float().unwrap() - width).abs() < 1.0);
            assert!((media[3].as_float().unwrap() - height).abs() < 1.0);
        }
        std::fs::remove_file(&path).unwrap();
    }
}

#[gpui::test]
fn spool_job_uses_product_identity_after_document_window_title_override(cx: &mut TestAppContext) {
    const PRODUCT: &str = "Acceptance Product 69 Ω";
    const CANARY: &str = "private-document-title-canary-69";
    let (ext, window) = setup_app(cx);
    let hooks = install(cx);
    cx.update(|cx| {
        // Required production seam: set_print_product_name(cx: &mut gpui::App,
        // product_name: &str). This sets the identity used by the real submit
        // path independently of the mutable application window title.
        yard_shell::set_print_product_name(cx, PRODUCT);
        yard_shell::set_window_title(cx, CANARY);
    });
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document(CANARY, 0),
        PrintOptions::default(),
    );
    wait(cx, || hooks.state.lock().unwrap().done);
    wait(cx, || !results.borrow().is_empty());
    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    let state = hooks.state.lock().unwrap();
    let names: Vec<_> = state
        .operations
        .iter()
        .filter_map(|op| match op {
            Op::StartDoc(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, vec![PRODUCT]);
    assert!(names.iter().all(|name| !name.contains(CANARY)));
}
