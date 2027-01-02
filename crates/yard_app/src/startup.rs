use gpui::{
    App, AssetSource, AsyncApp, Bounds, DisplayId, Pixels, SharedString, Size, Task, WindowBounds,
    WindowOptions, point, px,
};
use std::{borrow::Cow, cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};
use tracing::Instrument as _;
use yard_shell::yard_http::{self, HttpClient, NetworkSettings};
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};
pub use yard_shell::{
    Bar, Bars, Click, End, Item, Meet, Page, PageBars, PopupView, Region, Side, SideBar,
    SideBarState, Tab, Tabs, View, ViewIcons, Zone, open_pages, side_bar_state,
};

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod decorations;
mod dock_taskbar;
mod global_shortcuts;
#[cfg(unix)]
mod limits;
#[cfg(all(unix, feature = "test-support"))]
#[doc(hidden)]
pub use limits::{raise_open_file_limit, raise_open_file_limit_with, root_refusal, target_limit};
pub(crate) mod managed_config;
mod spellcheck;
mod system_events;
use global_shortcuts::install_global_shortcuts;
use spellcheck::install_spellcheck;
use system_events::install_system_events;

/// What an extension registers when the application starts.
pub type Init = fn(&mut App, &yard_shell::Extension);

#[doc(hidden)]
pub use yard_product::Product;

/// What an application gives the startup: everything it used to read at build time.
#[derive(Clone, Copy, Debug)]
pub struct Application {
    pub product: Product,
    pub url_scheme: &'static str,
    pub update_url: &'static str,
    pub packaging: &'static str,
    pub window_icon: Option<&'static [u8]>,
    pub bars: Bars,
    pub window: WindowDefaults,
}

/// Packaging reported by the build and the operating system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Packaging {
    pub marker: bool,
    pub identity: bool,
}

impl Packaging {
    pub const fn is_packaged(self) -> bool {
        self.marker || self.identity
    }

    pub fn detect(marker: &str) -> Self {
        Self::detect_with(marker, has_package_identity)
    }

    pub fn detect_with(marker: &str, has_package_identity: impl FnOnce() -> bool) -> Self {
        Self {
            marker: marker == "msix",
            identity: has_package_identity(),
        }
    }
}

#[cfg(windows)]
fn has_package_identity() -> bool {
    use windows::Win32::{
        Foundation::APPMODEL_ERROR_NO_PACKAGE, Storage::Packaging::Appx::GetCurrentPackageFullName,
    };
    let mut length = 0;
    // Query only the required length; never retrieve or log the package name.
    unsafe { GetCurrentPackageFullName(&mut length, None) != APPMODEL_ERROR_NO_PACKAGE }
}

#[cfg(not(windows))]
fn has_package_identity() -> bool {
    false
}

#[cfg(any(test, feature = "test-support"))]
struct PackageIdentityProbe(Box<dyn Fn() -> bool>);
#[cfg(any(test, feature = "test-support"))]
impl gpui::Global for PackageIdentityProbe {}

/// Overrides the identity probe only for a headless test application.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_package_identity_probe(cx: &mut App, probe: impl Fn() -> bool + 'static) {
    if cx.is_test() {
        cx.set_global(PackageIdentityProbe(Box::new(probe)));
    }
}

/// Initial and minimum window sizes in logical pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowDefaults {
    pub initial_size: Option<Size<Pixels>>,
    pub min_size: Option<Size<Pixels>>,
}

impl WindowDefaults {
    pub const DEFAULT: Self = Self {
        initial_size: None,
        min_size: None,
    };
}

impl Application {
    pub fn window_defaults(mut self, defaults: WindowDefaults) -> Self {
        self.window = defaults;
        self
    }

    pub fn bars(mut self, bars: Bars) -> Self {
        self.bars = bars;
        self
    }
}

/// Builds an application from the values set by the calling crate's build script.
#[macro_export]
macro_rules! application {
    () => {{
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let window_icon = Some(&include_bytes!(concat!(env!("OUT_DIR"), "/window_icon.png"))[..]);
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let window_icon = None;
        $crate::Application {
            product: $crate::Product {
                name: env!("PRODUCT_NAME"),
                version: env!("PRODUCT_VERSION"),
                identifier: env!("PRODUCT_IDENTIFIER"),
            },
            url_scheme: env!("PRODUCT_URL_SCHEME"),
            update_url: env!("PRODUCT_UPDATE_URL"),
            packaging: env!("PRODUCT_PACKAGING"),
            window_icon,
            bars: $crate::Bars::default(),
            window: $crate::WindowDefaults::default(),
        }
    }};
}

/// Routes YARD icons and an optional application asset namespace.
#[derive(Default)]
pub struct ApplicationAssets {
    application: Option<(String, Arc<dyn AssetSource>)>,
}

impl ApplicationAssets {
    /// Mounts a source under one application prefix, such as `sample/`.
    pub fn new(prefix: impl Into<String>, source: Arc<dyn AssetSource>) -> Self {
        let prefix = prefix.into();
        let namespace = prefix.strip_suffix('/').unwrap_or(&prefix);
        assert!(
            !namespace.is_empty()
                && !namespace.starts_with('/')
                && namespace != "icons"
                && !namespace.starts_with("icons/"),
            "application assets require a nonempty prefix outside the icons namespace"
        );
        Self {
            application: Some((format!("{namespace}/"), source)),
        }
    }
}

impl AssetSource for ApplicationAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        match &self.application {
            Some((prefix, source)) if path.starts_with(prefix) => source.load(path),
            _ => Ok(None),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut names = yard_ui::Assets.list(path)?;
        if let Some((prefix, source)) = &self.application {
            let query = if path.starts_with(prefix) {
                path
            } else if prefix.starts_with(path) {
                prefix
            } else {
                return Ok(names);
            };
            names.extend(
                source
                    .list(query)?
                    .into_iter()
                    .filter(|name| name.starts_with(query)),
            );
        }
        Ok(names)
    }
}

use yard_shell::ExtensionSettings;

type OpenBatch = (Vec<String>, Vec<PathBuf>);

/// The open requests the system hands over, kept until the app can open them.
#[derive(Default)]
pub struct OpenUrls {
    app: Option<AsyncApp>,
    early: Vec<OpenBatch>,
}

/// Runs the application with the product's identifier in the logs.
pub fn run(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
) {
    run_with_catalogs(app, extensions, menus, &[]);
}

/// Runs the application with its embedded catalogs registered under `app`.
pub fn run_with_catalogs(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
) {
    run_with_preparation(
        app,
        extensions,
        menus,
        catalogs,
        |_| {},
        ApplicationAssets::default(),
    );
}

/// Runs the application with embedded catalogs and its namespaced assets.
pub fn run_with_assets(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    assets: ApplicationAssets,
) {
    run_application(app, extensions, menus, catalogs, |_| {}, assets);
}

pub(crate) fn run_with_preparation(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    prepare: fn(Product),
    assets: ApplicationAssets,
) {
    run_application(app, extensions, menus, catalogs, prepare, assets);
}

