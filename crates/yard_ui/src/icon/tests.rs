use super::*;
use crate::{IconId, TextColor, icon_id, v_flex};
use gpui::{AppContext, AssetSource, IntoElement, ParentElement};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

/// The 23 built-in Zed icons that existed before Lucide was bundled; their
/// variant names, ids, paths, and bytes must remain unchanged.
const EXISTING_ZED: [(IconName, &str, &str); 23] = [
    (
        IconName::ArrowDown,
        "yard.arrow_down",
        "icons/arrow_down.svg",
    ),
    (IconName::ArrowUp, "yard.arrow_up", "icons/arrow_up.svg"),
    (IconName::Check, "yard.check", "icons/check.svg"),
    (
        IconName::ChevronDown,
        "yard.chevron_down",
        "icons/chevron_down.svg",
    ),
    (
        IconName::ChevronRight,
        "yard.chevron_right",
        "icons/chevron_right.svg",
    ),
    (IconName::Close, "yard.close", "icons/close.svg"),
    (IconName::Dash, "yard.dash", "icons/dash.svg"),
    (
        IconName::GenericClose,
        "yard.generic_close",
        "icons/generic_close.svg",
    ),
    (
        IconName::GenericMaximize,
        "yard.generic_maximize",
        "icons/generic_maximize.svg",
    ),
    (
        IconName::GenericMinimize,
        "yard.generic_minimize",
        "icons/generic_minimize.svg",
    ),
    (
        IconName::GenericRestore,
        "yard.generic_restore",
        "icons/generic_restore.svg",
    ),
    (IconName::Image, "yard.image", "icons/image.svg"),
    (IconName::Info, "yard.info", "icons/info.svg"),
    (
        IconName::LoadCircle,
        "yard.load_circle",
        "icons/load_circle.svg",
    ),
    (IconName::Menu, "yard.menu", "icons/menu.svg"),
    (IconName::Person, "yard.person", "icons/person.svg"),
    (IconName::Plus, "yard.plus", "icons/plus.svg"),
    (
        IconName::ThreadsSidebarLeftClosed,
        "yard.threads_sidebar_left_closed",
        "icons/threads_sidebar_left_closed.svg",
    ),
    (
        IconName::ThreadsSidebarLeftOpen,
        "yard.threads_sidebar_left_open",
        "icons/threads_sidebar_left_open.svg",
    ),
    (
        IconName::ThreadsSidebarRightClosed,
        "yard.threads_sidebar_right_closed",
        "icons/threads_sidebar_right_closed.svg",
    ),
    (
        IconName::ThreadsSidebarRightOpen,
        "yard.threads_sidebar_right_open",
        "icons/threads_sidebar_right_open.svg",
    ),
    (IconName::Warning, "yard.warning", "icons/warning.svg"),
    (IconName::XCircle, "yard.x_circle", "icons/x_circle.svg"),
];

/// Zed keycap SVGs bundled in `Assets` for `KeyHint`; their names are reserved
/// and they are not `IconName` variants.
const ZED_KEYCAPS: [&str; 14] = [
    "arrow_left",
    "arrow_right",
    "backspace",
    "command",
    "control",
    "delete",
    "escape",
    "option",
    "page_down",
    "page_up",
    "return",
    "shift",
    "space",
    "tab",
];

const MAX_SVG_BYTES: usize = 16 * 1024;

const SIZES: [(IconSize, f32); 5] = [
    (IconSize::Indicator, 0.625),
    (IconSize::XSmall, 0.75),
    (IconSize::Small, 0.875),
    (IconSize::Medium, 1.),
    (IconSize::XLarge, 3.),
];

const ALL_COLORS: [TextColor; 9] = [
    TextColor::Default,
    TextColor::Muted,
    TextColor::Accent,
    TextColor::Disabled,
    TextColor::Placeholder,
    TextColor::Error,
    TextColor::Warning,
    TextColor::Success,
    TextColor::Info,
];

/// Representative Zed + Lucide icon ids covering every SVG shape element used
/// by Lucide (`path`, `circle`, `rect`, `line`, `polyline`, `ellipse`) plus
/// child `fill="currentColor"` dots (`brain_circuit`) and Zed's new `ellipsis`.
const REPRESENTATIVE_ZED_IDS: [&str; 6] = [
    "yard.close",
    "yard.plus",
    "yard.check",
    "yard.info",
    "yard.warning",
    "yard.ellipsis",
];
const REPRESENTATIVE_LUCIDE_IDS: [&str; 6] = [
    "yard.calendar",      // path, rect
    "yard.alarm_clock",   // path, circle
    "yard.badge_plus",    // path, line
    "yard.inbox",         // path, polyline
    "yard.database",      // path, ellipse
    "yard.brain_circuit", // path, circle with fill="currentColor"
];

