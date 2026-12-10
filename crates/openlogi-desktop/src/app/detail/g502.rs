//! The detail screen of a G502: a narrow icon rail, and pages that keep their
//! controls in a panel on the left beside the mouse itself.

use gpui::{
    Context, InteractiveElement, IntoElement, ObjectFit, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled, StyledImage as _, div, img,
    prelude::FluentBuilder as _, px,
};
use gpui_base::Button as BaseButton;
use gpui_component::{Icon, IconName, h_flex, v_flex};
use openlogi_core::binding::SpyModel;
use openlogi_core::hid::Dpi;

use super::{AppView, DetailTab, detail_tab_icon};
use crate::features::mouse::g502::{photo, stage_rings};
use crate::features::profiles::profile_name;
use crate::state::{AppState, DeviceRecord};
use crate::ui::components::{PanelCard, control_button};
use crate::ui::theme::{self, Typography as _};

const RAIL_W: f32 = 96.;
const PANEL_W: f32 = 440.;
/// One press of a per-app DPI stepper.
const APP_DPI_STEP: i32 = 50;

/// Whether `record` is a G502 with a known button layout.
pub(in crate::app) fn is_g502(record: &DeviceRecord) -> bool {
    SpyModel::for_hidpp_key(&record.model_key).is_some()
}

/// The section rail: an icon above each name, the open one marked in blue.
pub(super) fn rail(
    tabs: &[DetailTab],
    active: DetailTab,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    v_flex()
        .w(px(RAIL_W))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(pal.border)
        .py_3()
        .children(tabs.iter().copied().enumerate().map(|(index, tab)| {
            let selected = tab == active;
            let color = if selected {
                pal.text_primary
            } else {
                pal.text_muted
            };
            BaseButton::new(("g502-rail", index))
                .role(Role::Tab)
                .selected(selected)
                .accessibility_label(tab.label())
                .aria_selected(selected)
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_1p5()
                .py_3()
                .px_1()
                .border_l_2()
                .border_color(if selected {
                    theme::accent()
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .text_color(color)
                .hover(move |item| item.text_color(pal.text_primary))
                .focus_visible(move |item| item.bg(pal.control_hover))
                .child(
                    Icon::empty()
                        .path(detail_tab_icon(tab))
                        .size_5()
                        .flex_none(),
                )
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_caption()
                        .child(tab.label()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_tab = tab;
                    cx.notify();
                }))
        }))
}

/// `panel` on the left, the mouse on the right.
pub(super) fn with_stage(panel: impl IntoElement, cx: &mut Context<AppView>) -> impl IntoElement {
    let pal = theme::palette(cx);
    let photo = AppState::try_read(cx)
        .and_then(AppState::current_record)
        .and_then(|record| record.asset.as_ref())
        .map(|asset| photo(&asset.image_path));
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_stretch()
        .child(
            v_flex()
                .debug_selector(|| "g502-panel".into())
                .w(px(PANEL_W))
                .flex_shrink_0()
                .h_full()
                .min_h_0()
                .border_r_1()
                .border_color(pal.border)
                .bg(pal.page)
                .child(panel),
        )
        .child(
            div()
                .debug_selector(|| "g502-stage".into())
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .p_8()
                .child(stage_rings(cx))
                .children(photo.map(|photo| img(photo).size_full().object_fit(ObjectFit::Contain))),
        )
}

/// The current DPI, for the header.
pub(super) fn dpi_pill(cx: &Context<AppView>) -> Option<gpui::Div> {
    let pal = theme::palette(cx);
    let dpi = AppState::try_read(cx)?.dpi();
    Some(
        div()
            .px_3()
            .py_1()
            .rounded_full()
            .border_1()
            .border_color(pal.border)
            .bg(pal.control)
            .text_caption()
            .child(format!("{dpi} DPI")),
    )
}

/// The DPI of each application profile.
pub(super) fn app_dpi_card(cx: &Context<AppView>) -> Option<gpui::Div> {
    let pal = theme::palette(cx);
    let state = AppState::try_read(cx)?;
    if !state.current_record().is_some_and(is_g502) {
        return None;
    }
    let current = state.dpi();
    let rows: Vec<_> = state
        .app_profiles()
        .map(|(app, _)| {
            (
                app.to_string(),
                profile_name(state, app),
                state.app_dpi(app),
            )
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    let body = v_flex()
        .gap_3()
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("pointer.app_dpi_description")),
        )
        .children(rows.into_iter().map(|(app, name, dpi)| {
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w_0().truncate().text_body().child(name))
                .map(|row| match dpi {
                    Some(dpi) => row
                        .child(stepper(&app, "minus", "−", step(dpi, -APP_DPI_STEP)))
                        .child(
                            div()
                                .w(px(52.))
                                .text_center()
                                .text_body()
                                .child(dpi.to_string()),
                        )
                        .child(stepper(&app, "plus", "+", step(dpi, APP_DPI_STEP)))
                        .child(
                            control_button(SharedString::from(format!("app-dpi-clear-{app}")))
                                .icon(IconName::Close)
                                .tooltip(tr!("common.remove"))
                                .on_click({
                                    let app = app.clone();
                                    move |_, _, cx| {
                                        AppState::apply(cx, |state| {
                                            state.commit_app_dpi(&app, None)
                                        });
                                    }
                                }),
                        ),
                    None => row.child(
                        control_button(SharedString::from(format!("app-dpi-set-{app}")))
                            .label(tr!("pointer.app_dpi_set"))
                            .on_click(move |_, _, cx| {
                                AppState::apply(cx, |state| {
                                    state.commit_app_dpi(&app, Some(current))
                                });
                            }),
                    ),
                })
        }));
    Some(div().w_full().child(PanelCard::new(
        tr!("pointer.app_dpi"),
        Icon::empty().path("action-icons/gauge.svg"),
        body.into_any_element(),
    )))
}

fn step(dpi: Dpi, by: i32) -> Option<Dpi> {
    u32::from(dpi)
        .checked_add_signed(by)
        .filter(|value| *value > 0)
        .and_then(|value| Dpi::try_from(value).ok())
}

fn stepper(
    app: &str,
    id: &'static str,
    label: &'static str,
    target: Option<Dpi>,
) -> impl IntoElement {
    let app = app.to_string();
    control_button(SharedString::from(format!("app-dpi-{id}-{app}")))
        .label(label)
        .on_click(move |_, _, cx| {
            let Some(dpi) = target else { return };
            AppState::apply(cx, |state| {
                let dpi = state.normalize_active_dpi(dpi);
                state.commit_app_dpi(&app, Some(dpi))
            });
        })
}