fn run_application(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    prepare: fn(Product),
    assets: ApplicationAssets,
) {
    #[cfg(unix)]
    limits::refuse_root(app.product);
    let (product, paths) = start_trace(app.product, || {
        #[cfg(unix)]
        limits::raise_open_file_limit();
    });
    let catalogs = catalogs.to_vec();
    let app = Application { product, ..app };
    // A second start hands its arguments over and exits before it opens the
    // log files, which belong to the running instance.
    #[cfg(not(target_os = "macos"))]
    let (found, arguments) = yard_shell::forward_instance(
        &paths,
        product.identifier,
        std::env::args_os().skip(1),
        app.url_scheme,
    );
    // Exits when the running instance took this start, or would not. Any
    // other answer means this start runs without one instance.
    #[cfg(not(target_os = "macos"))]
    let runs_alone = found.map(|found| settle_instance(product, found)).is_some();
    #[cfg(target_os = "macos")]
    let arguments = yard_shell::classify_arguments(
        std::env::args_os().skip(1),
        app.url_scheme,
        &std::env::current_dir().unwrap_or_default(),
    );
    // Statics are not dropped: ownership lasts through shutdown and log flushing.
    static PROFILE_LOCK: std::sync::OnceLock<yard_paths::ProfileLock> = std::sync::OnceLock::new();
    let wait = std::time::Duration::from_secs(2);
    #[cfg(any(target_os = "linux", windows))]
    let deadline = std::time::Instant::now() + wait;
    let result = yard_paths::take_profile_lock_waiting(&paths, wait, || {
        #[cfg(any(target_os = "linux", windows))]
        {
            let identifier = product.identifier;
            match yard_shell::retry_instance(&paths, identifier, &arguments, None, deadline) {
                // A refusal is final, as on the first look.
                Some(yard_shell::Instance::Refused(reason)) => exit_refused(product, &reason),
                answer => answer.is_some(),
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            false
        }
    });
    match result {
        Ok(lock) => {
            // The first profile lock stays held.
            PROFILE_LOCK.set(lock).ok();
        }
        Err(yard_paths::ProfileLockError::Unavailable(_)) => {}
        Err(yard_paths::ProfileLockError::Forwarded) => yard_log::exit(0),
        Err(yard_paths::ProfileLockError::Held) => already_running(app),
    }
    // This start listens only now that the profile is its own: one that still
    // waits for it, or is refused it, holds no request that it would lose.
    #[cfg(not(target_os = "macos"))]
    let instance = if runs_alone {
        None
    } else {
        settle_instance(
            product,
            yard_shell::listen_instance(&paths, product.identifier, &arguments),
        )
    };
    yard_log::set_emergency_log_path(&paths.logs_dir().join(format!("{}.log", product.name)));
    prepare(product);
    open_log_files(&paths);
    let extensions = extensions.to_vec();
    let native_platform = gpui_platform::current_platform(false);
    let platform = gpui::Application::with_platform(native_platform.clone()).with_assets(assets);
    let open_urls = Rc::new(RefCell::new(OpenUrls::default()));
    if !arguments.0.is_empty() || !arguments.1.is_empty() {
        open_urls.borrow_mut().early.push(arguments);
    }
    platform.on_open_urls({
        let open_urls = open_urls.clone();
        move |urls| deliver_urls(&open_urls, urls)
    });
    platform.on_reopen(yard_shell::reopen);
    platform.run(move |cx: &mut App| {
        #[cfg(not(target_os = "macos"))]
        if let Some(listener) = instance {
            yard_shell::serve_instance_requests(cx, listener, app.url_scheme);
        }
        for (locale, catalog) in catalogs {
            // register logs a catalog it cannot read.
            yard_i18n::register(cx, "app", locale, catalog).ok();
        }
        let app = startup_window_defaults(app);
        let updater = init_app(
            cx,
            app,
            &paths,
            &extensions,
            menus,
            &open_urls,
            Backends::default(),
        );
        yard_log::start_hang_monitor(cx);
        #[cfg(target_os = "macos")]
        // GPUI's default callback dispatches through the active handle even
        // if that handle has already closed.
        native_platform.on_app_menu_action(Box::new({
            let app = cx.to_async();
            move |action| app.update(|cx| yard_shell::dispatch_action(cx, action))
        }));
        open_initial_windows_with_completion(cx, app, &paths, move |cx| {
            start_update_check(cx, app, updater);
            yard_log::startup_finished();
        });
    });
    yard_log::finish();
}

/// A refusal has no shell, profile settings, extensions, or session observers.
fn already_running(app: Application) -> ! {
    eprintln!("{} is already running", app.product.name);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if std::env::var_os("GPUI_HEADLESS").is_some()
        || ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty()))
    {
        yard_log::exit(1);
    }
    // This process only shows the refusal. GPUI can panic while connecting
    // inside run(), as well as in its factory; an unavailable desktop must
    // exit with the refusal status without invoking the normal panic reporter.
    std::panic::set_hook(Box::new(|_| yard_log::exit(1)));
    let native = gpui_platform::current_platform(false);
    let platform = gpui::Application::with_platform(native).with_assets(yard_ui::Assets);
    platform.run(move |cx| {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if cx.compositor_name() == "headless" {
            yard_log::exit(1);
        }
        cx.on_window_closed(|_, _| yard_log::exit(1)).detach();
        open_already_running_window(cx, app, |code| yard_log::exit(code)).detach();
    });
    yard_log::exit(1)
}

/// Opens the already-running refusal prompt window and calls `on_exit(1)` on
/// refusal, open failure, or after the prompt is answered.
pub fn open_already_running_window(
    cx: &mut App,
    app: Application,
    on_exit: impl FnOnce(i32) + 'static,
) -> Task<()> {
    use gpui::AppContext;
    // Only an in-memory settings store is needed for system-language lookup.
    yard_settings::init(cx);
    yard_i18n::init(cx);
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        // register logs a catalog it cannot read.
        yard_i18n::register(cx, "yard_app", locale, catalog).ok();
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        yard_ui::init(cx);
        yard_shell::install_prompt_renderer(cx);
    }
    let args = [("name", app.product.name)];
    let title = yard_i18n::t_with(cx, "yard_app.already_running", &args);
    let detail = yard_i18n::t_with(cx, "yard_app.already_running_detail", &args);
    let ok = yard_i18n::t(cx, "yard_app.ok");
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            gpui::size(px(420.), px(160.)),
            cx,
        ))),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(title.clone()),
            ..Default::default()
        }),
        app_id: Some(app.product.identifier.to_owned()),
        ..Default::default()
    };
    #[cfg(any(test, feature = "test-support"))]
    if let Some(hook) = cx.try_global::<WindowCreationHook>()
        && (hook.0)(&options).is_err()
    {
        on_exit(1);
        return Task::ready(());
    }
    let pending = cx.open_window(options, |_, cx| cx.new(|_| gpui::EmptyView));
    let span = tracing::Span::current();
    cx.spawn(async move |cx| {
        async move {
            let Ok(window) = pending.await else {
                on_exit(1);
                return;
            };
            let result = window.update(cx, |_, window, cx| {
                window.activate_window();
                window.prompt(
                    gpui::PromptLevel::Warning,
                    &title,
                    Some(&detail),
                    &[gpui::PromptButton::ok(ok)],
                    cx,
                )
            });
            let Ok(answer) = result else {
                on_exit(1);
                return;
            };
            cx.update(|cx| cx.activate(true));
            // Closing the one-button prompt still exits with code 1.
            answer.await.ok();
            on_exit(1);
        }
        .instrument(span)
        .await
    })
}

/// Starts both logs and opens their files in the product's logs directory,
/// and returns the checked product with its directories.
pub fn start_logs(product: Product) -> (Product, yard_paths::Paths) {
    let (product, paths) = start_trace(product, || {});
    open_log_files(&paths);
    (product, paths)
}

/// Starts both logs, and returns the checked product with its directories.
fn start_trace(product: Product, setup: impl FnOnce()) -> (Product, yard_paths::Paths) {
    yard_log::register_panic_boundary(yard_shell::in_database_request);
    yard_log::register_panic_boundary(yard_shell::in_background_job);
    // The logs start from the build values as they are, since `start` needs
    // the product; the product is then checked once the trace listens, so
    // its `product` group shows in `app-startup`.
    yard_log::start_with_setup(product, setup);
    let product = Product::new(product.name, product.version, product.identifier);
    let paths = yard_paths::Paths::from_env(&product);
    (product, paths)
}

/// Opens the files of both logs in the product's logs directory.
fn open_log_files(paths: &yard_paths::Paths) {
    let _group = tracing::info_span!("logs-prepare").entered();
    yard_log::open_files(paths.logs_dir());
}

/// Exits when another instance took this start, or would not, and otherwise
/// returns this start's listener, if it has one.
#[cfg(not(target_os = "macos"))]
fn settle_instance(
    product: Product,
    instance: yard_shell::Instance,
) -> Option<yard_shell::InstanceListener> {
    match instance {
        yard_shell::Instance::Forwarded => yard_log::exit(0),
        yard_shell::Instance::Refused(reason) => exit_refused(product, &reason),
        yard_shell::Instance::Listening(listener) => Some(listener),
        yard_shell::Instance::Alone(_) => None,
    }
}