fn assets_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
}

fn svg_stems(dir: &Path, allowed_others: &[&str]) -> BTreeSet<String> {
    let entries = fs::read_dir(dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display()));
    let mut stems = BTreeSet::new();
    for entry in entries {
        let entry = entry.expect("read directory entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if allowed_others.contains(&name.as_str()) {
            continue;
        }
        let path = entry.path();
        assert!(
            path.is_file(),
            "{}: expected flat SVG files",
            path.display()
        );
        let stem = name
            .strip_suffix(".svg")
            .unwrap_or_else(|| panic!("{}: unexpected non-SVG file", path.display()));
        stems.insert(stem.to_owned());
    }
    stems
}

fn expected_stems_from_assets() -> (BTreeSet<String>, BTreeSet<String>) {
    let all_zed = svg_stems(&assets_dir().join("icons"), &["NOTICE", "LICENSES"]);
    let zed_icons: BTreeSet<String> = all_zed
        .into_iter()
        .filter(|stem| !ZED_KEYCAPS.contains(&stem.as_str()))
        .collect();
    let lucide_icons = svg_stems(&assets_dir().join("lucide"), &["NOTICE"]);
    assert!(
        zed_icons.contains("ellipsis"),
        "expected assets/icons/ellipsis.svg from part A"
    );
    assert_eq!(
        zed_icons.len(),
        EXISTING_ZED.len() + 2,
        "expected existing 23 Zed icons plus ellipsis and chevron_left in assets/icons"
    );
    assert!(
        !lucide_icons.is_empty(),
        "expected converted Lucide SVGs in assets/lucide"
    );
    assert!(
        zed_icons.is_disjoint(&lucide_icons),
        "Zed and Lucide icon stems must be disjoint"
    );
    (zed_icons, lucide_icons)
}

