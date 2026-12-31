#![allow(clippy::disallowed_methods, reason = "tour fixtures")]

//! Review cases for image sources, avatars, and remote image caching.
#![cfg(feature = "dev")]

mod loopback;

use gpui::{
    AnyElement, App, AppContext, AssetSource, Context, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Render, SharedString, Styled, Window, div,
};
use std::{borrow::Cow, fs, path::PathBuf};
use tracing::Instrument;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Avatar, AvatarSize, Button, Card, CardScroll, Headline, HeadlineSize, Image,
    ImageSource, Label, SectionHeader, Space, image::test_support::with_remote_transport_for_test,
    v_flex,
};

const VARIABLE: &str = "IMAGES_TOUR";
pub const ASSET_NAMESPACE: &str = "images-tour/";
const LANDSCAPE_ASSET: &str = "images-tour/landscape.png";
const LAKE_ASSET: &str = "images-tour/lake.svg";
const LANDSCAPE: &[u8] = include_bytes!("../fixtures/landscape.png");
const LAKE: &[u8] = include_bytes!("../fixtures/lake.svg");
const PORTRAIT: &[u8] = include_bytes!("../fixtures/portrait.png");
const BROKEN: &[u8] = include_bytes!("../fixtures/broken.png");
const RETRY: &str = "images-tour-retry";
const RELOAD: &str = "images-tour-reload";
const OFFLINE: &str = "images-tour-offline";

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            LANDSCAPE_ASSET => Some(Cow::Borrowed(LANDSCAPE)),
            LAKE_ASSET => Some(Cow::Borrowed(LAKE)),
            _ => None,
        })
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        Ok([LANDSCAPE_ASSET, LAKE_ASSET]
            .into_iter()
            .filter(|name| name.starts_with(prefix))
            .map(SharedString::from)
            .collect())
    }
}

#[derive(Clone)]
enum Case {
    Sources(PathBuf),
    Avatars,
    Remote,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "images_tour",
        "Images",
        "IMAGES_TOUR",
        &["sources", "avatars", "remote"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _span = tracing::info_span!("images-tour-init").entered();
            let case = match value.to_str() {
                Some("sources") => match extension.cache_dir(cx) {
                    Ok(dir) => {
                        if let Err(error) = fs::write(dir.join("landscape.png"), LANDSCAPE) {
                            log::warn!("Could not write the images tour fixture: {error}");
                        }
                        Case::Sources(dir)
                    }
                    Err(error) => {
                        log::warn!("Could not prepare the images tour fixtures: {error}");
                        return None;
                    }
                },
                Some("avatars") => Case::Avatars,
                Some("remote") => Case::Remote,
                _ => {
                    log::warn!("Unknown {VARIABLE} case {value:?}");
                    tracing::warn!(variable = VARIABLE, "unknown images tour case");
                    return None;
                }
            };

            let owner = extension.clone();
            let (view, tour): (gpui::AnyView, _) = {
                let server = if matches!(case, Case::Remote) {
                    match loopback::Server::start(cx, &owner) {
                        Ok(server) => Some(server),
                        Err(error) => {
                            log::warn!("Could not start the images tour server: {error}");
                            None
                        }
                    }
                } else {
                    None
                };
                let tour = cx.new(|_| Tour {
                    case: case.clone(),
                    server,
                    retry: 0,
                    writing: false,
                    reload: 0,
                    show_uncached: false,
                    resume_server: None,
                });
                let view = cx
                    .new(|_| CardScroll::new(tour.clone()).with_title(|_| "Images".into()))
                    .into();
                (view, tour)
            };

            tracing::debug!("placed the images tour card");
            Some(crate::tour_page::Content::holding(
                view,
                tour,
                |tour, _| {
                    tour.resume_server = tour.server.as_ref().map(|server| server.is_stopped());
                    tour.server = None;
                },
                move |tour, cx| {
                    if let Some(offline) = tour.resume_server.take() {
                        match loopback::Server::start(cx, &owner) {
                            Ok(server) => {
                                if offline {
                                    server.stop();
                                }
                                tour.server = Some(server);
                            }
                            Err(error) => {
                                log::warn!("Could not restart the images tour server: {error}")
                            }
                        }
                    }
                },
            ))
        },
    );
}

struct Tour {
    case: Case,
    server: Option<loopback::Server>,
    retry: usize,
    writing: bool,
    reload: u64,
    show_uncached: bool,
    resume_server: Option<bool>,
}