#[cfg(not(target_os = "macos"))]
fn exit_refused(product: Product, reason: &str) -> ! {
    eprintln!("{} is already running: {reason}", product.name);
    yard_log::exit(1)
}

/// Hands system URLs and file URLs to their respective startup routes.
pub fn deliver_urls(open_urls: &RefCell<OpenUrls>, urls: Vec<String>) {
    let batch = yard_shell::split_file_urls(urls);
    let mut listener = open_urls.borrow_mut();
    if let Some(app) = &listener.app {
        app.spawn(async move |cx| {
            cx.update(|cx| open_batch(cx, batch));
        })
        .detach();
    } else {
        listener.early.push(batch);
    }
}

fn open_batch(cx: &mut App, (urls, paths): OpenBatch) {
    if !urls.is_empty() {
        yard_shell::open_urls(cx, urls);
    }
    if !paths.is_empty() {
        yard_shell::open_files(cx, paths);
    }
}

/// Sets up the app as the application does before it opens a window: the
/// settings, the theme, the shell, the extensions, the keymap, and the menus.
pub fn init(
    cx: &mut App,
    app: Application,
    paths: &yard_paths::Paths,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    open_urls: &RefCell<OpenUrls>,
) {
    init_app(
        cx,
        app,
        paths,
        extensions,
        menus,
        open_urls,
        Backends::default(),
    );
}

/// Backends to install before extensions load. Absent backends use the system.
#[derive(Default)]
pub struct Backends {
    pub secret_store: Option<SecretStore>,
    pub tray_backend: Option<TrayBackend>,
    pub autostart_backend: Option<AutostartBackend>,
}

/// Initializes the app with the given backend overrides.
pub fn init_with_backends(
    cx: &mut App,
    app: Application,
    paths: &yard_paths::Paths,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    open_urls: &RefCell<OpenUrls>,
    backends: Backends,
) {
    let updater = init_app(cx, app, paths, extensions, menus, open_urls, backends);
    if !app.update_url.is_empty() {
        start_update_check(cx, app, updater);
    }
}

/// Installs the native menus and records the bindings they were made with,
/// so that a rebuild sets them again only when the bindings differ.
fn install_menus(cx: &mut App, product: &Product, menus: fn(&Product, &App) -> Vec<gpui::Menu>) {
    yard_shell::set_menus(cx, menus(product, cx));
    yard_keymap::menus_installed(cx);
}