fn disk_bytes_for_stem(stem: &str, zed_icons: &BTreeSet<String>) -> Vec<u8> {
    let folder = if zed_icons.contains(stem) {
        "icons"
    } else {
        "lucide"
    };
    let path = assets_dir().join(folder).join(format!("{stem}.svg"));
    fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn snake_to_pascal(snake: &str) -> String {
    snake
        .split('_')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = String::with_capacity(part.len());
                    out.push(first.to_ascii_uppercase());
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .collect()
}

#[test]
fn existing_zed_names_ids_paths_and_bytes_are_unchanged() {
    let icons_dir = assets_dir().join("icons");
    for (name, expected_id, expected_path) in EXISTING_ZED {
        assert_eq!(name.id(), expected_id, "{name:?}");
        assert_eq!(IconId::from(name).as_str(), expected_id, "{name:?}");
        assert_eq!(name.path(), expected_path, "{name:?}");
        assert_eq!(
            IconName::ALL
                .iter()
                .filter(|listed| **listed == name)
                .count(),
            1,
            "{name:?} must appear in IconName::ALL exactly once"
        );
        let stem = expected_id.strip_prefix("yard.").unwrap();
        assert_eq!(format!("{name:?}"), snake_to_pascal(stem), "{name:?}");
        let disk = fs::read(icons_dir.join(format!("{stem}.svg"))).unwrap();
        assert_eq!(
            name.bytes(),
            disk.as_slice(),
            "{name:?} bytes must match Zed's assets/icons/{stem}.svg"
        );
        let loaded = Assets
            .load(expected_path)
            .unwrap()
            .unwrap_or_else(|| panic!("no asset at {expected_path}"));
        assert_eq!(
            loaded.as_ref(),
            disk.as_slice(),
            "Assets.load({expected_path:?}) must match Zed's file"
        );
    }
}

#[test]
fn zed_keycaps_stay_bundled_in_assets_and_out_of_icon_name() {
    let icons_dir = assets_dir().join("icons");
    let listed = Assets.list("icons/").unwrap();
    for keycap in ZED_KEYCAPS {
        let path = format!("icons/{keycap}.svg");
        let id = format!("yard.{keycap}");
        assert!(
            !IconName::ALL.iter().any(|icon| icon.id() == id),
            "keycap {keycap} must not be an IconName variant"
        );
        let disk = fs::read(icons_dir.join(format!("{keycap}.svg"))).unwrap();
        let loaded = Assets
            .load(&path)
            .unwrap()
            .unwrap_or_else(|| panic!("keycap asset {path} must remain bundled"));
        assert_eq!(loaded.as_ref(), disk.as_slice(), "{path}");
        assert!(
            listed.iter().any(|entry| entry.as_str() == path),
            "keycap {path} must be listed by Assets::list"
        );
    }
}

#[test]
fn all_is_sorted_unique_and_covers_zed_and_lucide_with_contract_names() {
    assert_eq!(snake_to_pascal("arrow_down_0_1"), "ArrowDown01");
    assert_eq!(snake_to_pascal("arrow_down_1_0"), "ArrowDown10");
    assert_eq!(snake_to_pascal("a_arrow_down"), "AArrowDown");
    assert_eq!(snake_to_pascal("ellipsis"), "Ellipsis");

    for pair in IconName::ALL.windows(2) {
        assert!(
            pair[0].id() < pair[1].id(),
            "IconName::ALL must be strictly sorted by id: {:?} ({}) >= {:?} ({})",
            pair[0],
            pair[0].id(),
            pair[1],
            pair[1].id()
        );
        assert!(
            pair[0].path() < pair[1].path(),
            "IconName::ALL must be strictly sorted by path: {:?} ({}) >= {:?} ({})",
            pair[0],
            pair[0].path(),
            pair[1],
            pair[1].path()
        );
    }

    let (zed_icons, lucide_icons) = expected_stems_from_assets();
    let expected: BTreeSet<String> = zed_icons.union(&lucide_icons).cloned().collect();

    let mut actual = BTreeSet::new();
    for &icon in IconName::ALL {
        let id = icon.id();
        let snake = id
            .strip_prefix("yard.")
            .unwrap_or_else(|| panic!("{icon:?} id {id:?} must start with `yard.`"));
        assert_eq!(
            icon.path(),
            format!("icons/{snake}.svg"),
            "{icon:?} path must match its snake_case id"
        );
        assert_eq!(
            format!("{icon:?}"),
            snake_to_pascal(snake),
            "{icon:?} variant name must match PascalCase of {snake}"
        );
        assert!(
            actual.insert(snake.to_owned()),
            "duplicate snake_case icon {snake}"
        );
    }

    let missing: Vec<_> = expected.difference(&actual).take(10).cloned().collect();
    let extra: Vec<_> = actual.difference(&expected).take(10).cloned().collect();
    assert_eq!(
        IconName::ALL.len(),
        expected.len(),
        "IconName::ALL count mismatch (expected {} = {} Zed + {} Lucide, got {}); missing sample: {missing:?}, extra sample: {extra:?}",
        expected.len(),
        zed_icons.len(),
        lucide_icons.len(),
        IconName::ALL.len()
    );
    assert!(
        missing.is_empty() && extra.is_empty(),
        "IconName::ALL stems mismatch; missing: {missing:?}, extra: {extra:?}"
    );
}

#[test]
fn assets_and_lookups_agree_with_all_and_reject_unknown_ids_and_paths() {
    let (zed_icons, lucide_icons) = expected_stems_from_assets();
    let expected_count = zed_icons.len() + lucide_icons.len();
    assert_eq!(
        IconName::ALL.len(),
        expected_count,
        "IconName::ALL must hold all {expected_count} icons"
    );

    let listed = Assets.list("icons/").unwrap();
    let listed_set: BTreeSet<&str> = listed.iter().map(|entry| entry.as_str()).collect();
    assert_eq!(
        listed_set.len(),
        listed.len(),
        "Assets::list(\"icons/\") must not contain duplicates"
    );

    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
    );
    cx.update(crate::init);

    cx.update(|cx| {
        for &icon in IconName::ALL {
            let id = icon.id();
            let path = icon.path();
            let snake = id.strip_prefix("yard.").unwrap();
            let disk = disk_bytes_for_stem(snake, &zed_icons);

            let resolved =
                icon_id(cx, id).unwrap_or_else(|| panic!("icon_id(cx, {id:?}) returned None"));
            assert_eq!(resolved, IconId::from(icon), "icon_id mismatch for {id}");
            assert_eq!(resolved.as_str(), id);

            let loaded = Assets
                .load(path)
                .unwrap()
                .unwrap_or_else(|| panic!("Assets::load({path:?}) returned None"));
            assert_eq!(
                loaded.as_ref(),
                disk.as_slice(),
                "Assets::load({path:?}) must match on-disk file"
            );
            assert_eq!(
                bundled(path),
                Some(icon.bytes()),
                "bundled({path:?}) must agree with IconName::bytes()"
            );
            assert_eq!(icon.bytes(), disk.as_slice(), "{id} bytes mismatch");
            assert!(
                !loaded.is_empty() && loaded.len() <= MAX_SVG_BYTES,
                "{path} length {} outside 1..={MAX_SVG_BYTES}",
                loaded.len()
            );
            assert!(loaded.starts_with(b"<svg"), "{path} is not an SVG");
            assert!(
                listed_set.contains(path),
                "{path} must be listed by Assets::list(\"icons/\")"
            );
        }

        for unknown_id in [
            "",
            "yard.",
            "yard.0",
            "yard.a",
            "yard.aaaa_missing",
            "yard.arrow_down_01",
            "yard.clsoe",
            "yard.zzzz_missing",
            "yard.x",
            "yard.minus",
            "yard.user",
            "yard.delete",
            "yard.arrow_left",
            "calendar",
            "icons/check.svg",
        ] {
            assert!(
                icon_id(cx, unknown_id).is_none(),
                "unknown id {unknown_id:?} must return None"
            );
        }
    });

    for unknown_path in [
        "",
        "icons/",
        "icons/0.svg",
        "icons/nope.svg",
        "icons/zzzz.svg",
        "icons/x.svg",
        "icons/minus.svg",
        "icons/user.svg",
        "icons/check",
        "lucide/calendar.svg",
    ] {
        assert!(
            bundled(unknown_path).is_none(),
            "bundled({unknown_path:?}) must return None"
        );
        assert!(
            Assets.load(unknown_path).unwrap().is_none(),
            "Assets::load({unknown_path:?}) must return None"
        );
    }
}

