#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use tracing::Instrument;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let Some(case) = std::env::var_os("MANAGED_CONFIG_TOUR") else {
        return;
    };
    let case = match case.to_str() {
        Some("locked") => "locked",
        Some("invalid") => "invalid",
        Some("updates") => "updates",
        _ => {
            tracing::warn!("unknown managed configuration tour case");
            log::warn!("unknown managed configuration tour case");
            return;
        }
    };
    let _group = tracing::info_span!("managed-config-tour-init", case).entered();
    ext.register(cx, "managed_config_tour.card", &[], move |_, _, _, cx| {
        let card = cx.new(|_| Card { case, status: None });
        cx.new(|_| CardScroll::new(card).with_title(|_| "Managed configuration".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "managed_config_tour.card");
    ext.place_root(cx, "managed-config-tour-card", "managed_config_tour.card");
    tracing::debug!("placed tour card");
}

struct Card {
    case: &'static str,
    status: Option<&'static str>,
}
impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let report = yard_settings::policy_report(cx);
        let status = match self.case {
            "locked" => yard_settings::described_sections(cx)
                .into_iter()
                .filter(|s| matches!(s.key, "theme" | "network"))
                .map(|s| {
                    let field = if s.key == "theme" { "mode" } else { "proxy" };
                    let managed = if yard_settings::is_managed(cx, s.key, field) {
                        " (Managed by your organization)"
                    } else {
                        ""
                    };
                    format!(
                        "{}: {}{managed}",
                        s.key,
                        s.value[field].as_str().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("; "),
            "invalid" => format!(
                "Refused: {}. Unknown names: {}. Applied: {}.",
                report.refused.join(", "),
                report.unknown,
                report.accepted.join(", ")
            ),
            _ => {
                let off = yard_settings::is_managed(cx, "updates", "automatic")
                    && !yard_settings::get::<yard_update::UpdateSettings>(cx).automatic;
                if off {
                    "Automatic updates off by policy; updater did not start."
                } else {
                    "Automatic updates are not disabled by policy."
                }
                .into()
            }
        };
        let mut group = v_flex()
            .debug_selector(|| "managed-config-tour-group-0".into())
            .gap(Space::S8.rems(cx))
            .child(
                SectionHeader::new("Startup policies")
                    .debug_selector("managed-config-tour-group-0-heading"),
            );
        if self.case == "locked" {
            let view = cx.weak_entity();
            group = group.child(
                ActionRow::new()
                    .child(
                        div()
                            .debug_selector(|| "managed-config-tour-open-settings".into())
                            .child(CardScroll::focus_target(
                                Button::new("managed-config-tour-open-settings", "Open settings")
                                    .on_click(|window, cx| {
                                        window.dispatch_action(Box::new(settings_editor::Open), cx)
                                    }),
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "managed-config-tour-try-change".into())
                            .child(CardScroll::focus_target(
                                Button::new("managed-config-tour-try-change", "Change theme mode")
                                    .on_click(move |_, cx| {
                                        let span =
                                            tracing::info_span!("managed-config-tour-change");
                                        let _group = span.enter();
                                        let outcome = yard_settings::write_value(
                                            cx,
                                            "theme",
                                            "mode",
                                            serde_json::json!("light"),
                                        );
                                        let view = view.clone();
                                        drop(_group);
                                        cx.spawn(async move |cx| {
                                            async move {
                                                let outcome = outcome.await;
                                                let _ = view.update(cx, |card, cx| {
                                                    card.status = Some(match outcome {
                                                        yard_settings::WriteOutcome::Refused(
                                                            yard_settings::WriteRefusal::Managed,
                                                        ) => {
                                                            tracing::info!(
                                                                reason = "managed",
                                                                "change refused"
                                                            );
                                                            "Managed by your organization"
                                                        }
                                                        _ => "Change was not refused by policy",
                                                    });
                                                    cx.notify();
                                                });
                                            }
                                            .instrument(span)
                                            .await
                                        })
                                        .detach();
                                    }),
                            )),
                    ),
            );
        }
        TourCard::new()
            .debug_selector(|| "managed-config-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "managed-config-tour-title".into())
                    .child(Headline::new("Managed configuration").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                group.child(
                    div()
                        .debug_selector(|| "managed-config-tour-group-0-status".into())
                        .child(StatusLine::new(match self.status {
                            Some(message) => format!("{status}. {message}"),
                            None => status,
                        })),
                ),
            ))
    }
}