fn init_app(
    cx: &mut App,
    app: Application,
    paths: &yard_paths::Paths,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    open_urls: &RefCell<OpenUrls>,
    backends: Backends,
) -> Option<(HttpClient, yard_shell::Extension)> {
    let packaging = Packaging::detect_with(app.packaging, || {
        #[cfg(any(test, feature = "test-support"))]
        if cx.is_test()
            && let Some(probe) = cx.try_global::<PackageIdentityProbe>()
        {
            return (probe.0)();
        }
        has_package_identity()
    });
    let client = {
        let _group = tracing::info_span!("app-init").entered();
        yard_log::init_app(cx);
        // TODO(gpui-windows-cursor-hit-test): WindowFromPoint reenters WM_NCHITTEST during keyboard dispatch. Restore automatic hiding when GPUI defers the Windows cursor refresh.
        // https://github.com/Riso-platform-factory/YARD/issues/218
        #[cfg(windows)]
        cx.set_cursor_hide_mode(gpui::CursorHideMode::Never);
        if !packaging.is_packaged() {
            let product = app.product;
            cx.set_app_identity(product.identifier, product.name);
            tracing::debug!(
                identifier = product.identifier,
                name = product.name,
                "app identity set"
            );
        }
        install_global_shortcuts(cx, app.product);
        install_spellcheck(cx, paths.data_dir());
        yard_settings::init(cx);
        yard_settings::load(cx, paths.settings_file());
        crate::managed_config::load(cx, app.product);
        yard_settings::register::<yard_update::UpdateSettings>(cx);
        let updates = if !packaging.is_packaged()
            && !app.update_url.is_empty()
            && yard_settings::get::<yard_update::UpdateSettings>(cx).automatic
        {
            "feed"
        } else {
            "off"
        };
        tracing::debug!(packaged = packaging.is_packaged(), updates);
        yard_settings::watch(cx);
        yard_i18n::init(cx);
        yard_shell::init(cx);
        crate::window_creation::install_options_opener(cx, app, paths);
        yard_ui::init(cx);
        if cfg!(target_os = "linux") && !cx.compositor_name().is_empty() {
            yard_shell::install_prompt_renderer(cx);
        }
        yard_ui::load_user_themes(cx, &paths.themes_dir());
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        decorations::register(cx);
        yard_shell::set_product(cx, app.product);
        yard_shell::set_print_product_name(cx, app.product.name);
        yard_shell::set_window_title(cx, app.product.name);
        yard_shell::set_url_scheme(cx, app.url_scheme);
        yard_shell::set_layout_file(cx, paths.layout_file());
        yard_shell::set_state_file(cx, paths.state_file());
        yard_shell::set_store_dir(cx, paths.store_dir());
        yard_shell::set_cache_dir(cx, paths.cache_dir().to_path_buf());
        yard_shell::set_data_dir(cx, paths.data_dir().to_path_buf());
        yard_shell::set_data_file(cx, paths.data_file());
        yard_shell::install_recent_documents(cx);
        let product = app.product;
        match backends.secret_store {
            Some(store) => {
                yard_shell::set_secret_store(cx, store);
                tracing::debug!("set the supplied secret store");
            }
            None => {
                yard_shell::set_secret_store(
                    cx,
                    SecretStore::system(product.identifier, product.name),
                );
                tracing::debug!("set the system secret store");
            }
        }
        match backends.tray_backend {
            Some(backend) => {
                yard_shell::set_tray_backend(cx, backend);
                tracing::debug!("set the supplied tray backend");
            }
            None => {
                yard_shell::set_tray_backend(cx, TrayBackend::system(product.name));
                tracing::debug!("set the system tray backend");
            }
        }
        match backends.autostart_backend {
            Some(backend) => {
                yard_shell::set_autostart_backend(cx, backend);
                tracing::debug!("set the supplied autostart backend");
            }
            None if packaging.is_packaged() => {
                yard_shell::set_autostart_backend(cx, AutostartBackend::unsupported());
                tracing::debug!("set the unavailable autostart backend");
            }
            None => {
                yard_shell::set_autostart_backend(
                    cx,
                    AutostartBackend::system(product.identifier, product.name),
                );
                tracing::debug!("set the system autostart backend");
            }
        }
        install_system_events(cx);
        dock_taskbar::install(cx, product.identifier);
        yard_settings::register::<NetworkSettings>(cx);
        let agent = yard_http::user_agent(product.name, product.version);
        #[cfg(feature = "test-support")]
        let installed = yard_shell::installed_http_client(cx);
        #[cfg(not(feature = "test-support"))]
        let installed: Option<HttpClient> = None;
        let client = installed
            .clone()
            .map(Ok)
            .unwrap_or_else(|| {
                HttpClient::new_with_managed_proxy(
                    &agent,
                    yard_settings::get::<NetworkSettings>(cx),
                    yard_settings::is_managed(cx, "network", "proxy"),
                )
            })
            .inspect_err(|error| log::error!("HTTP client failed to start: {error}"))
            .ok();
        let shell_client = client.clone().unwrap_or_else(HttpClient::unavailable);
        if installed.is_none() {
            yard_shell::set_http_client(cx, shell_client.clone());
        }
        yard_shell::install_http_streams(cx);
        cx.set_http_client(Arc::new(shell_client.for_caller("gpui")));
        yard_ui::image::install_remote_images(
            cx,
            shell_client.for_caller("images"),
            Some(paths.cache_dir().to_path_buf()),
        );
        yard_settings::observe::<NetworkSettings>(cx, move |cx| {
            shell_client.reconfigure_with_managed_proxy(
                yard_settings::get::<NetworkSettings>(cx),
                yard_settings::is_managed(cx, "network", "proxy"),
            );
        })
        .detach();
        let named_paths = paths.clone();
        yard_shell::set_named_layout_files(cx, move |name| named_paths.named_layout_file(name));
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, app.bars);
        yard_shell::install_background_jobs_status(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_ui::bind_text_area_keys(cx);
        yard_ui::bind_number_field_keys(cx);
        yard_shell::handle_quit(cx);
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() || yard_shell::last_window_close_pending(cx) {
                // Let the shell capture its session and node state on release.
                cx.defer(last_window_closed);
            }
        })
        .detach();
        client
    };
    let early = std::mem::take(&mut open_urls.borrow_mut().early);
    for batch in early {
        open_batch(cx, batch);
    }
    let updater = {
        yard_settings::register::<ExtensionSettings>(cx);
        let settings = yard_settings::get::<ExtensionSettings>(cx);
        let (off, on): (Vec<_>, Vec<_>) = extensions
            .iter()
            .map(|&(name, _)| name)
            .partition(|name| settings.is_off(name));
        let _group =
            tracing::info_span!("extensions-load", count = extensions.len(), off = off.len())
                .entered();
        for (name, value) in &settings.0 {
            if !value.is_boolean() {
                log::warn!("extension {name:?} in the extensions setting is not true or false");
            } else if !extensions.iter().any(|(known, _)| known == name) {
                log::warn!("unknown extension {name:?} in the extensions setting");
            }
        }
        yard_shell::set_extensions_off(cx, !off.is_empty());
        // Claim every namespace before running any extension code.
        let handles: Vec<_> = extensions
            .iter()
            .map(|&(name, init)| {
                let enabled = !off.contains(&name);
                let handle = yard_shell::Extension::new_for_startup(cx, name, enabled);
                (name, init, enabled, handle)
            })
            .collect();
        let updater = client
            .filter(|_| !packaging.is_packaged() && !app.update_url.is_empty())
            .and_then(|client| {
                yard_shell::Extension::new(cx, "update").map(|extension| (client, extension))
            });
        yard_ui::close_color_namespace_claims(cx);
        for (name, init, enabled, handle) in handles {
            let _group = tracing::info_span!("extension-init", extension = name).entered();
            if !enabled {
                tracing::info!("turned off");
            } else if let Some(extension) = handle {
                extension.run_init(cx, init);
            }
        }
        yard_settings::observe::<ExtensionSettings>(cx, move |cx| {
            let settings = yard_settings::get::<ExtensionSettings>(cx);
            let names = on
                .iter()
                .copied()
                .filter(|name| settings.is_off(name))
                .chain(off.iter().copied().filter(|name| !settings.is_off(name)))
                .collect::<Vec<_>>();
            if !names.is_empty() {
                let _group = tracing::info_span!("extensions-setting-changed", ?names).entered();
                tracing::info!("applies at the next start");
            }
        })
        .detach();
        updater
    };
    yard_ui::finish_theme_startup(cx);
    yard_ui::watch_user_themes(cx, paths.themes_dir());
    yard_settings::describe::<NetworkSettings>(cx);
    yard_settings::describe::<yard_update::UpdateSettings>(cx);
    if let Some(path) = yard_settings::settings_path(cx) {
        let writer =
            yard_settings::SchemaFileWriter::new(path.with_file_name("settings.schema.json"));
        writer.schedule(cx);
        cx.observe_global::<yard_ui::ThemeSuggestionsChanged>(move |cx| writer.schedule(cx))
            .detach();
    }
    // Hand over any requests that arrived during extension initialization.
    // GPUI queues subsequent deliveries on the main thread in callback order.
    let early = {
        let mut listener = open_urls.borrow_mut();
        listener.app = Some(cx.to_async());
        std::mem::take(&mut listener.early)
    };
    for batch in early {
        open_batch(cx, batch);
    }
    yard_shell::extensions_loaded(cx);
    yard_keymap::load_user_keymap(cx, &paths.keymap_file());
    yard_shell::install_keymap_notice(cx, paths.keymap_file());
    yard_shell::install_settings_notice(cx, paths.settings_file());
    yard_keymap::watch_user_keymap(cx, paths.keymap_file());
    let product = app.product;
    install_menus(cx, &product, menus);
    yard_shell::install_dock_menu(cx);
    yard_i18n::on_locale_change(cx, move |cx| {
        install_menus(cx, &product, menus);
        yard_shell::install_dock_menu(cx);
    });
    // A layout change or a keymap.json reload rebuilds every binding; the
    // menus are set again so that their key labels follow.
    yard_keymap::on_bindings_rebuilt(cx, move |cx| install_menus(cx, &product, menus));
    yard_keymap::watch_keyboard_layout(cx);
    let reopen_paths = paths.clone();
    yard_shell::set_reopen_handler(cx, move |cx| {
        if yard_shell::has_pending_window_open(cx) {
            tracing::debug!("window open pending");
            return;
        }
        let app = startup_window_defaults(app);
        let Some(saved) = yard_shell::kept_session_window(cx) else {
            tracing::debug!("opening default window");
            return open_default_window(cx, app, &reopen_paths);
        };
        tracing::debug!("restoring last window");
        let file = reopen_paths.window_file();
        yard_shell::with_main_window_reservation(cx, move |cx, main| {
            let reopen_span = tracing::Span::current();
            let task = open_session_window(cx, app, &saved, main.then(|| file.clone()), None);
            cx.spawn(async move |cx| {
                async move {
                    if task.await.is_err() {
                        let fallback = cx.update(|cx| try_open_window(cx, app, None, None));
                        match fallback.await {
                            Ok(window) if main => {
                                // Fails only when the fallback window has closed.
                                window
                                    .update(cx, |_, window, cx| {
                                        yard_shell::track_window_bounds(window, cx, file);
                                    })
                                    .ok();
                            }
                            Ok(_) => {}
                            Err(error) => cx.update(|cx| report_open_failure(cx, error)),
                        }
                    }
                }
                .instrument(reopen_span)
                .await;
            })
        })
        .detach();
    });
    let paths = paths.clone();
    yard_shell::set_window_opener(cx, move |cx| {
        open_default_window(cx, startup_window_defaults(app), &paths);
    });
    updater
}

fn open_default_window(cx: &mut App, app: Application, paths: &yard_paths::Paths) {
    let caller_span = tracing::Span::current();
    let paths = paths.clone();
    let task = yard_shell::with_main_window_reservation(cx, move |cx, main| {
        open_new_window(cx, app, &paths, main, WindowDefaults::DEFAULT, None)
    });
    cx.spawn(async move |cx| {
        async move {
            if let Err(error) = task.await {
                cx.update(|cx| report_open_failure(cx, error));
            }
        }
        .instrument(caller_span)
        .await;
    })
    .detach();
}

fn report_open_failure(cx: &mut App, error: WindowOpenError) {
    let reason = match error {
        WindowOpenError::InvalidSize { .. } => "invalid_size",
        WindowOpenError::Platform => "platform",
    };
    log::error!("a new window could not be opened ({reason})");
    yard_shell::show_window_open_error(cx);
}

pub(crate) fn open_new_window(
    cx: &mut App,
    app: Application,
    paths: &yard_paths::Paths,
    main: bool,
    overrides: WindowDefaults,
    title: Option<SharedString>,
) -> Task<Result<gpui::AnyWindowHandle, WindowOpenError>> {
    if main {
        yard_shell::track_session(cx, paths.session_file());
    }
    let task = open_configured_window(
        cx,
        app,
        WindowRequest {
            window_file: main.then(|| paths.window_file()),
            main,
            overrides,
            requested_title: title,
            ..Default::default()
        },
    );
    if !main {
        return task;
    }
    let caller_span = tracing::Span::current();
    cx.spawn(async move |cx| {
        async move {
            let window = task.await?;
            cx.update(yard_shell::files_ready);
            Ok(window)
        }
        .instrument(caller_span)
        .await
    })
}