#[test]
fn every_icon_parses_with_gpui_svg_renderer_and_distinct_bytes_have_unique_hashes() {
    let (zed_icons, lucide_icons) = expected_stems_from_assets();
    assert_eq!(
        IconName::ALL.len(),
        zed_icons.len() + lucide_icons.len(),
        "IconName::ALL must hold every Zed and Lucide icon"
    );

    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
    );
    cx.update(crate::init);

    let mut parse_errors = Vec::new();
    let mut hash_collisions = Vec::new();
    let mut seen_hashes: BTreeMap<u64, (&'static str, &'static [u8])> = BTreeMap::new();

    cx.update(|cx| {
        let renderer = cx.svg_renderer();
        for &icon in IconName::ALL {
            let bytes = icon.bytes();
            if let Err(err) = renderer.parse_svg(bytes) {
                parse_errors.push(format!("{} ({}): {err}", icon.id(), icon.path()));
            }
            let mut hasher = DefaultHasher::new();
            bytes.hash(&mut hasher);
            let digest = hasher.finish();
            if let Some(&(prev_id, prev_bytes)) = seen_hashes.get(&digest) {
                if prev_bytes != bytes {
                    hash_collisions.push(format!(
                        "{prev_id} and {} have distinct bytes with DefaultHasher digest {digest:#018x}",
                        icon.id()
                    ));
                }
            } else {
                seen_hashes.insert(digest, (icon.id(), bytes));
            }
        }
    });

    assert!(
        parse_errors.is_empty(),
        "GPUI SvgRenderer failed to parse {} icon(s):\n{}",
        parse_errors.len(),
        parse_errors.join("\n")
    );
    assert!(
        hash_collisions.is_empty(),
        "distinct icon bytes must never share a DefaultHasher digest:\n{}",
        hash_collisions.join("\n")
    );
}

#[test]
fn every_size_gives_zeds_rems() {
    for (size, expected) in SIZES {
        assert_eq!(size.rems(), gpui::rems(expected), "{size:?}");
    }
}

#[test]
fn the_default_size_is_medium() {
    assert_eq!(IconSize::default(), IconSize::Medium);
}

struct AllIconsDefault;

impl gpui::Render for AllIconsDefault {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex().children(IconName::ALL.iter().map(|&name| Icon::new(name)))
    }
}

