//! The G502 page's own inspector parts: the G-Shift layer switch and the paged
//! action library.

use std::collections::BTreeMap;

use gpui::{
    Entity, InteractiveElement, IntoElement, ParentElement, Role, StatefulInteractiveElement as _,
    Styled, div, prelude::FluentBuilder as _, px, svg,
};
use gpui_base::Button as BaseButton;
use gpui_component::{h_flex, v_flex};
use openlogi_core::binding::{Action, ButtonId, Category};

use crate::features::binding_editor::{PickFn, action_icon_path, editor_section, grouped_catalog};
use crate::features::mouse::view::MouseModelView;
use crate::ui::action::localized_action_label;
use crate::ui::theme::{self, Palette, SelectableStyle as _, Typography as _};

pub(in crate::features::mouse) const G502_PANEL_W: f32 = 372.;

/// What the inspector needs to know about a G502.
#[derive(Clone, Copy)]
pub(in crate::features::mouse) struct G502Panel<'a> {
    /// Whether the G-Shift layer is open.
    pub shifted: bool,
    pub gshift: &'a BTreeMap<ButtonId, Action>,
}

impl G502Panel<'_> {
    /// The switch between the primary and the G-Shift layer.
    pub(in crate::features::mouse) fn layer_tabs(
        self,
        bindings: &BTreeMap<ButtonId, Action>,
        view: &Entity<MouseModelView>,
        pal: Palette,
    ) -> gpui::Div {
        let layer = |id: &'static str, label: gpui::SharedString, shifted: bool| {
            let view = view.clone();
            segment(id, label, self.shifted == shifted, pal).on_click(move |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.gshift_layer = shifted;
                    cx.notify();
                });
            })
        };
        let hint = self.shifted.then(|| {
            if bindings.values().any(|action| *action == Action::GShift) {
                tr!("actions.gshift_hint")
            } else {
                tr!("actions.gshift_missing")
            }
        });
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .border_b_1()
                    .border_color(pal.border)
                    .child(layer("layer-primary", tr!("actions.layer_primary"), false))
                    .child(layer("layer-gshift", tr!("actions.gshift"), true)),
            )
            .children(hint.map(|hint| div().text_caption().text_color(pal.text_muted).child(hint)))
    }
}

/// A page of the action library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::features::mouse) enum LibraryTab {
    #[default]
    Commands,
    Keys,
    Media,
    Apps,
}

impl LibraryTab {
    const ALL: [Self; 4] = [Self::Commands, Self::Keys, Self::Media, Self::Apps];

    fn label(self) -> gpui::SharedString {
        match self {
            Self::Commands => tr!("actions.actions"),
            Self::Keys => tr!("device.keys"),
            Self::Media => tr!(Category::Media.translation_key()),
            Self::Apps => tr!("actions.library_apps"),
        }
    }

    /// The page tabs, with `self` open.
    pub(in crate::features::mouse) fn bar(
        self,
        view: &Entity<MouseModelView>,
        pal: Palette,
    ) -> gpui::Div {
        h_flex()
            .border_b_1()
            .border_color(pal.border)
            .children(Self::ALL.into_iter().map(|tab| {
                let view = view.clone();
                segment(format!("library-{tab:?}"), tab.label(), tab == self, pal).on_click(
                    move |_, _, cx| {
                        view.update(cx, |view, cx| {
                            view.library_tab = tab;
                            cx.notify();
                        });
                    },
                )
            }))
    }

    /// The catalog actions of this page, two to a row.
    pub(in crate::features::mouse) fn grid(
        self,
        current: Option<&Action>,
        on_pick: &PickFn,
        pal: Palette,
    ) -> gpui::Div {
        let mut sections = grouped_catalog();
        sections.retain(|(category, _)| (*category == Category::Media) == (self == Self::Media));
        if self == Self::Commands
            && let Some((_, mouse)) = sections
                .iter_mut()
                .find(|(category, _)| *category == Category::Mouse)
        {
            mouse.push(Action::GShift);
        }
        v_flex()
            .gap_3()
            .children(sections.into_iter().map(|(category, actions)| {
                v_flex()
                    .gap_1()
                    .child(editor_section(tr!(category.translation_key()), pal))
                    .child(
                        div().grid().grid_cols(2).gap_2().children(
                            actions.into_iter().map(|action| {
                                choice(current == Some(&action), action, on_pick, pal)
                            }),
                        ),
                    )
            }))
    }
}

fn segment(
    id: impl Into<gpui::SharedString>,
    label: gpui::SharedString,
    selected: bool,
    pal: Palette,
) -> BaseButton {
    let id = id.into();
    BaseButton::new(id.clone())
        .debug_selector(move || id.to_string())
        .role(Role::Tab)
        .selected(selected)
        .accessibility_label(label.clone())
        .aria_selected(selected)
        .px_2p5()
        .py_2()
        .border_b_2()
        .border_color(if selected {
            theme::accent()
        } else {
            gpui::transparent_black()
        })
        .cursor_pointer()
        .text_body()
        .text_color(if selected {
            pal.text_primary
        } else {
            pal.text_muted
        })
        .hover(move |tab| tab.text_color(pal.text_primary))
        .focus_visible(move |tab| tab.bg(pal.control_hover))
        .child(label)
}

fn choice(selected: bool, action: Action, on_pick: &PickFn, pal: Palette) -> impl IntoElement {
    let label = localized_action_label(&action);
    let icon = action_icon_path(&action);
    let on_pick = on_pick.clone();
    BaseButton::new(gpui::SharedString::from(format!("choice-{action:?}")))
        .debug_selector({
            let action = action.clone();
            move || format!("choice-{action:?}")
        })
        .role(Role::RadioButton)
        .selected(selected)
        .accessibility_label(label.clone())
        .aria_selected(selected)
        .flex()
        .items_center()
        .justify_start()
        .gap_2()
        .min_w_0()
        .h(px(36.))
        .px_2p5()
        .rounded(pal.control_radius)
        .bg(pal.control)
        .selected_border(selected, pal)
        .selected_fill(selected)
        .cursor_pointer()
        .hover(move |choice| {
            choice.bg(if selected {
                theme::accent_tint_hover()
            } else {
                pal.control_hover
            })
        })
        .focus_visible(|choice| choice.border_color(theme::accent()))
        .child(
            svg()
                .path(icon)
                .size_4()
                .flex_none()
                .text_color(pal.text_muted),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_body()
                .when(selected, |label| label.text_color(theme::accent()))
                .child(label),
        )
        .on_click(move |_, window, cx| on_pick(action.clone(), window, cx))
}