fn last_window_closed(cx: &mut App) {
    if !cx.windows().is_empty() {
        yard_shell::finish_last_window_close(false, cx, |_| {});
        return;
    }
    let policy = yard_shell::last_window_policy(cx);
    let keep_alive = yard_shell::has_keep_alive(cx);
    let group = tracing::info_span!("last-window-closed", ?policy, keep_alive);
    let _entered = group.enter();
    let stay_alive = !yard_shell::last_window_policy_quits(cx);
    if !stay_alive && yard_shell::wait_for_pending_window_open(cx, last_window_closed) {
        tracing::debug!("quit waits for a window being opened");
        return;
    }
    // A normal close drained while the host was alive. Finish its job hold
    // synchronously. Direct platform removal has no hold or preflight.
    if stay_alive || yard_shell::last_window_close_pending(cx) {
        finish_last_window(!stay_alive, cx);
    } else if !yard_shell::finish_last_window_close(true, cx, |cx| {
        let group = group.clone();
        yard_shell::prepare_to_quit(cx, move |cx| {
            group.in_scope(|| {
                if yard_shell::wait_for_pending_window_open(cx, last_window_closed) {
                    tracing::debug!("quit waits for a window being opened");
                    return;
                }
                finish_last_window(
                    cx.windows().is_empty() && yard_shell::last_window_policy_quits(cx),
                    cx,
                );
            });
        });
    }) {
        tracing::debug!("staying alive");
        yard_shell::save_closed_window_state(cx);
    }
}

fn finish_last_window(will_quit: bool, cx: &mut App) {
    if !yard_shell::finish_last_window_close(will_quit, cx, |cx| {
        yard_shell::commit_saves(cx);
        tracing::debug!("quitting");
        cx.quit();
    }) {
        tracing::debug!("staying alive");
        yard_shell::save_closed_window_state(cx);
    }
}

/// Starts checking the product's update address, when it names one, and
/// installing what it finds, through an extension handle named `update` for
/// the toasts.
fn start_update_check(
    cx: &mut App,
    app: Application,
    updater: Option<(HttpClient, yard_shell::Extension)>,
) {
    if !yard_settings::get::<yard_update::UpdateSettings>(cx).automatic {
        return;
    }
    let product = app.product;
    let url = app.update_url;
    if url.is_empty() {
        tracing::debug!("no update address");
        return;
    }
    let Some((client, extension)) = updater else {
        return;
    };
    yard_update::start(
        cx,
        &extension,
        product,
        url,
        Arc::new(client.for_caller("update")),
    );
}

/// The options every window of the product starts from: its title bar, its
/// `app_id`, which Wayland and X11 match with the product's `.desktop` file,
/// and on Linux and FreeBSD its X11 icon.
pub fn window_options(app: Application, cx: &App) -> WindowOptions {
    let product = app.product;
    let window_background = yard_ui::window_background(cx);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let window_decorations = decorations::window_decorations(cx);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    tracing::debug!(app_id = product.identifier, background = ?window_background, decorations = ?window_decorations, "window options");
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    tracing::debug!(app_id = product.identifier, background = ?window_background, "window options");
    WindowOptions {
        titlebar: Some(yard_ui::titlebar_options(product.name)),
        #[cfg(target_os = "macos")]
        app_owns_titlebar_drag: true,
        window_background,
        app_id: Some(product.identifier.to_owned()),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        icon: app.window_icon.and_then(app_icon),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        window_decorations: Some(window_decorations),
        ..Default::default()
    }
}

/// Decodes the application's PNG for this window.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn app_icon(png: &[u8]) -> Option<Arc<gpui::BgraImage>> {
    let icon = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        // `build.rs` wrote this PNG with the same crate, so a failure is a bug.
        .inspect_err(|error| tracing::error!("the window icon does not decode: {error}"))
        .ok()?;
    gpui::BgraImage::from_rgba(icon.into_rgba8())
        .map(Arc::new)
        .inspect_err(|error| tracing::error!("cannot convert the window icon to BGRA: {error}"))
        .ok()
}

/// Opens the saved session or a fresh window, then enables file delivery
/// as soon as the first window is open.
pub fn open_initial_windows(cx: &mut App, app: Application, paths: &yard_paths::Paths) {
    open_initial_windows_with_completion(cx, app, paths, |_| {});
}

/// Opens the initial windows and invokes `on_complete` after the restore and
/// saved-files warning handoff have finished.
pub fn open_initial_windows_with_completion(
    cx: &mut App,
    app: Application,
    paths: &yard_paths::Paths,
    on_complete: impl FnOnce(&mut App) + 'static,
) {
    let app = startup_window_defaults(app);
    // Pair all saved states with their windows before another open can run.
    let session = yard_shell::restore_session(cx, paths.session_file()).map(|windows| {
        let mut states = yard_shell::take_startup_window_states(cx);
        windows
            .into_iter()
            .map(|saved| (saved, states.next().unwrap_or_default()))
            .collect::<Vec<_>>()
    });
    let paths = paths.clone();
    let caller_span = tracing::Span::current();
    yard_shell::with_main_window_reservation(cx, move |cx, main| {
        cx.spawn(async move |cx| {
            async move {
                let mut windows = Vec::new();
                let restoring = session.is_some();
                if let Some(saved_windows) = session {
                    windows.reserve(saved_windows.len());
                    for (saved, state) in saved_windows {
                        let first = windows.is_empty();
                        let window_file = (main && first).then(|| paths.window_file());
                        let task = cx.update(|cx| {
                            open_session_window(cx, app, &saved, window_file, Some(state))
                        });
                        if let Ok(window) = task.await {
                            windows.push(window);
                            if first {
                                cx.update(yard_shell::files_ready);
                            }
                        }
                    }
                    // File delivery can close a restored window while later opens run.
                    cx.update(|cx| {
                        let live = cx.windows();
                        windows.retain(|window| live.contains(window));
                    });
                }
                if windows.is_empty() {
                    // A fresh fallback must bypass window.json as well as session placement.
                    let task = cx.update(|cx| {
                        open_configured_window(
                            cx,
                            app,
                            WindowRequest {
                                window_file: (main && !restoring).then(|| paths.window_file()),
                                main,
                                ..Default::default()
                            },
                        )
                    });
                    let window = task.await.unwrap_or_else(|error| {
                        panic!("{} window opens: {error}", app.product.name)
                    });
                    if main && restoring {
                        let file = paths.window_file();
                        // Fails only when the restored window has closed.
                        window
                            .update(cx, |_, window, cx| {
                                yard_shell::track_window_bounds(window, cx, file);
                            })
                            .ok();
                    }
                    windows.push(window);
                    cx.update(yard_shell::files_ready);
                }
                let data_dir = paths.data_dir().to_path_buf();
                cx.update(|cx| {
                    yard_shell::show_saved_files_warning(cx, &windows, data_dir);
                    on_complete(cx);
                });
            }
            .instrument(caller_span)
            .await;
        })
    })
    .detach();
}

/// Opens a window of the product at `bounds`, or else at the bounds saved in
/// `window_file`. Only the main window keeps the file up to date.
pub fn open_window(
    cx: &mut App,
    app: Application,
    window_file: Option<std::path::PathBuf>,
    bounds: Option<gpui::WindowBounds>,
) -> Task<gpui::AnyWindowHandle> {
    let name = app.product.name;
    let task = try_open_window(cx, app, window_file, bounds);
    cx.spawn(async move |_| {
        task.await
            .unwrap_or_else(|error| panic!("{name} window opens: {error}"))
    })
}

/// Opens a window of the product and reports invalid sizes or a platform refusal.
pub fn try_open_window(
    cx: &mut App,
    app: Application,
    window_file: Option<PathBuf>,
    bounds: Option<WindowBounds>,
) -> Task<Result<gpui::AnyWindowHandle, WindowOpenError>> {
    let reserve = window_file.is_some();
    let open = move |cx: &mut App, main| {
        open_configured_window(
            cx,
            app,
            WindowRequest {
                window_file,
                main,
                explicit: bounds,
                ..Default::default()
            },
        )
    };
    if reserve {
        yard_shell::with_main_window_reservation(cx, open)
    } else {
        open(cx, false)
    }
}

fn startup_window_defaults(app: Application) -> Application {
    if let Err(WindowOpenError::InvalidSize { field }) =
        validate_window_sizes(app.window, WindowDefaults::DEFAULT, None)
    {
        tracing::warn!(
            reason = "invalid-configured-size",
            field,
            "using default window sizes"
        );
        log::warn!("invalid {field}; using default window sizes");
        return app.window_defaults(WindowDefaults::DEFAULT);
    }
    app
}