// Every built-in icon draws once headlessly at the default size so GPUI's
// SVG pipeline parses and rasterizes every bundled icon.
#[test]
fn every_icon_draws_once_headlessly_at_default_size() {
    let (zed_icons, lucide_icons) = expected_stems_from_assets();
    assert_eq!(
        IconName::ALL.len(),
        zed_icons.len() + lucide_icons.len(),
        "IconName::ALL must hold every Zed and Lucide icon"
    );

    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
    );
    cx.update(crate::init);
    let window = cx
        .open_window(gpui::size(gpui::px(1024.), gpui::px(768.)), |_, cx| {
            cx.new(|_| AllIconsDefault)
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.refresh();
        let _arena_clear_needed = window.draw(cx);
    })
    .unwrap();
}

struct RepresentativeIcons(Vec<IconName>);

impl gpui::Render for RepresentativeIcons {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut children = Vec::new();
        for &name in &self.0 {
            for (size, _) in SIZES {
                for color in ALL_COLORS {
                    children.push(Icon::new(name).size(size).color(color).into_any_element());
                }
            }
        }
        v_flex().children(children)
    }
}

#[test]
fn representative_zed_and_lucide_icons_draw_at_every_size_and_color() {
    let mut representative = Vec::new();
    for id in REPRESENTATIVE_ZED_IDS
        .into_iter()
        .chain(REPRESENTATIVE_LUCIDE_IDS)
    {
        let icon = IconName::ALL
            .iter()
            .copied()
            .find(|icon| icon.id() == id)
            .unwrap_or_else(|| panic!("representative icon {id} must exist in IconName::ALL"));
        representative.push(icon);
    }

    // Confirm the chosen Lucide representatives actually exercise every SVG
    // shape tag used across Lucide plus child `fill="currentColor"`.
    let mut seen_tags = BTreeSet::new();
    let mut saw_child_current_color = false;
    for &id in &REPRESENTATIVE_LUCIDE_IDS {
        let icon = representative
            .iter()
            .copied()
            .find(|icon| icon.id() == id)
            .unwrap();
        let xml = std::str::from_utf8(icon.bytes()).unwrap();
        let doc = roxmltree::Document::parse(xml).unwrap();
        for node in doc.descendants().filter(|node| node.is_element()) {
            let tag = node.tag_name().name();
            if matches!(
                tag,
                "path" | "circle" | "rect" | "line" | "polyline" | "ellipse"
            ) {
                seen_tags.insert(tag.to_owned());
                if node.attribute("fill") == Some("currentColor") {
                    saw_child_current_color = true;
                }
            }
        }
    }
    for required in ["path", "circle", "rect", "line", "polyline", "ellipse"] {
        assert!(
            seen_tags.contains(required),
            "representative Lucide set must cover <{required}>; saw {seen_tags:?}"
        );
    }
    assert!(
        saw_child_current_color,
        "representative Lucide set must include a child shape with fill=\"currentColor\""
    );

    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
    );
    cx.update(crate::init);
    let window = cx
        .open_window(gpui::size(gpui::px(1024.), gpui::px(768.)), |_, cx| {
            cx.new(|_| RepresentativeIcons(representative))
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.refresh();
        let _arena_clear_needed = window.draw(cx);
    })
    .unwrap();
}

#[derive(Clone, Debug)]
struct RasterizedTile {
    svg_path: String,
    requested_size: gpui::Size<gpui::DevicePixels>,
    raster_size: gpui::Size<gpui::DevicePixels>,
    non_zero_alpha: usize,
}

#[derive(Default)]
struct AtlasRecords {
    next_id: u32,
    by_key: std::collections::HashMap<gpui::AtlasKey, gpui::AtlasTile>,
    by_tile: BTreeMap<u32, RasterizedTile>,
}

#[derive(Default)]
struct RecordingAtlas {
    state: std::sync::Mutex<AtlasRecords>,
}

impl RecordingAtlas {
    fn tile_info(&self, tile_id: gpui::TileId) -> Option<RasterizedTile> {
        self.state.lock().unwrap().by_tile.get(&tile_id.0).cloned()
    }

    fn all_svg_tiles(&self) -> Vec<RasterizedTile> {
        self.state
            .lock()
            .unwrap()
            .by_tile
            .values()
            .cloned()
            .collect()
    }
}

