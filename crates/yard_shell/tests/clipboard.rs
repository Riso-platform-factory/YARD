mod clipboard_support;

use clipboard_support::{TestClipboard, grayscale_png, local_path};
use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat, TestAppContext};
use yard_shell::{ClipboardKind, ClipboardRefusal, ClipboardValue, Extension};

fn grayscale_png_header(width: u32, height: u32) -> Vec<u8> {
    let mut png = grayscale_png(1, 1);
    png.truncate(33);
    png[16..20].copy_from_slice(&width.to_be_bytes());
    png[20..24].copy_from_slice(&height.to_be_bytes());

    // The IHDR CRC covers the chunk type and its 13 data bytes.
    let mut crc = u32::MAX;
    for byte in &png[12..29] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let polynomial = if crc & 1 == 0 { 0 } else { 0xedb8_8320 };
            crc = (crc >> 1) ^ polynomial;
        }
    }
    png[29..33].copy_from_slice(&(!crc).to_be_bytes());
    png
}

#[gpui::test]
fn clipboard_round_trips_and_returns_none_for_a_missing_kind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let ext = Extension::new(cx, "clipboard-test").unwrap();
        let writes = TestClipboard::install(cx, true, true);
        let png = grayscale_png(2, 3);
        let paths = vec![local_path("z.png"), local_path("a.png")];

        assert_eq!(ext.read_clipboard(cx, ClipboardKind::Text), Ok(None));
        for text in ["Tiếng Việt 🖼", ""] {
            let value = ClipboardValue::Text(text.to_owned());
            assert_eq!(ext.write_clipboard(cx, value.clone()), Ok(()));
            assert_eq!(
                cx.read_from_clipboard(),
                Some(ClipboardItem::new_string(text.to_owned()))
            );
            assert_eq!(ext.read_clipboard(cx, ClipboardKind::Text), Ok(Some(value)));
            assert_eq!(ext.read_clipboard(cx, ClipboardKind::Image), Ok(None));
        }

        assert_eq!(
            ext.write_clipboard(cx, ClipboardValue::Image(png.clone().into())),
            Ok(())
        );
        let item = cx.read_from_clipboard().unwrap();
        assert!(matches!(item.entries(), [ClipboardEntry::Image(_)]));
        let ClipboardValue::Image(encoded) = ext
            .read_clipboard(cx, ClipboardKind::Image)
            .unwrap()
            .unwrap()
        else {
            panic!("expected a PNG clipboard value");
        };
        assert_eq!(encoded.as_ref(), png.as_slice());
        assert_eq!(ext.read_clipboard(cx, ClipboardKind::Files), Ok(None));

        let value = ClipboardValue::Files(paths.clone());
        assert_eq!(ext.write_clipboard(cx, value.clone()), Ok(()));
        assert_eq!(
            cx.read_from_clipboard().unwrap().entries(),
            &[ClipboardEntry::ExternalPaths(ExternalPaths(
                paths.into_iter().collect()
            ))]
        );
        assert_eq!(
            ext.read_clipboard(cx, ClipboardKind::Files),
            Ok(Some(value))
        );
        // GPUI's ClipboardItem::text falls back to rendering ExternalPaths.
        assert_eq!(ext.read_clipboard(cx, ClipboardKind::Text), Ok(None));
        assert_eq!(writes.get(), 4, "each successful copy must write once");
    });
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn clipboard_refuses_inputs_over_each_limit_on_read_and_write(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let ext = Extension::new(cx, "clipboard-limits-test").unwrap();
        let writes = TestClipboard::install(cx, true, true);
        let previous = ClipboardItem::new_string("keep the previous clipboard".into());

        let mut check = |label, kind, value, item| {
            cx.write_to_clipboard(previous.clone());
            assert_eq!(
                ext.write_clipboard(cx, value),
                Err(ClipboardRefusal::TooLarge),
                "{label}: write refusal"
            );
            assert_eq!(
                cx.read_from_clipboard().as_ref(),
                Some(&previous),
                "{label}: refused write changed the clipboard"
            );
            assert_eq!(
                writes.get(),
                0,
                "{label}: refused write reached the adapter"
            );
            cx.write_to_clipboard(item);
            assert!(
                matches!(
                    ext.read_clipboard(cx, kind),
                    Err(ClipboardRefusal::TooLarge)
                ),
                "{label}: expected a fixed size refusal on read"
            );
        };

        let oversized_text = "é".repeat(2 * 1024 * 1024 + 1);
        check(
            "UTF-8 byte limit",
            ClipboardKind::Text,
            ClipboardValue::Text(oversized_text.clone()),
            ClipboardItem::new_string(oversized_text),
        );

        let mut oversized_encoded = grayscale_png(1, 1);
        oversized_encoded.resize(16 * 1024 * 1024 + 1, 0);
        for (label, png) in [
            ("encoded byte limit", oversized_encoded),
            ("IHDR width limit", grayscale_png_header(8193, 1)),
            ("IHDR height limit", grayscale_png_header(1, 8193)),
            ("IHDR total pixel limit", grayscale_png_header(4097, 4096)),
        ] {
            let item = ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png.clone()));
            check(
                label,
                ClipboardKind::Image,
                ClipboardValue::Image(png.into()),
                item,
            );
        }

        let paths = (0..257)
            .map(|index| local_path(&index.to_string()))
            .collect::<Vec<_>>();
        let item = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                paths.iter().cloned().collect(),
            ))],
        };
        check(
            "file count limit",
            ClipboardKind::Files,
            ClipboardValue::Files(paths),
            item,
        );
    });
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn clipboard_checks_png_headers_without_decoding_pixels(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let ext = Extension::new(cx, "clipboard-png-header-test").unwrap();
        TestClipboard::install(cx, true, true);
        // The IHDR is valid and at both limits. There is no pixel data to decode.
        let png = grayscale_png_header(8192, 2048);
        let item = ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png.clone()));
        let value = ClipboardValue::Image(png.into());
        cx.write_to_clipboard(item.clone());
        let read = ext.read_clipboard(cx, ClipboardKind::Image);
        cx.write_to_clipboard(ClipboardItem::new_string("previous".into()));
        let write = ext.write_clipboard(cx, value.clone());
        assert_eq!((read, write), (Ok(Some(value)), Ok(())));
        assert_eq!(cx.read_from_clipboard(), Some(item));
    });
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn clipboard_refuses_other_image_formats_without_decoding(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let ext = Extension::new(cx, "clipboard-image-format-test").unwrap();
        TestClipboard::install(cx, true, true);
        // Recognizable signatures with no decodable raster payload.
        let formats = [
            (ImageFormat::Tiff, b"II\x2a\0".as_slice()),
            (ImageFormat::Bmp, b"BM".as_slice()),
            (ImageFormat::Jpeg, b"\xff\xd8\xff".as_slice()),
        ];
        let results = formats.map(|(format, bytes)| {
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                format,
                bytes.to_vec(),
            )));
            ext.read_clipboard(cx, ClipboardKind::Image)
        });
        assert_eq!(
            results,
            [const { Err(ClipboardRefusal::Unavailable) }; 3],
            "TIFF, BMP, JPEG"
        );
    });
}