/// Opens a window of the saved session with its bounds and layers; the
/// main window, the first, also keeps `window.json` up to date.
fn open_session_window(
    cx: &mut App,
    app: Application,
    saved: &yard_shell::SessionWindow,
    window_file: Option<PathBuf>,
    startup_state: Option<yard_shell::SavedWindowState>,
) -> Task<Result<gpui::AnyWindowHandle, WindowOpenError>> {
    let caller_span = tracing::Span::current();
    let mut request = WindowRequest {
        main: window_file.is_some(),
        window_file,
        session: Some(saved.clone()),
        startup_state,
        ..Default::default()
    };
    let first = open_configured_window(cx, app, request.clone());
    cx.spawn(async move |cx| {
        async move {
            if let Ok(window) = first.await {
                return Ok(window);
            }
            let retry = cx.update(|cx| {
                yard_shell::session_restore_failed(cx);
                if let Some(saved) = &mut request.session {
                    saved.bounds = None;
                    saved.display = None;
                }
                open_configured_window(cx, app, request)
            });
            let window = retry.await?;
            tracing::warn!("a saved window could not be opened; opened with default bounds");
            log::warn!("a saved window could not be opened; opened with default bounds");
            Ok(window)
        }
        .instrument(caller_span)
        .await
    })
}

/// Why an application window could not be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOpenError {
    InvalidSize { field: &'static str },
    Platform,
}

impl std::fmt::Display for WindowOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSize { field } => write!(f, "invalid {field}"),
            Self::Platform => f.write_str("the platform refused to open the window"),
        }
    }
}

impl std::error::Error for WindowOpenError {}

fn valid_size(size: Size<Pixels>) -> bool {
    [size.width, size.height]
        .into_iter()
        .map(f32::from)
        .all(|axis| axis.is_finite() && axis > 0.)
}

pub(crate) fn validate_window_sizes(
    app: WindowDefaults,
    window: WindowDefaults,
    bounds: Option<WindowBounds>,
) -> Result<(), WindowOpenError> {
    for (field, size) in [
        (
            "explicit bounds",
            bounds.map(|bounds| bounds.get_bounds().size),
        ),
        ("window initial size", window.initial_size),
        ("window minimum size", window.min_size),
        ("application initial size", app.initial_size),
        ("application minimum size", app.min_size),
    ] {
        if size.is_some_and(|size| !valid_size(size)) {
            return Err(WindowOpenError::InvalidSize { field });
        }
    }
    Ok(())
}

fn valid_saved_bounds(bounds: WindowBounds) -> bool {
    let Bounds { origin, size } = bounds.get_bounds();
    valid_size(size) && f32::from(origin.x).is_finite() && f32::from(origin.y).is_finite()
}

struct WindowGeometry {
    bounds: Option<WindowBounds>,
    display: Option<DisplayId>,
    minimum: Option<Size<Pixels>>,
    size: Size<Pixels>,
    source: &'static str,
    minimum_capped: bool,
    fitted: bool,
}

enum WindowOpenState {
    Windowed,
    Maximized,
    Fullscreen,
}

fn window_state_of(bounds: WindowBounds) -> WindowOpenState {
    match bounds {
        WindowBounds::Maximized(_) => WindowOpenState::Maximized,
        WindowBounds::Fullscreen(_) => WindowOpenState::Fullscreen,
        WindowBounds::Windowed(_) => WindowOpenState::Windowed,
    }
}

/// Decides a new window's initial size, state, and source in contract order.
/// Full screen is never inherited from the active window.
fn choose_window_initial(
    explicit: Option<WindowBounds>,
    saved: Option<WindowBounds>,
    window_initial: Option<Size<Pixels>>,
    active: Option<WindowBounds>,
    app_initial: Option<Size<Pixels>>,
) -> (Option<Size<Pixels>>, WindowOpenState, &'static str) {
    if let Some(bounds) = explicit {
        (
            Some(bounds.get_bounds().size),
            window_state_of(bounds),
            "explicit",
        )
    } else if let Some(bounds) = saved {
        (
            Some(bounds.get_bounds().size),
            window_state_of(bounds),
            "saved",
        )
    } else if let Some(size) = window_initial {
        (Some(size), WindowOpenState::Windowed, "window")
    } else if let Some(bounds) = active {
        let state = match bounds {
            WindowBounds::Maximized(_) => WindowOpenState::Maximized,
            WindowBounds::Windowed(_) | WindowBounds::Fullscreen(_) => WindowOpenState::Windowed,
        };
        (Some(bounds.get_bounds().size), state, "active")
    } else if let Some(size) = app_initial {
        (Some(size), WindowOpenState::Windowed, "application")
    } else {
        (None, WindowOpenState::Windowed, "default")
    }
}

fn resolve_window_geometry(
    cx: &mut App,
    explicit: Option<WindowBounds>,
    saved: Option<WindowBounds>,
    saved_display: Option<DisplayId>,
    app: WindowDefaults,
    window: WindowDefaults,
) -> WindowGeometry {
    #[allow(
        clippy::disallowed_methods,
        reason = "new window without explicit bounds inherits size and state from the active window"
    )]
    let active = cx.active_window().and_then(|handle| {
        handle
            .update(cx, |_, window, cx| {
                (window.window_bounds(), window.display(cx))
            })
            .ok()
    });
    let active_window_bounds = active.as_ref().map(|(bounds, _)| *bounds);
    let active_bounds = active_window_bounds.map(|bounds| bounds.get_bounds());
    let placement = explicit.or(saved);
    let (initial, state, source) = choose_window_initial(
        explicit,
        saved,
        window.initial_size,
        active_window_bounds,
        app.initial_size,
    );
    let requested_minimum = window.min_size.or(app.min_size);

    // Explicit bounds without configured sizes, saved placements with a
    // display, and unconfigured defaults are passed on as they are, except
    // when fitting must preserve maximization or avoid inheriting full screen.
    let active_non_windowed = placement.is_none()
        && matches!(
            active_window_bounds,
            Some(WindowBounds::Maximized(_) | WindowBounds::Fullscreen(_))
        );
    let fit = requested_minimum.is_some()
        || active_non_windowed
        || (explicit.is_none() && saved.is_some() && saved_display.is_none())
        || ((explicit.is_some() || saved.is_none())
            && (window.initial_size.is_some() || app.initial_size.is_some()));
    if !fit {
        let size = initial.unwrap_or_else(|| {
            let display = match saved_display {
                Some(id) => cx.find_display(id),
                None => cx.primary_display(),
            };
            display.map_or(gpui::DEFAULT_WINDOW_SIZE, |display| {
                display.default_bounds().size
            })
        });
        return WindowGeometry {
            bounds: placement,
            display: saved_display,
            minimum: None,
            size,
            source,
            minimum_capped: false,
            fitted: false,
        };
    }

    let active_display = if placement.is_none() {
        active.and_then(|(_, display)| display)
    } else {
        None
    };
    let display = saved_display
        .and_then(|id| cx.find_display(id))
        .or(active_display)
        .or_else(|| cx.primary_display());
    #[cfg(any(test, feature = "test-support"))]
    let visible_override = cx.try_global::<VisibleAreaOverride>().map(|area| area.0);
    #[cfg(not(any(test, feature = "test-support")))]
    let visible_override = None;
    let visible = visible_override.or_else(|| {
        display.as_ref().map(|display| {
            platform_visible_bounds(
                cx,
                display.as_ref(),
                placement
                    .map(|bounds| bounds.get_bounds().origin)
                    .or(active_bounds.map(|bounds| bounds.origin)),
            )
        })
    });
    let requested_size = initial
        .or_else(|| {
            display
                .as_ref()
                .map(|display| display.default_bounds().size)
        })
        .unwrap_or(gpui::DEFAULT_WINDOW_SIZE);
    let minimum =
        requested_minimum.map(|minimum| visible.map_or(minimum, |area| minimum.min(&area.size)));
    let size = minimum.map_or(requested_size, |minimum| requested_size.max(&minimum));
    let size = visible.map_or(size, |area| size.min(&area.size));

    let last_origin = visible.map(|area| {
        point(
            area.origin.x + (area.size.width - size.width),
            area.origin.y + (area.size.height - size.height),
        )
    });
    let origin = if let Some(bounds) = placement {
        bounds.get_bounds().origin
    } else if let Some(base) = active_bounds {
        let proposed = base.origin + point(px(25.), px(25.));
        if let Some((area, last)) = visible.zip(last_origin) {
            match (proposed.x <= last.x, proposed.y <= last.y) {
                (true, true) => proposed,
                (false, true) => point(area.origin.x, base.origin.y),
                (true, false) => point(base.origin.x, area.origin.y),
                (false, false) => area.origin,
            }
        } else {
            proposed
        }
    } else if let Some(area) = visible {
        let center = area.center();
        point(center.x - size.width / 2., center.y - size.height / 2.)
    } else {
        point(px(0.), px(0.))
    };
    let fitted_origin = visible.zip(last_origin).map_or(origin, |(area, last)| {
        point(
            origin.x.clamp(area.origin.x, last.x),
            origin.y.clamp(area.origin.y, last.y),
        )
    });
    let bounds = Bounds::new(fitted_origin, size);
    let bounds = match state {
        WindowOpenState::Maximized => WindowBounds::Maximized(bounds),
        WindowOpenState::Fullscreen => WindowBounds::Fullscreen(bounds),
        WindowOpenState::Windowed => WindowBounds::Windowed(bounds),
    };
    WindowGeometry {
        bounds: Some(bounds),
        display: if placement.is_some() {
            saved_display
        } else {
            display.map(|display| display.id())
        },
        minimum,
        size,
        source,
        minimum_capped: minimum != requested_minimum,
        fitted: size != requested_size || fitted_origin != origin,
    }
}