impl gpui::PlatformAtlas for RecordingAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: gpui::AtlasKey,
        build: &mut dyn FnMut() -> gpui::Result<
            Option<(gpui::Size<gpui::DevicePixels>, Cow<'a, [u8]>)>,
        >,
    ) -> gpui::Result<Option<gpui::AtlasTile>> {
        if let Some(tile) = self.state.lock().unwrap().by_key.get(&key).copied() {
            return Ok(Some(tile));
        }
        let Some((size, bytes)) = build()? else {
            return Ok(None);
        };
        let mut state = self.state.lock().unwrap();
        if let Some(tile) = state.by_key.get(&key).copied() {
            return Ok(Some(tile));
        }
        state.next_id += 1;
        let id = state.next_id;
        let tile = gpui::AtlasTile {
            texture_id: gpui::AtlasTextureId {
                index: 0,
                kind: key.texture_kind(),
            },
            tile_id: gpui::TileId(id),
            padding: 0,
            bounds: gpui::Bounds {
                origin: gpui::point(gpui::DevicePixels(0), gpui::DevicePixels(0)),
                size,
            },
        };
        if let gpui::AtlasKey::Svg(params) = &key {
            let non_zero_alpha = bytes.iter().filter(|&&alpha| alpha > 0).count();
            state.by_tile.insert(
                id,
                RasterizedTile {
                    svg_path: params.path.to_string(),
                    requested_size: params.size,
                    raster_size: size,
                    non_zero_alpha,
                },
            );
        }
        state.by_key.insert(key, tile);
        Ok(Some(tile))
    }

    fn remove(&self, key: &gpui::AtlasKey) {
        self.state.lock().unwrap().by_key.remove(key);
    }

    fn remove_where(&self, predicate: &mut dyn FnMut(&gpui::AtlasKey) -> bool) {
        self.state
            .lock()
            .unwrap()
            .by_key
            .retain(|key, _| !predicate(key));
    }

    fn texture_bytes(&self, _texture_id: gpui::AtlasTextureId) -> usize {
        0
    }

    fn take_glyphs_invalidated(&self) -> bool {
        false
    }

    fn contains(&self, key: &gpui::AtlasKey) -> bool {
        self.state.lock().unwrap().by_key.contains_key(key)
    }
}

#[derive(Clone, Debug)]
struct PaintedIcon {
    svg_path: String,
    requested_size: gpui::Size<gpui::DevicePixels>,
    raster_size: gpui::Size<gpui::DevicePixels>,
    non_zero_alpha: usize,
    bounds_size: gpui::Size<gpui::ScaledPixels>,
    color: gpui::Hsla,
}

struct RecordingRenderer {
    atlas: Arc<RecordingAtlas>,
    last_frame: Arc<std::sync::Mutex<Vec<PaintedIcon>>>,
}

impl gpui::PlatformHeadlessRenderer for RecordingRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &gpui::Scene,
        _size: gpui::Size<gpui::DevicePixels>,
    ) -> gpui::Result<gpui::BgraImage> {
        let painted = scene
            .monochrome_sprites
            .iter()
            .filter_map(|sprite| {
                let info = self.atlas.tile_info(sprite.tile.tile_id)?;
                Some(PaintedIcon {
                    svg_path: info.svg_path,
                    requested_size: info.requested_size,
                    raster_size: info.raster_size,
                    non_zero_alpha: info.non_zero_alpha,
                    bounds_size: sprite.bounds.size,
                    color: sprite.color,
                })
            })
            .collect();
        *self.last_frame.lock().unwrap() = painted;
        gpui::BgraImage::from_bgra(1, 1, vec![0; 4])
    }

    fn render_scene(
        &mut self,
        _scene: &gpui::Scene,
        _size: gpui::Size<gpui::DevicePixels>,
    ) -> gpui::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn gpui::PlatformAtlas> {
        self.atlas.clone()
    }
}

struct IconBatchView {
    items: Vec<(IconName, IconSize, TextColor)>,
}

impl gpui::Render for IconBatchView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        crate::h_flex().w_full().flex_wrap().children(
            self.items
                .iter()
                .map(|&(name, size, color)| Icon::new(name).size(size).color(color)),
        )
    }
}

fn svg_data_path(bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("__binary_svg__{}", hasher.finish())
}

fn paint_key(
    svg_path: String,
    bounds_size: gpui::Size<gpui::ScaledPixels>,
    color: gpui::Hsla,
) -> (String, u32, u32, u32, u32, u32, u32) {
    (
        svg_path,
        bounds_size.width.0.to_bits(),
        bounds_size.height.0.to_bits(),
        color.h.to_bits(),
        color.s.to_bits(),
        color.l.to_bits(),
        color.a.to_bits(),
    )
}

