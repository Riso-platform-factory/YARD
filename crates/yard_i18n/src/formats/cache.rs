use super::{
    DateLength, FormatterKind, RelativeUnit, TimeLength,
    calendar::{
        DateFieldPart, FullFormatter, MonthYearFormatter, WeekInfo, WeekdayFormatter, WeekdayLength,
    },
    civil::{DateFormatter, DateTimeFormatter, TimeFormatter},
    clock::ClockPattern,
    relative::RelativeFormatter,
};
use gpui::{App, Global, SharedString};
use icu_decimal::DecimalFormatter;
use icu_list::ListFormatter;
use icu_locale_core::Locale;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, hash_map::Entry},
    hash::Hash,
    sync::{LazyLock, Mutex},
};

const ENGLISH: &str = "en";

type Entries<K, F> = HashMap<K, Option<F>>;
type UncachedWarnings = LazyLock<Mutex<HashSet<(String, FormatterKind)>>>;

static BEFORE_INIT_WARNINGS: UncachedWarnings = LazyLock::new(Mutex::default);
static EXPLICIT_LOCALE_WARNINGS: UncachedWarnings = LazyLock::new(Mutex::default);

#[derive(Default)]
pub(super) struct Formatters {
    pub number: Entries<(), DecimalFormatter>,
    pub week: Entries<(), WeekInfo>,
    pub weekdays: Entries<WeekdayLength, WeekdayFormatter>,
    pub compact_weekdays: Entries<(), [SharedString; 7]>,
    pub date_parts: Entries<(), Vec<DateFieldPart>>,
    pub digits: Entries<(), [char; 10]>,
    pub month_years: Entries<(), MonthYearFormatter>,
    pub full_dates: Entries<(), FullFormatter>,
    pub dates: Entries<DateLength, DateFormatter>,
    pub clock_pattern: Entries<(), ClockPattern>,
    pub day_periods: Entries<(), [SharedString; 2]>,
    pub times: Entries<TimeLength, TimeFormatter>,
    pub date_times: Entries<DateLength, DateTimeFormatter>,
    pub relatives: Entries<(RelativeUnit, bool), RelativeFormatter>,
    pub list: Entries<(), ListFormatter>,
}

#[derive(Default)]
struct CacheState {
    language: SharedString,
    formatters: Formatters,
    warned: HashSet<(SharedString, FormatterKind)>,
    hooks: seam::Hooks,
}

#[derive(Default)]
struct FormatterCache(RefCell<CacheState>);

impl Global for FormatterCache {}

impl CacheState {
    fn set_language(&mut self, language: &str) {
        if self.language != language {
            self.language = language.into();
            self.formatters = Formatters::default();
        }
    }
}

