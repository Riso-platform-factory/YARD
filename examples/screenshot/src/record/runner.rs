use super::*;
use clap::Parser;
use gpui::{HeadlessAppContext, TestAppContext, VisualTestContext, px, size};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    path::PathBuf,
    process::{Command, ExitCode},
    sync::Arc,
    time::Duration,
};
mod fixture;

#[derive(Parser)]
struct Args {
    tours: Vec<String>,
    #[arg(long, hide = true)]
    worker: bool,
    #[arg(long)]
    all: bool,
    #[arg(long, default_value = "docs/src/images/tours")]
    out_dir: PathBuf,
    #[arg(long)]
    storyboard: Option<PathBuf>,
    #[arg(long)]
    fixture: Option<String>,
    #[arg(long)]
    out: Option<PathBuf>,
}
pub fn cli() -> ExitCode {
    let args =
        Args::parse_from(std::iter::once("record".to_owned()).chain(std::env::args().skip(2)));
    if args.worker
        && let Err(error) = validate_worker()
    {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    let result = if let Some(path) = &args.storyboard {
        if args.worker {
            record(
                path,
                args.fixture.as_deref().unwrap_or("yard"),
                args.out.as_deref().ok_or("--out is required"),
            )
            .map(|_| ())
        } else {
            launch_record(
                path,
                args.fixture.as_deref().unwrap_or("yard"),
                args.out.as_deref(),
            )
        }
    } else {
        batch(&args)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
fn batch(args: &Args) -> Result<(), String> {
    let catalog = yard::dev::tours::catalog();
    if !args.all && args.tours.is_empty() {
        return Err("specify tours or --all".into());
    }
    for name in &args.tours {
        if !catalog.iter().any(|t| t.name == name) {
            return Err(format!("unknown tour {name}"));
        }
    }
    std::fs::create_dir_all(&args.out_dir).map_err(|e| e.to_string())?;
    let mut manifest = Vec::new();
    let mut refused = Vec::new();
    for tour in catalog
        .iter()
        .filter(|t| args.all || args.tours.iter().any(|n| n == t.name))
    {
        let path = PathBuf::from(format!("examples/{}/storyboard.toml", tour.name));
        let out = args.out_dir.join(format!("{}.gif", tour.name));
        let status = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("record")
            .arg("--storyboard")
            .arg(&path)
            .arg("--fixture")
            .arg(tour.name)
            .arg("--out")
            .arg(&out)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            refused.push(tour.name);
            continue;
        }
        let bytes = std::fs::read(&out).map_err(|e| e.to_string())?;
        let mut decoder = gif::DecodeOptions::new()
            .read_info(bytes.as_slice())
            .map_err(|e| e.to_string())?;
        let (mut frames, mut ms) = (0, 0u64);
        while let Some(frame) = decoder.read_next_frame().map_err(|e| e.to_string())? {
            frames += 1;
            ms += u64::from(frame.delay) * 10;
        }
        let hash = format!(
            "{:x}",
            Sha256::digest(std::fs::read(path).map_err(|e| e.to_string())?)
        );
        manifest.push(serde_json::json!({"tour":tour.name,"storyboard_sha256":hash,"bytes":bytes.len(),"frames":frames,"ms":ms}));
    }
    std::fs::write(
        args.out_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if refused.is_empty() {
        Ok(())
    } else {
        Err(format!("refused tours: {}", refused.join(", ")))
    }
}
fn launch_record(path: &Path, name: &str, out: Option<&Path>) -> Result<(), String> {
    let app = yard::startup::application();
    let home = tempfile::Builder::new()
        .prefix("yard-record-")
        .tempdir_in("/tmp")
        .map_err(|e| e.to_string())?;
    let token_file = tempfile::Builder::new()
        .prefix("worker-")
        .tempfile_in(home.path())
        .map_err(|e| e.to_string())?;
    let token = token_file
        .path()
        .file_name()
        .ok_or("worker token missing")?
        .to_string_lossy()
        .into_owned();
    std::fs::write(home.path().join(".record-worker"), &token).map_err(|e| e.to_string())?;
    let temp = home.path().join("tmp");
    std::fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    // Read only the case metadata before logging; the validated parse below
    // and every recording operation belong to tour-record.
    let input = std::fs::read_to_string(path).map_err(|e| e.to_string());
    let case = input
        .as_ref()
        .ok()
        .and_then(|s| toml::from_str::<toml::Table>(s).ok())
        .and_then(|t| t.get("case").and_then(|v| v.as_str()).map(str::to_owned));
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command
        .args(["record", "--worker", "--storyboard"])
        .arg(path)
        .args(["--fixture", name]);
    if let Some(out) = out {
        command.arg("--out").arg(out);
    }
    command.env("YARD_RECORD_TOKEN", &token);
    command.env("YARD_RECORD_CASE", case.as_deref().unwrap_or("default"));
    {
        command.env(app.product.home_variable(), home.path());
        command.env_remove("YARD_POLICY_FILE");
        for tour in yard::dev::tours::catalog() {
            command.env_remove(tour.variable);
        }
        for variable in ["TMPDIR", "TEMP", "TMP"] {
            command.env(variable, &temp);
        }
        if let Some(tour) = yard::dev::tours::catalog().iter().find(|t| t.name == name) {
            let case = case.as_deref().unwrap_or(tour.cases[0]);
            command.env(tour.variable, case);
            if name == "managed_config_tour" {
                command.env(
                    "YARD_POLICY_FILE",
                    format!("examples/managed_config_tour/policies/{case}.json"),
                );
            }
        }
    }
    let status = command.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} recording refused"))
    }
}
fn record(path: &Path, name: &str, out: Result<&Path, &str>) -> Result<EncodedGifStats, String> {
    let mut app = yard::startup::application();
    let (_product, paths) = yard_app::start_logs(app.product);
    let group = tracing::info_span!(
        "tour-record",
        tour = name,
        case = std::env::var("YARD_RECORD_CASE").unwrap_or_else(|_| "default".into())
    );
    let _group = group.enter();
    let result = (|| {
        let input = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let board = Storyboard::parse(&input)?;
        if name == "window_bars_tour" && board.case.as_deref() == Some("joined") {
            app = app.bars(
                yard_app::Bars::default()
                    .title_bar(yard_app::Meet::Joined)
                    .status_bar(yard_app::Meet::Joined),
            );
        }
        let run = || -> Result<EncodedGifStats, String> {
            let out = out.map_err(str::to_owned)?;
            let extensions = if name == "recorder_fixture" {
                vec![("recorder_fixture", fixture::init as yard_app::Init)]
            } else if name == "yard" {
                yard::startup::EXTENSIONS.to_vec()
            } else {
                if !yard::dev::tours::catalog().iter().any(|t| t.name == name) {
                    return Err(format!("unknown tour {name}"));
                }
                yard::dev::extensions()
            };
            if name == "migrate_tour" {
                migrate_tour::init(app.product);
            }
            // Watchers live for the process, independently of the finite recording.
            let services = tracing::info_span!(parent:None,"record-services");
            let services_guard = services.enter();
            let mut cx = HeadlessAppContext::with_platform(
                gpui_platform::current_platform(true).text_system(),
                Arc::new(yard_app::ApplicationAssets::new(
                    images_tour::ASSET_NAMESPACE,
                    Arc::new(images_tour::Assets),
                )),
                gpui_platform::current_headless_renderer,
            );
            // Source the memory services from TestApp; the recording uses the
            // real headless text system and renderer on a separate TestPlatform.
            let (fakes, _fake_context) = yard_test::TestApp::builder().boot_headless();
            if name == "spellcheck_tour" {
                let spelling = fakes.spellcheck_backend();
                spelling.set_languages(&["en", "vi"]);
                spelling.set_preferred_languages(&["en", "vi"]);
                for (language, word, correction) in [
                    ("en", "libary", "library"),
                    ("en", "Satuday", "Saturday"),
                    ("en", "librarrian", "librarian"),
                    ("en", "freind", "friend"),
                    ("en", "đoc", "đọc"),
                    ("en", "viẹn", "viện"),
                    ("vi", "thich", "thích"),
                ] {
                    spelling.misspell(language, word, &[correction]);
                }
            }
            let mode = if board.appearance == Appearance::Dark {
                "dark"
            } else {
                "light"
            };
            if name == "recorder_fixture" || board.appearance == Appearance::Dark {
                yard_paths::write_atomic(
                    &paths.settings_file(),
                    &serde_json::to_vec(&serde_json::json!({"theme":{"mode":mode}}))
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
            }
            cx.update(|cx| {
                yard_shell::set_dock_taskbar_backend(cx, fakes.dock_taskbar_backend().clone());
                yard_shell::set_system_events_backend(cx, fakes.system_events_backend().clone());
                yard_shell::set_global_shortcuts_backend(
                    cx,
                    fakes.global_shortcuts_backend().clone(),
                );
                yard_ui::set_spellcheck_backend(cx, fakes.spellcheck_backend().clone());
                // HTTP samples stay in memory; only the WebSocket tour uses
                // its fixed 127.0.0.1 WebSocket capabilities.
                let client = if name == "http_tour" {
                    yard_shell::yard_http::HttpClient::with_transport(
                        "tour-recorder",
                        &Default::default(),
                        http_client::FakeHttpClient::create(|request| async move {
                            let allowed = request.uri() == "http://127.0.0.1:8000/";
                            if !allowed {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::PermissionDenied,
                                    "URL refused by recording transport",
                                )
                                .into());
                            }
                            http_client::Response::builder()
                                .status(200)
                                .body(http_client::AsyncBody::from("Local recording sample.\n"))
                                .map_err(Into::into)
                        }),
                    )
                    .expect("memory HTTP sample transport")
                } else if name == "websocket_tour" {
                    yard_shell::yard_http::HttpClient::with_transport(
                        "tour-recorder",
                        &Default::default(),
                        http_client::FakeHttpClient::with_404_response(),
                    )
                    .expect("memory HTTP transport")
                } else {
                    yard_shell::yard_http::HttpClient::unavailable()
                };
                yard_shell::set_http_client(cx, client);
                yard::dev::tours::set_process_starter(
                    cx,
                    std::rc::Rc::new(|_| {
                        Err(std::io::Error::other("recorder refuses external processes"))
                    }),
                );
                yard::menus::register_catalogs(cx);
                yard_app::init_with_backends(
                    cx,
                    app,
                    &paths,
                    &extensions,
                    if name == "yard" {
                        yard::menus::menus
                    } else {
                        yard::dev::tours::menus
                    },
                    &RefCell::default(),
                    yard_app::Backends {
                        secret_store: Some(yard_shell::SecretStore::memory()),
                        tray_backend: Some(fakes.tray_backend().clone()),
                        autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    },
                );
            });
            let bounds = gpui::Bounds {
                origin: Default::default(),
                size: size(px(WIDTH as f32), px(HEIGHT as f32)),
            };
            let opened = std::rc::Rc::new(RefCell::new(None));
            let slot = opened.clone();
            if name == "migrate_tour" {
                let data_dir = paths.data_dir().to_path_buf();
                cx.update(|cx| {
                    let pending = yard_app::open_window(
                        cx,
                        app,
                        Some(paths.window_file()),
                        Some(gpui::WindowBounds::Windowed(bounds)),
                    );
                    cx.spawn(async move |cx| {
                        let window = pending.await;
                        cx.update(|cx| {
                            yard_shell::files_ready(cx);
                            yard_shell::show_saved_files_warning(cx, &[window], data_dir);
                        });
                        *slot.borrow_mut() = Some(window);
                    })
                    .detach();
                });
            } else {
                cx.update(|cx| {
                    let pending = yard_app::open_window(
                        cx,
                        app,
                        None,
                        Some(gpui::WindowBounds::Windowed(bounds)),
                    );
                    cx.spawn(async move |_| {
                        *slot.borrow_mut() = Some(pending.await);
                    })
                    .detach();
                });
            }
            cx.run_until_parked();
            let window = opened.borrow_mut().take().expect("recording window opened");
            if name == "file_open_tour" {
                // Initial OS file delivery is a startup fixture, as a path on
                // the native command line would be; steps still use real input.
                let file = PathBuf::from(
                    std::env::var_os(app.product.home_variable())
                        .ok_or("recording home missing")?,
                )
                .join("sample.yardnote");
                std::fs::write(&file, "A recorded note.\n").map_err(|e| e.to_string())?;
                cx.update(|cx| {
                    yard_shell::open_files(cx, vec![file]);
                    yard_shell::files_ready(cx);
                });
            }
            let mut test = TestAppContext::single();
            test.app = cx.app.clone();
            test.background_executor = cx.background_executor.clone();
            test.foreground_executor = cx.foreground_executor.clone();
            cx.run_until_parked();
            cx.update_window(window, |_, w, _| {
                w.resize(size(px(WIDTH as f32), px(HEIGHT as f32)))
            })
            .map_err(|e| e.to_string())?;
            cx.run_until_parked();
            cx.update_window(window, |_, w, _| w.set_scale_factor(1.))
                .map_err(|e| e.to_string())?;
            let mut visual = VisualTestContext::from_window(window, &test);
            let draw = |cx: &mut HeadlessAppContext| -> Result<(), String> {
                // Overlay layout can defer focus and another layout pass.
                for _ in 0..3 {
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.set_scale_factor(1.);
                        w.refresh();
                        w.draw(cx).clear(cx);
                    })
                    .map_err(|e| e.to_string())?;
                }
                cx.run_until_parked();
                Ok(())
            };
            draw(&mut cx)?;
            yard_log::startup_finished();
            drop(services_guard);
            let mut steps = || -> Result<EncodedGifStats, String> {
                let mut frames = Vec::new();
                for (index, step) in board.steps.iter().enumerate() {
                    let kind = match &step.action {
                        StepAction::Capture => "capture",
                        StepAction::Click { .. } => "click",
                        StepAction::Hover { .. } => "hover",
                        StepAction::Type { .. } => "type",
                        StepAction::Key { .. } => "key",
                        StepAction::Wait { .. } => "wait",
                    };
                    tracing::debug!(index, kind, "step");
                    let mut waited = false;
                    let mut action = || -> Result<(), String> {
                        cx.update_window(window, |_, _, _| ())
                            .map_err(|e| e.to_string())?;
                        match &step.action {
                            StepAction::Click { selector, .. } | StepAction::Hover { selector } => {
                                // debug_bounds takes a static selector; one bounded storyboard
                                // is executed in this short-lived child process.
                                let selector: &'static str =
                                    Box::leak(selector.clone().into_boxed_str());
                                let bounds = visual.debug_bounds(selector).ok_or_else(|| {
                                    format!("selector {selector} matches nothing")
                                })?;
                                let mut bounds = bounds;
                                for _ in 0..12 {
                                    let center = bounds.center();
                                    // ui-rules: recorder viewport and scroll hit-zone geometry.
                                    if center.y >= px(40.) && center.y < px(HEIGHT as f32 - 40.) {
                                        break;
                                    }
                                    send_event(
                                        &mut cx,
                                        &mut visual,
                                        window,
                                        gpui::ScrollEvent {
                                            position: gpui::point(center.x, px(HEIGHT as f32 / 2.)),
                                            delta: gpui::ScrollDelta::Pixels(gpui::point(
                                                px(0.), // ui-rules: headless pointer scroll geometry.
                                                px(HEIGHT as f32 / 2.) - center.y,
                                            )),
                                            modifiers: Default::default(),
                                            touch_phase: gpui::TouchPhase::Moved,
                                            source: gpui::ScrollSource::Pointer,
                                        },
                                    )?;
                                    draw(&mut cx)?;
                                    bounds = visual
                                        .debug_bounds(selector)
                                        .ok_or("selector disappeared while scrolling")?;
                                }
                                let p = bounds.center();
                                send_event(
                                    &mut cx,
                                    &mut visual,
                                    window,
                                    gpui::MouseMoveEvent {
                                        position: p,
                                        pressed_button: None,
                                        modifiers: Default::default(),
                                    },
                                )?;
                                if let StepAction::Click { button, .. } = &step.action {
                                    let button = match button {
                                        MouseButton::Left => gpui::MouseButton::Left,
                                        MouseButton::Right => gpui::MouseButton::Right,
                                        MouseButton::Middle => gpui::MouseButton::Middle,
                                    };
                                    draw(&mut cx)?;
                                    cx.advance_clock(Duration::from_millis(300));
                                    draw(&mut cx)?;
                                    let still_pixels = target_pixels(&mut cx, window, bounds)?;
                                    let wait = Duration::from_millis(step.wait_ms.max(16).into());
                                    cx.advance_clock(wait);
                                    draw(&mut cx)?;
                                    let before_pixels = target_pixels(&mut cx, window, bounds)?;
                                    let stable = still_pixels == before_pixels;
                                    tracing::debug!(index, selector, stable, "click baseline");
                                    let before_focus = cx
                                        .update_window(window, |_, w, cx| w.focused(cx))
                                        .map_err(|e| e.to_string())?;
                                    let down = send_event(
                                        &mut cx,
                                        &mut visual,
                                        window,
                                        gpui::MouseDownEvent {
                                            position: p,
                                            button,
                                            modifiers: Default::default(),
                                            click_count: 1,
                                            first_mouse: false,
                                        },
                                    )?;
                                    let up = send_event(
                                        &mut cx,
                                        &mut visual,
                                        window,
                                        gpui::MouseUpEvent {
                                            position: p,
                                            button,
                                            modifiers: Default::default(),
                                            click_count: 1,
                                        },
                                    )?;
                                    cx.advance_clock(wait);
                                    waited = true;
                                    draw(&mut cx)?;
                                    // Evidence is confined to the clicked control's own
                                    // bounds, after hover settles. Static cards cannot
                                    // claim acceptance from changing descendants.
                                    let changed = stable
                                        && !selector.ends_with("-card")
                                        && target_pixels(&mut cx, window, bounds)? != before_pixels;
                                    let focused = cx
                                        .update_window(window, |_, w, cx| {
                                            w.focused(cx) != before_focus
                                                && target_has_focus(w, selector)
                                        })
                                        .map_err(|e| e.to_string())?;
                                    let evidence = if down || up {
                                        "handled"
                                    } else if focused {
                                        "focus"
                                    } else if changed {
                                        "pixels"
                                    } else {
                                        return Err(format!("click refused by {selector}"));
                                    };
                                    tracing::debug!(
                                        index,
                                        selector,
                                        evidence,
                                        stable,
                                        "click accepted"
                                    );
                                }
                            }
                            StepAction::Type { text } => {
                                for ch in text.chars() {
                                    let os = visual.read(|cx| cx.platform_info().os);
                                    let key = gpui::Keystroke::parse_with_os(&ch.to_string(), os)
                                        .map_err(|e| e.to_string())?
                                        .with_simulated_ime();
                                    press(&mut cx, &mut visual, window, key)?;
                                }
                            }
                            StepAction::Key { keystroke } => {
                                let key = gpui::Keystroke::parse_with_os(
                                    keystroke,
                                    visual.read(|cx| cx.platform_info().os),
                                )
                                .map_err(|e| e.to_string())?
                                .with_simulated_ime();
                                press(&mut cx, &mut visual, window, key)?;
                            }
                            StepAction::Wait { ms } => {
                                cx.advance_clock(Duration::from_millis((*ms).into()))
                            }
                            StepAction::Capture => {}
                        }
                        Ok(())
                    };
                    action().map_err(|e| format!("step={index}: {e}"))?;
                    cx.run_until_parked();
                    if !waited {
                        cx.advance_clock(Duration::from_millis(step.wait_ms.into()));
                    }
                    cx.run_until_parked();
                    draw(&mut cx).map_err(|e| format!("step={index}: {e}"))?;
                    if let Some(hold_ms) = step.hold_ms {
                        let image = cx
                            .capture_screenshot(window)
                            .map_err(|e| format!("step={index}: {e}"))?;
                        let image = bgra_to_rgba(image);
                        if image.width() < WIDTH || image.height() < HEIGHT {
                            return Err("capture smaller than canvas".into());
                        }
                        frames.push(CapturedFrame {
                            image: image::imageops::crop_imm(&image, 0, 0, WIDTH, HEIGHT)
                                .to_image(),
                            hold_ms,
                        });
                    }
                }
                let stats = write_gif(&frames, out)?;
                tracing::info!(
                    frames = stats.frames,
                    bytes = stats.bytes,
                    ms = stats.ms,
                    "recorded"
                );
                Ok(stats)
            };
            steps()
        };
        run()
    })();
    if let Err(error) = &result {
        // The public encoder already logs its size refusal in this span.
        if !error.starts_with("GIF size ") {
            tracing::error!(%error,"recording refused");
        }
    }
    result
}