#[test]
fn every_icon_rasterizes_nonempty_and_paints_in_viewport_batches() {
    let (zed_icons, lucide_icons) = expected_stems_from_assets();
    assert_eq!(
        IconName::ALL.len(),
        zed_icons.len() + lucide_icons.len(),
        "IconName::ALL must hold every Zed and Lucide icon"
    );

    let atlas = Arc::new(RecordingAtlas::default());
    let last_frame = Arc::new(std::sync::Mutex::new(Vec::new()));
    let atlas_for_renderer = atlas.clone();
    let frame_for_renderer = last_frame.clone();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
        move || {
            Ok(Some(Box::new(RecordingRenderer {
                atlas: atlas_for_renderer.clone(),
                last_frame: frame_for_renderer.clone(),
            })))
        },
    );
    cx.update(crate::init);

    let window = cx
        .open_window(gpui::size(gpui::px(1024.), gpui::px(768.)), |_, cx| {
            cx.new(|_| IconBatchView { items: Vec::new() })
        })
        .unwrap();
    let view = window.entity(&cx).unwrap();
    let expected_color = cx.update(|cx| TextColor::default().hsla(cx));
    let (expected_bounds_size, expected_device_size) = cx
        .update_window(window.into(), |_, window, _| {
            let px = IconSize::default().rems().to_pixels(window.rem_size());
            let scaled = px.scale(window.scale_factor());
            let device =
                gpui::DevicePixels((scaled.0 * gpui::SMOOTH_SVG_SCALE_FACTOR).ceil() as i32);
            (
                gpui::size(scaled.ceil(), scaled.ceil()),
                gpui::size(device, device),
            )
        })
        .unwrap();

    // 256 16×16 icons fit in 4 rows of 64 within 1024×768 so none is clipped.
    let mut total_painted = 0usize;
    let mut expected_distinct_paths = BTreeSet::new();
    for (batch_idx, batch) in IconName::ALL.chunks(256).enumerate() {
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.items = batch
                    .iter()
                    .map(|&name| (name, IconSize::default(), TextColor::default()))
                    .collect();
                cx.notify();
            });
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            let _arena_clear_needed = window.draw(cx);
        })
        .unwrap();
        cx.capture_screenshot(window.into()).unwrap();

        let painted = last_frame.lock().unwrap().clone();
        assert_eq!(
            painted.len(),
            batch.len(),
            "batch {batch_idx}: expected all {} icons to reach paint without clipping or error",
            batch.len()
        );
        total_painted += painted.len();

        let mut actual_counts = BTreeMap::new();
        for sprite in &painted {
            assert!(
                sprite.raster_size.width > gpui::DevicePixels(0)
                    && sprite.raster_size.height > gpui::DevicePixels(0),
                "batch {batch_idx}: {} rasterized to empty dimensions {:?}",
                sprite.svg_path,
                sprite.raster_size
            );
            assert!(
                sprite.non_zero_alpha > 0,
                "batch {batch_idx}: {} produced a blank alpha mask",
                sprite.svg_path
            );
            assert_eq!(
                sprite.requested_size, expected_device_size,
                "batch {batch_idx}: {} requested unexpected raster size",
                sprite.svg_path
            );
            *actual_counts
                .entry(paint_key(
                    sprite.svg_path.clone(),
                    sprite.bounds_size,
                    sprite.color,
                ))
                .or_insert(0usize) += 1;
        }

        let mut expected_counts = BTreeMap::new();
        for &icon in batch {
            let path = svg_data_path(icon.bytes());
            expected_distinct_paths.insert(path.clone());
            *expected_counts
                .entry(paint_key(path, expected_bounds_size, expected_color))
                .or_insert(0usize) += 1;
        }
        assert_eq!(
            actual_counts, expected_counts,
            "batch {batch_idx}: painted (icon, size, color) multiset mismatch"
        );
    }

    assert_eq!(total_painted, IconName::ALL.len());
    let rasterized_paths: BTreeSet<String> = atlas
        .all_svg_tiles()
        .into_iter()
        .map(|tile| {
            assert!(
                tile.non_zero_alpha > 0,
                "rasterized tile {} has zero non-transparent pixels",
                tile.svg_path
            );
            tile.svg_path
        })
        .collect();
    assert_eq!(
        rasterized_paths, expected_distinct_paths,
        "every unique bundled SVG must be rasterized with non-empty alpha output"
    );
}