#[gpui::test]
fn clipboard_preserves_previous_item_when_a_platform_cannot_write_a_kind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let ext = Extension::new(cx, "clipboard-availability-test").unwrap();
        let previous = ClipboardItem::new_string("keep the previous clipboard".into());
        for (platform, supports_images) in [("macOS", true), ("Windows", true), ("Linux", false)] {
            let writes = TestClipboard::install(cx, supports_images, false);
            cx.write_to_clipboard(previous.clone());
            assert_eq!(
                ext.write_clipboard(cx, ClipboardValue::Files(vec![local_path("private")])),
                Err(ClipboardRefusal::Unavailable),
                "{platform}: file list writes must report unavailable"
            );
            assert_eq!(
                cx.read_from_clipboard().as_ref(),
                Some(&previous),
                "{platform}: file list writes must preserve the original item, without writing path text"
            );
            if !supports_images {
                assert_eq!(
                    ext.write_clipboard(cx, ClipboardValue::Image(grayscale_png(1, 1).into())),
                    Err(ClipboardRefusal::Unavailable)
                );
                assert_eq!(cx.read_from_clipboard().as_ref(), Some(&previous));
            }
            assert_eq!(writes.get(), 0, "{platform}: unavailable write reached the adapter");
        }
    });
}

#[cfg(unix)]
#[gpui::test]
fn clipboard_preserves_non_utf8_path_bytes(cx: &mut TestAppContext) {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};

    cx.update(|cx| {
        let ext = Extension::new(cx, "clipboard-path-test").unwrap();
        TestClipboard::install(cx, true, true);
        let paths = vec![PathBuf::from(OsString::from_vec(
            b"/tmp/notes-\xff.png".to_vec(),
        ))];
        let value = ClipboardValue::Files(paths.clone());

        assert_eq!(ext.write_clipboard(cx, value.clone()), Ok(()));
        assert_eq!(
            cx.read_from_clipboard().unwrap().entries(),
            &[ClipboardEntry::ExternalPaths(ExternalPaths(
                paths.into_iter().collect()
            ))]
        );
        assert_eq!(
            ext.read_clipboard(cx, ClipboardKind::Files),
            Ok(Some(value))
        );
    });
}
