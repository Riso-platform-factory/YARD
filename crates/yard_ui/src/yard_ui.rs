//! The UI boundary, theme colors, and fonts.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

pub mod forced_colors;
pub use forced_colors::init;
#[cfg(feature = "test-support")]
pub use forced_colors::set_system_forced_colors_for_test;

mod a11y_preferences;
mod a11y_producer;
pub use a11y_producer::produce as production_a11y_element;
mod action_names;
pub use action_names::{action_label, hide_action, is_action_hidden};
mod axis;
mod button;
mod card;
mod checkbox;
mod client_decorations;
mod colors;
mod control_shell;
mod custom_control;
mod data_table;
mod date_pickers;
mod divider;
pub mod drag_drop;
mod dropdown;
pub mod feedback;
mod file_dialog;
pub use file_dialog::FileDialogError;
mod icon;
mod icon_registry;
pub mod image;
mod key_hint;
mod list;
mod markdown;
mod menu;
mod modal;
mod modal_layer;
mod modal_surface;
mod number_field;
mod picker;
mod popover;
pub mod print_layout;
mod radio_group;
mod rich_text;
mod row_selection;
mod scroll;
mod slider;
mod spellcheck;
mod stack;
mod status_bar;
mod switch;
mod tabs;
mod text;
mod text_area;
mod text_field;
pub mod text_input;
mod text_menu;
mod theme_catalog;
mod theme_description;
mod theme_list;
mod theme_setting;
mod theming;
mod title_bar;
mod toast_layer;
mod toggle_button_group;
mod toolbar;
mod tooltip;
mod tree_view;
mod type_ahead;
mod user_themes;
mod virtual_list;
mod window_controls;
#[cfg(feature = "test-support")]
pub use a11y_preferences::{
    A11yPreferences, restore_system_a11y_preferences_after_test,
    set_system_a11y_preferences_for_test, set_system_a11y_preferences_pending_for_test,
    set_system_a11y_read_error_for_test,
};
pub use a11y_preferences::{reduced_motion, register_accessibility_setting, text_scale};
pub use axis::*;
pub use button::*;
pub use card::*;
pub use checkbox::*;
pub use client_decorations::*;
pub use colors::{
    Color, ColorDefinition, ColorNamespaceStatus, ColorOwner, accent_color, claim_color_namespace,
    close_color_namespace_claims, color, color_namespace_status, forced_colors_active,
    high_contrast, register_colors, register_window_bar_colors, set_high_contrast,
};
pub use custom_control::CustomControl;
pub use data_table::*;
pub use date_pickers::{
    DateConstraints, DatePicker, DateRange, DateRangePicker, TimeConstraints, TimePicker,
};
pub use divider::*;
pub use dropdown::Dropdown;
pub use icon::*;
pub use icon_registry::{
    IconError, IconId, ProductIconTheme, icon_id, register_owned_icon,
    register_owned_product_icon_theme,
};
pub use image::{Avatar, AvatarSize, Image, ImageSource};
pub use key_hint::*;
pub use list::*;
pub use markdown::Markdown;
pub use menu::*;
pub use modal::*;
pub use modal_layer::{
    ModalHideReason, ModalLayer, ModalView, OverlayCloseReason, close_window_overlay,
    may_restore_overlay_focus, render_menu_overlay, window_overlay_origin,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use modal_layer::{OverlayFrame, WindowOverlay, set_window_overlay};
pub use modal_surface::*;
pub use number_field::*;
pub use picker::*;
pub use popover::*;
pub use radio_group::*;
pub use rich_text::{
    RichText, RichTextLayout, RichTextLink, SelectableRichText, Span, set_link_opener,
};
pub use scroll::*;
pub use slider::*;
use spellcheck::editor as editor_spellcheck;
pub use spellcheck::*;
pub use stack::*;
pub use status_bar::*;
pub use switch::Switch;
pub use tabs::*;
pub use text::*;
pub use text_area::*;
pub use text_field::*;
pub use text_input::{
    CompletionItem, CompletionProvider, CompletionQuery, CompletionResult, StaticCompletions,
    TextInput, TextInputEvent, bind_number_field_keys, bind_text_input_keys,
};
pub use text_menu::register_text_menu_provider;
#[cfg(feature = "test-support")]
pub use theme_catalog::load_bundled_vscode_for_test;
pub use theme_catalog::{ThemeAsset, register_theme_asset};
pub use theme_description::{ThemeSuggestionsChanged, describe_theme_settings};
pub use theme_list::*;
pub use theme_setting::*;
pub use theming::rich_text_keys::bind_rich_text_keys;
pub use theming::*;
pub use title_bar::*;
pub use toast_layer::*;
pub use toggle_button_group::ToggleButtonGroup;
#[cfg(feature = "test-support")]
pub use toggle_button_group::debug_render_toggle_option_with_root;
pub use toolbar::Toolbar;
pub use tooltip::*;
pub use tree_view::*;
pub use user_themes::*;
pub use virtual_list::*;
pub use window_controls::*;