#[test]
fn representative_icons_rasterize_nonempty_and_paint_every_size_and_color() {
    let mut representative = Vec::new();
    for id in REPRESENTATIVE_ZED_IDS
        .into_iter()
        .chain(REPRESENTATIVE_LUCIDE_IDS)
    {
        let icon = IconName::ALL
            .iter()
            .copied()
            .find(|icon| icon.id() == id)
            .unwrap_or_else(|| panic!("representative icon {id} must exist in IconName::ALL"));
        representative.push(icon);
    }

    let atlas = Arc::new(RecordingAtlas::default());
    let last_frame = Arc::new(std::sync::Mutex::new(Vec::new()));
    let atlas_for_renderer = atlas.clone();
    let frame_for_renderer = last_frame.clone();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
        move || {
            Ok(Some(Box::new(RecordingRenderer {
                atlas: atlas_for_renderer.clone(),
                last_frame: frame_for_renderer.clone(),
            })))
        },
    );
    cx.update(crate::init);

    let window = cx
        .open_window(gpui::size(gpui::px(1024.), gpui::px(768.)), |_, cx| {
            cx.new(|_| IconBatchView { items: Vec::new() })
        })
        .unwrap();
    let view = window.entity(&cx).unwrap();
    let (rem_size, scale_factor) = cx
        .update_window(window.into(), |_, window, _| {
            (window.rem_size(), window.scale_factor())
        })
        .unwrap();
    let color_hsla: BTreeMap<usize, gpui::Hsla> = cx.update(|cx| {
        ALL_COLORS
            .into_iter()
            .enumerate()
            .map(|(idx, color)| (idx, color.hsla(cx)))
            .collect()
    });

    for icon in representative {
        let svg_path = svg_data_path(icon.bytes());
        let mut batch = Vec::with_capacity(SIZES.len() * ALL_COLORS.len());
        let mut expected_counts = BTreeMap::new();
        let mut expected_device_sizes = BTreeSet::new();

        for (size, _) in SIZES {
            let scaled = size.rems().to_pixels(rem_size).scale(scale_factor);
            let bounds_size = gpui::size(scaled.ceil(), scaled.ceil());
            let device =
                gpui::DevicePixels((scaled.0 * gpui::SMOOTH_SVG_SCALE_FACTOR).ceil() as i32);
            expected_device_sizes.insert((device.0, device.0));
            for (color_idx, color) in ALL_COLORS.into_iter().enumerate() {
                batch.push((icon, size, color));
                *expected_counts
                    .entry(paint_key(
                        svg_path.clone(),
                        bounds_size,
                        color_hsla[&color_idx],
                    ))
                    .or_insert(0usize) += 1;
            }
        }

        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.items = batch;
                cx.notify();
            });
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            let _arena_clear_needed = window.draw(cx);
        })
        .unwrap();
        cx.capture_screenshot(window.into()).unwrap();

        let painted = last_frame.lock().unwrap().clone();
        assert_eq!(
            painted.len(),
            SIZES.len() * ALL_COLORS.len(),
            "{}: expected all {} (size, color) combinations to reach paint",
            icon.id(),
            SIZES.len() * ALL_COLORS.len()
        );

        let mut actual_counts = BTreeMap::new();
        let mut actual_device_sizes = BTreeSet::new();
        for sprite in &painted {
            assert!(
                sprite.raster_size.width > gpui::DevicePixels(0)
                    && sprite.raster_size.height > gpui::DevicePixels(0),
                "{}: rasterized to empty dimensions {:?}",
                icon.id(),
                sprite.raster_size
            );
            assert!(
                sprite.non_zero_alpha > 0,
                "{}: produced blank alpha mask at {:?}",
                icon.id(),
                sprite.requested_size
            );
            actual_device_sizes.insert((
                sprite.requested_size.width.0,
                sprite.requested_size.height.0,
            ));
            *actual_counts
                .entry(paint_key(
                    sprite.svg_path.clone(),
                    sprite.bounds_size,
                    sprite.color,
                ))
                .or_insert(0usize) += 1;
        }
        assert_eq!(
            actual_counts,
            expected_counts,
            "{}: painted (icon, size, color) tuples mismatch",
            icon.id()
        );
        assert_eq!(
            actual_device_sizes,
            expected_device_sizes,
            "{}: expected every IconSize to be rasterized at its device pixel size",
            icon.id()
        );
    }
}