#[derive(Clone, Default)]
struct WindowRequest {
    // An explicit open can read the saved display even for a secondary window.
    // Only the reservation owner installs a bounds tracker.
    window_file: Option<PathBuf>,
    main: bool,
    explicit: Option<WindowBounds>,
    overrides: WindowDefaults,
    session: Option<yard_shell::SessionWindow>,
    startup_state: Option<yard_shell::SavedWindowState>,
    requested_title: Option<SharedString>,
}

fn open_configured_window(
    cx: &mut App,
    app: Application,
    request: WindowRequest,
) -> Task<Result<gpui::AnyWindowHandle, WindowOpenError>> {
    let WindowRequest {
        window_file,
        main,
        explicit,
        overrides,
        session,
        startup_state,
        requested_title,
    } = request;
    if let Err(error) = validate_window_sizes(app.window, overrides, explicit) {
        return Task::ready(Err(error));
    }
    let window_open_span = tracing::info_span!("window-open");
    let _group = window_open_span.clone().entered();
    let saved_file = window_file
        .as_ref()
        .and_then(|file| yard_shell::saved_window_bounds(cx, file));
    let (saved, display) = match &session {
        Some(session) => (session.bounds, session.display),
        None => saved_file.map_or((None, None), |(bounds, display)| (Some(bounds), display)),
    };
    let (saved, display) = if saved.is_some_and(|bounds| !valid_saved_bounds(bounds)) {
        (None, None)
    } else {
        (saved, display)
    };
    let geometry = resolve_window_geometry(cx, explicit, saved, display, app.window, overrides);
    tracing::debug!(
        source = geometry.source,
        width = f32::from(geometry.size.width),
        height = f32::from(geometry.size.height),
        "resolved window size"
    );
    if geometry.minimum_capped {
        tracing::warn!(
            reason = "minimum-exceeds-visible-area",
            "reduced window minimum"
        );
        log::warn!("window minimum reduced to fit the visible area");
    }
    if geometry.fitted {
        tracing::warn!(
            reason = "fit-visible-area-and-minimum",
            "adjusted window bounds"
        );
    }
    // Pinned GPUI sends the X11 fullscreen request before MapWindow. Open at
    // the restore bounds and request fullscreen after GPUI has mapped it.
    let (window_bounds, request_fullscreen) = match geometry.bounds {
        Some(WindowBounds::Fullscreen(bounds)) if cx.compositor_name() == "X11" => {
            (Some(WindowBounds::Windowed(bounds)), true)
        }
        bounds => (bounds, false),
    };
    let mut options = WindowOptions {
        window_bounds,
        display_id: geometry.display,
        window_min_size: geometry.minimum,
        ..window_options(app, cx)
    };
    let own_title = requested_title.filter(|title| !title.trim().is_empty());
    let opening_title = own_title
        .as_ref()
        .or_else(|| yard_shell::application_window_title(cx));
    // TODO(window-options-a11y-title): GPUI's accessibility activation snapshot
    // keeps the creation title. Update it after renames when GPUI supports it.
    // https://github.com/Riso-platform-factory/YARD/issues/78
    if let Some(title) = opening_title
        && let Some(titlebar) = options.titlebar.as_mut()
    {
        titlebar.title = Some(title.clone());
    }
    #[cfg(any(test, feature = "test-support"))]
    if let Some(hook) = cx.try_global::<WindowCreationHook>()
        && (hook.0)(&options).is_err()
    {
        return Task::ready(Err(platform_refused()));
    }
    // TODO(gpui-x11-a11y-window-bounds): AT-SPI screen coordinates ignore moved X11 windows
    // because GPUI never updates its native adapter bounds. Wiring window bounds updates inside
    // GPUI unblocks correct coordinates.
    // https://github.com/Riso-platform-factory/YARD/issues/30
    let builder_span = window_open_span.clone();
    let completion_span = window_open_span.clone();
    let guard = yard_shell::begin_window_open(cx);
    let pending = cx.open_window(options, move |window, cx| {
        let _span = builder_span.enter();
        yard_ui::follow_appearance(window, cx);
        yard_shell::create_shell(
            window,
            cx,
            session.as_ref(),
            own_title,
            startup_state,
            window_bounds,
        )
    });
    cx.spawn(async move |cx| {
        async move {
            let Ok(window) = pending.await else {
                cx.update(|cx| guard.settle(cx));
                return Err(platform_refused());
            };
            #[cfg(any(test, feature = "test-support"))]
            if cx.update(crate::window_creation::take_async_window_refusal) {
                // Fails only when the window is already gone.
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
                cx.update(|cx| guard.settle(cx));
                return Err(platform_refused());
            }
            if window
                .update(cx, |_, window, cx| {
                    if main && let Some(file) = window_file {
                        yard_shell::track_window_bounds(window, cx, file);
                    }
                    yard_shell::activate_window(window, cx);
                    // TODO(gpui-reopen-maximized): GPUI X11 ignores Maximized at open. On Windows the hidden HWND reports maximized until the deferred SW_SHOW can show it windowed. Remove when GPUI opens both maximized.
                    // https://github.com/Riso-platform-factory/YARD/issues/229
                    if matches!(window_bounds, Some(WindowBounds::Maximized(_))) {
                        if !window.is_maximized() {
                            request_maximization(window);
                        } else if !window.is_visible() {
                            let mut pending = Some(window_open_span);
                            window
                                .observe_window_visibility(move |visibility, window, _| {
                                    if visibility.is_visible()
                                        && let Some(span) = pending.take()
                                        && !window.is_maximized()
                                    {
                                        span.in_scope(|| request_maximization(window));
                                    }
                                })
                                .detach();
                        }
                    }
                    if request_fullscreen {
                        window.dispatch_action(Box::new(yard_shell::ToggleFullScreen), cx);
                    }
                })
                .is_err()
            {
                cx.update(|cx| guard.settle(cx));
                return Err(platform_refused());
            }
            cx.update(|cx| {
                cx.activate(true);
                guard.settle(cx);
            });
            Ok(window.into())
        }
        .instrument(completion_span)
        .await
    })
}

fn request_maximization(window: &gpui::Window) {
    tracing::debug!("requesting maximization after window activation");
    window.zoom_window();
}

fn platform_refused() -> WindowOpenError {
    tracing::warn!(
        reason = "platform-refused",
        "could not open the requested window"
    );
    log::warn!("the platform refused to open the requested window");
    WindowOpenError::Platform
}