fn send_event(
    cx: &mut HeadlessAppContext,
    visual: &mut VisualTestContext,
    window: gpui::AnyWindowHandle,
    event: impl gpui::InputEvent,
) -> Result<bool, String> {
    let result = window
        .update(&mut visual.cx.to_async(), |_, w, cx| {
            w.dispatch_event(event.to_platform_input(), cx)
        })
        .map_err(|e| e.to_string())?;
    cx.run_until_parked();
    Ok(!result.propagate)
}

fn press(
    cx: &mut HeadlessAppContext,
    visual: &mut VisualTestContext,
    window: gpui::AnyWindowHandle,
    key: gpui::Keystroke,
) -> Result<(), String> {
    let handled = window
        .update(&mut visual.cx.to_async(), |_, w, cx| {
            w.dispatch_keystroke(key.clone(), cx)
        })
        .map_err(|e| e.to_string())?;
    let released = send_event(cx, visual, window, gpui::KeyUpEvent { keystroke: key })?;
    if handled || released {
        Ok(())
    } else {
        Err("keystroke refused".into())
    }
}

fn bgra_to_rgba(image: gpui::BgraImage) -> image::RgbaImage {
    let size = image.size();
    let width = size.width.0.max(0) as u32;
    let height = size.height.0.max(0) as u32;
    let mut bytes = image.into_bytes();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(width, height, bytes).expect("BgraImage matches dimensions")
}