pub(super) fn init(cx: &mut App) {
    if !cx.has_global::<FormatterCache>() {
        cx.default_global::<FormatterCache>();
        crate::on_locale_change(cx, |cx| {
            cx.global::<FormatterCache>()
                .0
                .borrow_mut()
                .set_language(crate::locale(cx).as_str());
        });
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use seam::{formatter_build_count_for_tests, set_formatter_provider_failure_for_tests};

#[cfg(any(test, feature = "test-support"))]
mod seam {
    use super::{App, FormatterCache, FormatterKind, Formatters, init};

    type ProviderFailure = Box<dyn Fn(&str, FormatterKind) -> bool>;

    #[derive(Default)]
    pub(super) struct Hooks {
        provider_failure: Option<ProviderFailure>,
        builds: usize,
    }

    impl Hooks {
        pub fn built(&mut self) {
            self.builds += 1;
        }
    }

    pub(super) fn refuses(hooks: Option<&Hooks>, candidate: &str, kind: FormatterKind) -> bool {
        hooks
            .and_then(|hooks| hooks.provider_failure.as_ref())
            .is_some_and(|fail| fail(candidate, kind))
    }

    /// Returns the cumulative number of formatter cache misses for this app.
    pub fn formatter_build_count_for_tests(cx: &App) -> usize {
        cx.try_global::<FormatterCache>()
            .map_or(0, |cache| cache.0.borrow().hooks.builds)
    }

    /// Forces individual formatter construction attempts to fail in this app.
    pub fn set_formatter_provider_failure_for_tests(
        cx: &mut App,
        failure: Option<ProviderFailure>,
    ) {
        init(cx);
        let mut cache = cx.global::<FormatterCache>().0.borrow_mut();
        cache.hooks.provider_failure = failure;
        cache.formatters = Formatters::default();
        cache.warned.clear();
    }
}

#[cfg(not(any(test, feature = "test-support")))]
mod seam {
    use super::FormatterKind;

    #[derive(Default)]
    pub(super) struct Hooks;

    impl Hooks {
        pub fn built(&mut self) {}
    }

    pub(super) fn refuses(_: Option<&Hooks>, _: &str, _: FormatterKind) -> bool {
        false
    }
}

pub(super) enum Language<'a> {
    App(&'a App),
    Explicit(&'a str),
}

impl Language<'_> {
    pub fn render<K: Eq + Hash, F, T>(
        self,
        kind: FormatterKind,
        (style, key): (&'static str, K),
        entries: impl FnOnce(&mut Formatters) -> &mut Entries<K, F>,
        build: impl Fn(&Locale) -> Option<F>,
        format: impl FnOnce(Option<&F>) -> T,
    ) -> T {
        let active;
        let (tag, cache, uncached_warnings) = match self {
            Self::App(cx) => {
                active = crate::locale(cx);
                (
                    active.as_str(),
                    cx.try_global::<FormatterCache>(),
                    &BEFORE_INIT_WARNINGS,
                )
            }
            Self::Explicit(tag) => (tag, None, &EXPLICIT_LOCALE_WARNINGS),
        };
        let (output, hit) = if let Some(cache) = cache {
            let mut state = cache.0.borrow_mut();
            state.set_language(tag);
            let state = &mut *state;
            let (formatter, hit) = match entries(&mut state.formatters).entry(key) {
                Entry::Occupied(entry) => (entry.into_mut(), true),
                Entry::Vacant(entry) => {
                    state.hooks.built();
                    let formatter = initialize(tag, kind, style, Some(&state.hooks), build, |_| {
                        state.warned.insert((state.language.clone(), kind))
                    });
                    (entry.insert(formatter), false)
                }
            };
            (format(formatter.as_ref()), hit)
        } else {
            let formatter = initialize(tag, kind, style, None, build, |canonical_tag| {
                uncached_warnings
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert((canonical_tag.to_owned(), kind))
            });
            (format(formatter.as_ref()), false)
        };
        tracing::trace!(kind = kind.as_str(), hit, "formatted");
        output
    }
}

fn initialize<F>(
    tag: &str,
    kind: FormatterKind,
    style: &'static str,
    hooks: Option<&seam::Hooks>,
    build: impl Fn(&Locale) -> Option<F>,
    first_warning: impl FnOnce(&str) -> bool,
) -> Option<F> {
    let _group =
        tracing::info_span!("locale-formatter-init", kind = kind.as_str(), style).entered();
    let tag = tag
        .parse::<Locale>()
        .map_or_else(|_| ENGLISH.to_owned(), |locale| locale.to_string());
    let formatter = build_with_fallback(&tag, kind, hooks, build);
    if formatter.is_none() {
        tracing::debug!("using plain format");
        if first_warning(&tag) {
            log::warn!(
                "locale formatter unavailable for {}; using plain format",
                kind.as_str()
            );
        }
    }
    formatter
}

fn build_with_fallback<F>(
    tag: &str,
    kind: FormatterKind,
    hooks: Option<&seam::Hooks>,
    build: impl Fn(&Locale) -> Option<F>,
) -> Option<F> {
    let parents = std::iter::successors(Some(tag), |tag| {
        tag.rsplit_once('-').map(|(parent, _)| parent)
    });
    // Try English once, after the entire parent chain.
    let parents = parents.take_while(|&candidate| candidate != ENGLISH);
    for candidate in parents.chain(std::iter::once(ENGLISH)) {
        let Ok(locale) = candidate.parse() else {
            continue;
        };
        if !seam::refuses(hooks, candidate, kind)
            && let Some(formatter) = build(&locale)
        {
            tracing::debug!(provider = "compiled", fallback = candidate != tag, "built");
            return Some(formatter);
        }
        tracing::debug!(provider = "compiled", "formatter data unavailable");
    }
    None
}