fn image(id: &str, source: ImageSource) -> Image<()> {
    Image::new(source)
        .id(SharedString::from(format!("images-tour-{id}")))
        .size(Space::S48, Space::S48)
}

fn sample(label: &'static str, content: impl IntoElement, cx: &App) -> impl IntoElement {
    v_flex()
        .items_start()
        .gap(Space::S4.rems(cx))
        .child(Label::new(label))
        .child(content)
}

fn group(index: usize, title: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let heading = [
        "images-tour-group-0-heading",
        "images-tour-group-1-heading",
        "images-tour-group-2-heading",
        "images-tour-group-3-heading",
    ][index];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || format!("images-tour-group-{index}"))
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(title).debug_selector(heading))
            .child(content),
    )
    .into_any_element()
}

fn sources(tour: &Tour, dir: &std::path::Path, cx: &Context<Tour>) -> Vec<AnyElement> {
    // A reopened tour needs a missing file even if an earlier card recovered.
    let folder = dir.join(format!("retry-{}-{}", std::process::id(), cx.entity_id()));
    let missing = folder.join("missing.png");
    let label = if tour.writing {
        "Writing…"
    } else {
        "Try again"
    };
    let retry = Button::new(RETRY, label)
        .loading(tour.writing)
        .on_click_event(cx.listener(move |tour, _, _, cx| {
            tour.write_missing(folder.clone(), cx);
        }));
    let bytes = ImageSource::Bytes(LANDSCAPE.into());
    let drawing = |id, side| {
        image(id, ImageSource::Asset(LAKE_ASSET.into()))
            .size(side, side)
            .alt("Mountain lake at sunset")
    };
    vec![
        group(
            0,
            "Local sources",
            ActionRow::new()
                .child(sample(
                    "Bytes",
                    image("bytes", bytes.clone()).alt("Fixture from bytes"),
                    cx,
                ))
                .child(sample(
                    "File",
                    image("file", ImageSource::File(dir.join("landscape.png")))
                        .alt("Fixture from a file"),
                    cx,
                ))
                .child(sample(
                    "Asset",
                    image("asset", ImageSource::Asset(LANDSCAPE_ASSET.into()))
                        .alt("Fixture from an asset"),
                    cx,
                )),
            cx,
        ),
        group(
            1,
            "Image fit",
            ActionRow::new()
                .child(sample(
                    "Contain",
                    image("contain", bytes.clone())
                        .fit(ObjectFit::Contain)
                        .decorative(),
                    cx,
                ))
                .child(sample(
                    "Cover",
                    image("cover", bytes).fit(ObjectFit::Cover).decorative(),
                    cx,
                )),
            cx,
        ),
        group(
            2,
            "Unavailable images",
            ActionRow::new()
                .child(sample(
                    "Broken image",
                    image("broken", ImageSource::Bytes(BROKEN.into())).alt("Broken image"),
                    cx,
                ))
                .child(sample(
                    "Missing file",
                    image("missing", ImageSource::File(missing))
                        .alt("Missing image file")
                        .retry(tour.retry),
                    cx,
                ))
                .child(control(RETRY, retry)),
            cx,
        ),
        group(
            3,
            "Drawings",
            ActionRow::new()
                .child(sample("Small", drawing("svg-small", Space::S16), cx))
                .child(sample("Large", drawing("svg-large", Space::S48), cx)),
            cx,
        ),
    ]
}

fn avatars(cx: &App) -> Vec<AnyElement> {
    let photo = Avatar::new("Ada Lovelace")
        .id("images-tour-photo")
        .image(ImageSource::Bytes(PORTRAIT.into()))
        .size(AvatarSize::Large);
    let vietnamese = Avatar::new("Đặng Ánh")
        .id("images-tour-vietnamese")
        .size(AvatarSize::Small);
    let cjk = Avatar::new("王 小明").id("images-tour-cjk");
    let emoji = Avatar::new("👩‍💻 Developer").id("images-tour-emoji");
    let person = Avatar::new("")
        .id("images-tour-person")
        .size(AvatarSize::Small);
    let failed = Avatar::new("Grace Hopper")
        .id("images-tour-failed-photo")
        .image(ImageSource::Bytes(BROKEN.into()))
        .size(AvatarSize::Large);
    vec![
        group(
            0,
            "Small",
            ActionRow::new()
                .child(sample("Đặng Ánh", vietnamese, cx))
                .child(sample("Empty name", person, cx)),
            cx,
        ),
        group(
            1,
            "Medium",
            ActionRow::new()
                .child(sample("王 小明", cjk, cx))
                .child(sample("👩‍💻 Developer", emoji, cx)),
            cx,
        ),
        group(
            2,
            "Large",
            ActionRow::new()
                .child(sample("Ada Lovelace", photo, cx))
                .child(sample("Failed photo", failed, cx)),
            cx,
        ),
    ]
}