fn target_pixels(
    cx: &mut HeadlessAppContext,
    window: gpui::AnyWindowHandle,
    bounds: gpui::Bounds<gpui::Pixels>,
) -> Result<image::RgbaImage, String> {
    let image = cx.capture_screenshot(window).map_err(|e| e.to_string())?;
    let image = bgra_to_rgba(image);
    let x = f32::from(bounds.origin.x).max(0.) as u32;
    let y = f32::from(bounds.origin.y).max(0.) as u32;
    let right = f32::from(bounds.right()).ceil().min(WIDTH as f32) as u32;
    let bottom = f32::from(bounds.bottom()).ceil().min(HEIGHT as f32) as u32;
    if right <= x || bottom <= y {
        return Err("target is outside the recording viewport".into());
    }
    Ok(image::imageops::crop_imm(&image, x, y, right - x, bottom - y).to_image())
}

// Credit a focus transfer only when the rendered target's own subtree owns it.
// Missing accessibility provenance supplies no acceptance evidence.
fn target_has_focus(window: &gpui::Window, selector: &str) -> bool {
    let Some(tree) = window
        .debug_a11y_tree_json()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
    else {
        return false;
    };
    let Some(nodes) = tree["nodes"].as_object() else {
        return false;
    };
    let Some(focus) = tree["gpui_focus"].as_str() else {
        return false;
    };
    let mut pending: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node["element_id"].as_str() == Some(selector))
        .map(|(id, _)| id.as_str())
        .collect();
    let mut visited = std::collections::HashSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        if id == focus {
            return true;
        }
        if let Some(children) = nodes.get(id).and_then(|node| node["children"].as_array()) {
            pending.extend(children.iter().filter_map(|id| id.as_str()));
        }
    }
    false
}
fn validate_worker() -> Result<(), String> {
    let refuse =
        || "worker requires a supervisor-owned recording home and temporary directory".to_owned();
    let variable = yard::startup::application().product.home_variable();
    let home = PathBuf::from(std::env::var_os(variable).ok_or_else(refuse)?);
    if !home
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("yard-record-"))
    {
        return Err(refuse());
    }
    let home = home.canonicalize().map_err(|_| refuse())?;
    let root = Path::new("/tmp").canonicalize().map_err(|_| refuse())?;
    if home.parent() != Some(root.as_path()) {
        return Err(refuse());
    }
    let temp = home.join("tmp").canonicalize().map_err(|_| refuse())?;
    if temp.parent() != Some(home.as_path()) {
        return Err(refuse());
    }
    for name in ["TMPDIR", "TEMP", "TMP"] {
        let path = PathBuf::from(std::env::var_os(name).ok_or_else(refuse)?)
            .canonicalize()
            .map_err(|_| refuse())?;
        if path != temp {
            return Err(refuse());
        }
    }
    let marker = home.join(".record-worker");
    if std::fs::symlink_metadata(&marker)
        .map_err(|_| refuse())?
        .file_type()
        .is_symlink()
    {
        return Err(refuse());
    }
    let token = std::env::var("YARD_RECORD_TOKEN").map_err(|_| refuse())?;
    if !token.starts_with("worker-")
        || Path::new(&token).components().count() != 1
        || std::fs::read_to_string(marker).map_err(|_| refuse())? != token
        || !home.join(&token).is_file()
    {
        return Err(refuse());
    }
    Ok(())
}