#[cfg(any(test, feature = "test-support"))]
type CreationHook = dyn Fn(&WindowOptions) -> Result<(), WindowOpenError>;

#[cfg(any(test, feature = "test-support"))]
pub(crate) struct WindowCreationHook(pub(crate) Box<CreationHook>);

#[cfg(any(test, feature = "test-support"))]
impl gpui::Global for WindowCreationHook {}

#[cfg(any(test, feature = "test-support"))]
pub(crate) struct VisibleAreaOverride(pub(crate) Bounds<Pixels>);

#[cfg(any(test, feature = "test-support"))]
impl gpui::Global for VisibleAreaOverride {}

/// Intersects physical EWMH work-area coordinates with a logical display.
pub fn x11_work_area_bounds(
    display: Bounds<Pixels>,
    work_area: Option<[i64; 4]>,
    scale: f32,
) -> Bounds<Pixels> {
    let Some([x, y, width, height]) = work_area else {
        return display;
    };
    if !scale.is_finite() || scale <= 0. || width <= 0 || height <= 0 {
        return display;
    }
    let left = (x as f32 / scale).max(f32::from(display.origin.x));
    let top = (y as f32 / scale).max(f32::from(display.origin.y));
    let right =
        ((x as f32 + width as f32) / scale).min(f32::from(display.origin.x + display.size.width));
    let bottom =
        ((y as f32 + height as f32) / scale).min(f32::from(display.origin.y + display.size.height));
    if right <= left || bottom <= top {
        return display;
    }
    Bounds::new(
        point(px(left), px(top)),
        gpui::size(px(right - left), px(bottom - top)),
    )
}

/// Selects a monitor using half-open logical bounds and applies the desktop work area.
pub fn x11_monitor_work_area(
    monitors: &[Bounds<Pixels>],
    work_area: Bounds<Pixels>,
    position: gpui::Point<Pixels>,
) -> Bounds<Pixels> {
    let monitor = monitors
        .iter()
        .find(|bounds| {
            position.x >= bounds.origin.x
                && position.y >= bounds.origin.y
                && position.x < bounds.origin.x + bounds.size.width
                && position.y < bounds.origin.y + bounds.size.height
        })
        .or_else(|| monitors.first());
    let Some(monitor) = monitor else {
        return work_area;
    };
    let left = monitor.origin.x.max(work_area.origin.x);
    let top = monitor.origin.y.max(work_area.origin.y);
    let right =
        (monitor.origin.x + monitor.size.width).min(work_area.origin.x + work_area.size.width);
    let bottom =
        (monitor.origin.y + monitor.size.height).min(work_area.origin.y + work_area.size.height);
    if right <= left || bottom <= top {
        return *monitor;
    }
    Bounds::new(point(left, top), gpui::size(right - left, bottom - top))
}

/// Matches pinned GPUI selection: a nonempty Wayland display takes precedence.
#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    test,
    feature = "test-support"
))]
pub fn x11_session(wayland_display: Option<&str>, display: Option<&str>) -> bool {
    !wayland_display.is_some_and(|value| !value.is_empty())
        && display.is_some_and(|value| !value.is_empty())
}

/// One X root, with physical geometry and its GPUI logical scale.
#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    test,
    feature = "test-support"
))]
pub struct X11Screen {
    pub root: u32,
    pub screen_number: u32,
    pub scale: f32,
    pub bounds: Bounds<Pixels>,
    pub monitors: Vec<Bounds<Pixels>>,
    pub work_area: Option<[i64; 4]>,
}

/// Selects by GPUI screen number, then converts and intersects its geometry.
#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    test,
    feature = "test-support"
))]
pub fn x11_screen_work_area(
    screens: &[X11Screen],
    selected_display: u32,
    position: gpui::Point<Pixels>,
) -> (Bounds<Pixels>, f32) {
    let Some(screen) = screens
        .iter()
        .find(|screen| screen.screen_number == selected_display)
    else {
        return (Bounds::default(), 1.);
    };
    let scale = if screen.scale.is_finite() && screen.scale > 0. {
        screen.scale
    } else {
        1.
    };
    let logical = |bounds: Bounds<Pixels>| Bounds::new(bounds.origin / scale, bounds.size / scale);
    let bounds = logical(screen.bounds);
    let monitors: Vec<_> = screen.monitors.iter().copied().map(logical).collect();
    let work_area = x11_work_area_bounds(bounds, screen.work_area, scale);
    (x11_monitor_work_area(&monitors, work_area, position), scale)
}

fn platform_visible_bounds(
    cx: &App,
    display: &dyn gpui::PlatformDisplay,
    position: Option<gpui::Point<Pixels>>,
) -> Bounds<Pixels> {
    let bounds = display.visible_bounds();
    let _ = (cx, position);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if x11_session(
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
        std::env::var("DISPLAY").ok().as_deref(),
    ) && let Some(area) = x11_work_area(cx, display.id(), position.unwrap_or(bounds.center()))
    {
        return area;
    }
    bounds
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn x11_work_area(
    cx: &App,
    selected_display: DisplayId,
    position: gpui::Point<Pixels>,
) -> Option<Bounds<Pixels>> {
    use x11rb::{
        connection::Connection,
        protocol::{
            randr::ConnectionExt as _,
            xproto::{AtomEnum, ConnectionExt},
        },
    };
    // DISPLAY selects the connection, but its default screen must not select
    // geometry for a window restored on a different GPUI display.
    let (connection, _) = x11rb::connect(None).ok()?;
    let displays = cx.displays();
    let selected_display = u32::try_from(u64::from(selected_display)).ok()?;
    let atom = |name: &[u8]| {
        connection
            .intern_atom(true, name)
            .ok()?
            .reply()
            .ok()
            .map(|reply| reply.atom)
    };
    let desktop_atom = atom(b"_NET_CURRENT_DESKTOP");
    let work_area_atom = atom(b"_NET_WORKAREA");
    let property = |root, atom: Option<u32>| -> Option<Vec<u32>> {
        let reply = connection
            .get_property(false, root, atom?, AtomEnum::CARDINAL, 0, 4096)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect())
    };
    let screens: Vec<_> = connection
        .setup()
        .roots
        .iter()
        .enumerate()
        .map(|(index, screen)| {
            let root = screen.root;
            let area = (|| {
                let desktop = *property(root, desktop_atom)?.first()? as usize;
                let values = property(root, work_area_atom)?;
                let offset = desktop.checked_mul(4)?;
                let area = values.get(offset..offset.checked_add(4)?)?;
                Some([
                    area[0] as i32 as i64,
                    area[1] as i32 as i64,
                    area[2] as i64,
                    area[3] as i64,
                ])
            })();
            // GPUI already resolved its scale policy. Match each physical root to
            // that same screen's logical bounds rather than the default root.
            let scale = displays
                .iter()
                .find(|display| u64::from(display.id()) == index as u64)
                .map(|display| {
                    screen.width_in_pixels as f32 / f32::from(display.bounds().size.width)
                })
                .unwrap_or(1.);
            let monitors = connection
                .randr_get_screen_resources_current(root)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|resources| {
                    resources
                        .crtcs
                        .into_iter()
                        .filter_map(|crtc| {
                            let info = connection
                                .randr_get_crtc_info(crtc, resources.config_timestamp)
                                .ok()?
                                .reply()
                                .ok()?;
                            (info.width > 0 && info.height > 0).then(|| {
                                Bounds::new(
                                    point(px(info.x as f32), px(info.y as f32)),
                                    gpui::size(px(info.width as f32), px(info.height as f32)),
                                )
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            X11Screen {
                root,
                screen_number: index as u32,
                scale,
                bounds: Bounds::new(
                    point(px(0.), px(0.)),
                    gpui::size(
                        px(screen.width_in_pixels as f32),
                        px(screen.height_in_pixels as f32),
                    ),
                ),
                monitors,
                work_area: area,
            }
        })
        .collect();
    screens
        .iter()
        .find(|screen| screen.screen_number == selected_display)?;
    Some(x11_screen_work_area(&screens, selected_display, position).0)
}