fn control(id: &'static str, button: Button) -> impl IntoElement {
    CardScroll::focus_target(div().debug_selector(move || id.into()).child(button))
}

impl Tour {
    fn write_missing(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.writing = true;
        cx.notify();
        // Keep the card alive until the write finishes so cleanup cannot race it.
        let card = cx.entity();
        let write = cx.background_executor().spawn(
            async move {
                let result = fs::create_dir_all(&folder)
                    .and_then(|()| fs::write(folder.join("missing.png"), LANDSCAPE));
                if let Err(error) = result {
                    log::warn!("Could not write the missing images tour fixture: {error}");
                    return None;
                }
                Some(folder)
            }
            .instrument(tracing::info_span!("images-tour-retry")),
        );
        cx.spawn(async move |_, cx| {
            let written = write.await;
            card.update(cx, |tour, cx| {
                tour.writing = false;
                if let Some(folder) = written {
                    if tour.retry == 0 {
                        cx.on_release(move |_, cx| {
                            cx.background_executor()
                                .spawn(async move {
                                    let result = fs::remove_file(folder.join("missing.png"))
                                        .and_then(|()| fs::remove_dir(folder));
                                    if let Err(error) = result
                                        && error.kind() != std::io::ErrorKind::NotFound
                                    {
                                        log::warn!(
                                            "Could not remove the images tour fixture: {error}"
                                        );
                                    }
                                })
                                .detach();
                        })
                        .detach();
                    }
                    tour.retry += 1;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remote(&self, server: &loopback::Server, cx: &Context<Self>) -> Vec<AnyElement> {
        let sample_image = |id, label| {
            // The loader drops fragments from cache keys and HTTP requests.
            let url = format!("https://{}/{id}#{}", server.address(), self.reload);
            sample(
                label,
                with_remote_transport_for_test(
                    image(id, ImageSource::Url(url.into())).alt(label),
                    server.transport(),
                ),
                cx,
            )
        };
        let tour = cx.weak_entity();
        let reload = Button::new(RELOAD, "Reload").on_click(move |_, cx| {
            let _ = tour.update(cx, |tour, cx| {
                tour.reload += 1;
                if let Some(server) = &tour.server {
                    tour.show_uncached = server.is_stopped();
                }
                cx.notify();
            });
        });
        let tour = cx.weak_entity();
        let offline = Button::new(OFFLINE, "Go offline")
            .disabled(server.is_stopped())
            .on_click(move |_, cx| {
                let _ = tour.update(cx, |tour, cx| {
                    if let Some(server) = &tour.server {
                        server.stop();
                    }
                    cx.notify();
                });
            });
        let cached = ActionRow::new()
            .child(sample_image("slow", "Slow response"))
            .child(sample_image("good", "Good response"));
        let cached = if self.show_uncached {
            cached.child(sample_image("uncached", "Uncached image"))
        } else {
            cached
        };
        vec![
            group(
                0,
                "Remote images and cache",
                v_flex().gap(Space::S8.rems(cx)).child(cached).child(
                    ActionRow::new()
                        .child(control(RELOAD, reload))
                        .child(control(OFFLINE, offline)),
                ),
                cx,
            ),
            group(
                1,
                "Bad responses",
                ActionRow::new()
                    .child(sample_image("wrong-type", "Wrong content type"))
                    .child(sample_image("too-large", "Too large"))
                    .child(sample_image("redirect", "HTTP redirect")),
                cx,
            ),
        ]
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = match &self.case {
            Case::Sources(dir) => sources(self, dir, cx),
            Case::Avatars => avatars(cx),
            Case::Remote => match &self.server {
                Some(server) => self.remote(server, cx),
                None => vec![group(
                    0,
                    "Remote images",
                    Label::new("Server unavailable"),
                    cx,
                )],
            },
        };
        Card::new()
            .id("images-tour-card")
            .debug_selector(|| "images-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "images-tour-title".into())
                    .child(Headline::new("Images").size(HeadlineSize::Small)),
            )
            .children(groups)
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
