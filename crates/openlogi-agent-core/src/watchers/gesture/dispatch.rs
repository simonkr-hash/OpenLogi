//! Resolve captured HID++ inputs against the active per-device plan.

mod wheel;

use std::collections::HashMap;
use std::num::NonZeroU8;
use std::sync::Arc;
use std::time::Instant;

use openlogi_core::binding::{Action, Binding, ButtonId, HeldWheel, default_binding};
use openlogi_core::config::ThumbwheelSensitivity;
use openlogi_core::scroll::ScrollDelta;
use openlogi_hid::thumbwheel::WheelResolution;
use openlogi_hid::{CapturedInput, DeviceRoute};
use tokio::task::JoinHandle;
use tracing::debug;

use self::wheel::{ScrollScale, WheelAccumulators, WheelOutput, WheelRotation};
use super::GestureOutputs;
use crate::capture_plan::DispatchPlan;
use crate::hardware::{SpyNativeDpi, SpyShiftHold};
use crate::runtime::hook::SharedHookMaps;
use crate::runtime::{HidppSessionId, PressToken};

/// Effective thumb-wheel configuration whose continuity is tied to one
/// dispatch plan. A binding or sensitivity update clears accumulated state
/// without cycling an unchanged HID++ diversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WheelConfiguration {
    up: Action,
    down: Action,
    sensitivity: ThumbwheelSensitivity,
}

impl WheelConfiguration {
    /// Resolve both directional bindings and their shared sensitivity.
    pub(super) fn for_plan(plan: &DispatchPlan) -> Self {
        let action = |button| {
            plan.bindings
                .get(&button)
                .map_or_else(|| default_binding(button), Binding::click_action)
        };
        Self {
            up: action(ButtonId::ThumbwheelScrollUp),
            down: action(ButtonId::ThumbwheelScrollDown),
            sensitivity: plan.thumbwheel_sensitivity,
        }
    }

    fn action(&self, rotation: WheelRotation) -> &Action {
        match rotation.button() {
            ButtonId::ThumbwheelScrollUp => &self.up,
            ButtonId::ThumbwheelScrollDown => &self.down,
            _ => unreachable!("wheel rotations only map to thumb-wheel directions"),
        }
    }
}

/// Correlates what happens during a held press — a completed HID++ gesture,
/// or wheel movement under a wheel-hold button — with the exact physical
/// press token admitted by the shared button runtime. The runtime remains the
/// sole authority on whether the token is still active.
#[derive(Default)]
struct HeldPresses {
    tokens: HashMap<(HidppSessionId, ButtonId), PressToken>,
}

impl HeldPresses {
    fn start(&mut self, session: &HidppSessionId, button: ButtonId, press: PressToken) {
        self.tokens.insert((session.clone(), button), press);
    }

    fn get(&self, session: &HidppSessionId, button: ButtonId) -> Option<&PressToken> {
        self.tokens.get(&(session.clone(), button))
    }

    fn end(&mut self, session: &HidppSessionId, button: ButtonId) {
        self.tokens.remove(&(session.clone(), button));
    }

    fn cancel_session(&mut self, session: &HidppSessionId) {
        self.tokens.retain(|(candidate, _), _| candidate != session);
    }
}

/// Wheel state scoped to exact capture-session incarnations. Keying by session
/// rather than device prevents a replacement epoch from inheriting progress or
/// having its state removed by a stale completion from the previous epoch.
#[derive(Default)]
struct SessionWheels(HashMap<HidppSessionId, WheelAccumulators>);

impl SessionWheels {
    fn for_session(&mut self, session: &HidppSessionId) -> &mut WheelAccumulators {
        self.0.entry(session.clone()).or_default()
    }

    fn cancel_session(&mut self, session: &HidppSessionId) {
        self.0.remove(session);
    }
}

/// In-flight software DPI writes for unbound spy buttons. Finished handles are
/// dropped on the next track so a long-lived capture session cannot grow the
/// vector without bound; cancel still awaits whatever is still running.
#[derive(Default)]
struct SpyOps(HashMap<HidppSessionId, Vec<JoinHandle<()>>>);

impl SpyOps {
    fn track(&mut self, session: &HidppSessionId, handle: JoinHandle<()>) {
        let ops = self.0.entry(session.clone()).or_default();
        ops.retain(|handle| !handle.is_finished());
        ops.push(handle);
    }

    async fn cancel_session(&mut self, session: &HidppSessionId) {
        if let Some(ops) = self.0.remove(session) {
            for handle in ops {
                let _ = handle.await;
            }
        }
    }
}

/// Input routing plus the per-session state retained between
/// captured events. Capture-session lifecycle remains owned by the parent.
pub(super) struct InputDispatcher {
    hook_maps: SharedHookMaps,
    outputs: GestureOutputs,
    wheels: SessionWheels,
    held_presses: HeldPresses,
    /// DPI to restore when an unbound DPI-shift key is released.
    spy_shift: Arc<tokio::sync::Mutex<HashMap<HidppSessionId, SpyShiftHold>>>,
    /// In-flight software DPI writes for unbound spy buttons. Cancel awaits
    /// these before restoring so shutdown cannot drop a ShiftDown or ShiftUp.
    spy_ops: SpyOps,
}

impl InputDispatcher {
    /// Build a dispatcher for session-owned capture-plan snapshots.
    pub(super) fn new(outputs: GestureOutputs) -> Self {
        Self {
            hook_maps: outputs.hook_maps.clone(),
            outputs,
            wheels: SessionWheels::default(),
            held_presses: HeldPresses::default(),
            spy_shift: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            spy_ops: SpyOps::default(),
        }
    }

    /// Publish a hardware polarity observation into the OS-hook snapshot.
    fn record_thumbwheel_direction(&self, key: &str, input: CapturedInput) -> bool {
        let CapturedInput::ThumbwheelDirection {
            positive_is_forward,
        } = input
        else {
            return false;
        };
        if let Ok(mut maps) = self.hook_maps.write() {
            maps.thumbwheel_positive_is_forward
                .insert(key.to_owned(), positive_is_forward);
        }
        true
    }

    /// Whether `session` still holds an admitted gesture press for `button`.
    #[cfg(test)]
    pub(super) fn holds_gesture_press(&self, session: &HidppSessionId, button: ButtonId) -> bool {
        self.held_presses.get(session, button).is_some()
    }

    /// Cancel every input lifecycle retained for one capture session.
    ///
    /// Awaits in-flight software DPI writes and any saved DPI-shift restore
    /// before returning, so teardown and a replacement session cannot race it.
    pub(super) async fn cancel_session(&mut self, session: &HidppSessionId) {
        self.outputs.cancel_session(session);
        self.wheels.cancel_session(session);
        self.held_presses.cancel_session(session);
        self.spy_ops.cancel_session(session).await;
        self.outputs
            .actions
            .restore_spy_shift(session.clone(), Arc::clone(&self.spy_shift))
            .await;
    }

    fn spawn_spy_native_dpi(
        &mut self,
        session: &HidppSessionId,
        route: DeviceRoute,
        kind: SpyNativeDpi,
    ) {
        let handle = self.outputs.actions.spawn_spy_native_dpi(
            session.clone(),
            route,
            kind,
            Arc::clone(&self.spy_shift),
        );
        self.spy_ops.track(session, handle);
    }

    /// Route one captured input from `session` to its bound action or
    /// re-synthesised scroll output.
    pub(super) fn dispatch(
        &mut self,
        session: &HidppSessionId,
        plan: &DispatchPlan,
        route: &DeviceRoute,
        input: CapturedInput,
    ) {
        let key = session.device_key();
        if self.record_thumbwheel_direction(key, input) {
            return;
        }
        if input == CapturedInput::LeftOnboardProfile {
            debug!(
                key,
                "device left its onboard profile — re-applying its settings"
            );
            self.outputs.reconfigure.request();
            return;
        }
        match input {
            CapturedInput::Gesture(button, direction) => {
                let Some(press) = self.held_presses.get(session, button) else {
                    debug!(key, %button, ?direction, "gesture from a canceled button lifecycle — ignored");
                    return;
                };
                if let Some(action) = plan
                    .gesture_bindings
                    .get(&button)
                    .or_else(|| plan.side_gesture_bindings.get(&button))
                    .and_then(|map| map.get(&direction))
                {
                    debug!(key, %button, ?direction, action = %action.label(), "gesture → action");
                    if !self
                        .outputs
                        .actions
                        .try_dispatch_while_pressed(press, action)
                    {
                        debug!(key, %button, ?direction, "gesture press no longer active — ignored");
                    }
                } else {
                    debug!(key, %button, ?direction, "gesture with no binding — ignored");
                }
            }
            CapturedInput::ButtonDown(button) => {
                self.dispatch_button_down(session, plan, route, key, button);
            }
            CapturedInput::ButtonUp(button) => {
                self.dispatch_button_up(session, plan, route, button);
            }
            CapturedInput::ButtonPulse(button) => {
                let binding = plan.bindings.get(&button);
                if let Some(binding) = binding {
                    debug!(key, ?button, action = %binding.click_action().label(), "HID++ button pulse → binding");
                } else {
                    debug!(key, ?button, "HID++ button pulse with no binding — ignored");
                }
                self.outputs.actions.dispatch_hidpp_button_pulse(
                    session,
                    button,
                    binding,
                    plan.pointer_target,
                );
            }
            CapturedInput::Scroll {
                increments,
                resolution,
            } => self.dispatch_wheel(session, plan, increments, resolution),
            CapturedInput::HeldWheel {
                button,
                delta,
                per_notch,
            } => self.dispatch_held_wheel(session, plan, button, delta, per_notch),
            CapturedInput::MainWheel { delta, per_notch } => self.outputs.post_main_wheel_scroll(
                session,
                main_wheel_scroll(
                    delta,
                    per_notch,
                    plan.invert_wheel,
                    openlogi_inject::natural_scrolling(),
                ),
            ),
            CapturedInput::ThumbwheelDirection { .. } => {
                unreachable!("thumb-wheel direction reports return before dispatch")
            }
            CapturedInput::LeftOnboardProfile => {
                unreachable!("onboard-profile reports return before dispatch")
            }
        }
    }

    fn dispatch_button_down(
        &mut self,
        session: &HidppSessionId,
        plan: &DispatchPlan,
        route: &DeviceRoute,
        key: &str,
        button: ButtonId,
    ) {
        // A raw-XY gesture source owns its click/swipe map; its physical
        // lifecycle is still tracked, but it must not also fire the
        // single-action projection on down.
        let shifted = plan
            .gshift_bindings
            .get(&button)
            .filter(|_| self.outputs.actions.gshift_held());
        let is_gesture = shifted.is_none()
            && (plan.gesture_bindings.contains_key(&button)
                || plan.side_gesture_bindings.contains_key(&button));
        let binding =
            shifted.or_else(|| (!is_gesture).then(|| plan.bindings.get(&button)).flatten());
        let tracks_hold = is_gesture || binding.is_some_and(Binding::is_wheel_hold);
        if binding.is_some_and(Binding::has_configured_action) || is_gesture {
            if let Some(binding) = binding {
                debug!(key, ?button, action = %binding.click_action().label(), "HID++ button → binding");
            }
            let press = self.outputs.actions.try_hidpp_button_down(
                session,
                button,
                binding,
                plan.pointer_target,
            );
            if tracks_hold {
                if let Some(press) = press {
                    self.held_presses.start(session, button, press);
                } else {
                    self.held_presses.end(session, button);
                }
            }
        } else if shifted.is_none()
            && let Some(kind) = spy_native_kind(button, true)
        {
            // Host mode suppressed the firmware mapping, so an unbound DPI
            // key would be dead without this.
            debug!(key, ?button, "unbound spy button → software DPI");
            self.spawn_spy_native_dpi(session, route.clone(), kind);
        } else {
            debug!(key, ?button, "HID++ button with no binding — ignored");
        }
    }

    fn dispatch_button_up(
        &mut self,
        session: &HidppSessionId,
        plan: &DispatchPlan,
        route: &DeviceRoute,
        button: ButtonId,
    ) {
        self.outputs.actions.try_hidpp_button_up(session, button);
        self.held_presses.end(session, button);
        if !plan
            .bindings
            .get(&button)
            .is_some_and(Binding::has_configured_action)
            && let Some(kind) = spy_native_kind(button, false)
        {
            self.spawn_spy_native_dpi(session, route.clone(), kind);
        }
    }

    /// Main-wheel movement under a held wheel-hold button: scroll in its
    /// place. The press learns of the movement first, so its click is
    /// suppressed even when the scroll cannot be posted.
    fn dispatch_held_wheel(
        &mut self,
        session: &HidppSessionId,
        plan: &DispatchPlan,
        button: ButtonId,
        delta: i16,
        per_notch: NonZeroU8,
    ) {
        let key = session.device_key();
        let Some(press) = self.held_presses.get(session, button) else {
            debug!(key, %button, delta, "held wheel from a canceled button lifecycle — ignored");
            return;
        };
        if !self.outputs.actions.try_wheel_while_pressed(press) {
            debug!(key, %button, delta, "held wheel after the press ended — ignored");
            return;
        }
        let Some(Binding::WheelHold(binding)) = plan.bindings.get(&button) else {
            debug!(key, %button, "held wheel without a wheel-hold binding — ignored");
            return;
        };
        match binding.wheel() {
            HeldWheel::HorizontalScroll => self.outputs.post_scroll(
                session,
                held_wheel_scroll(delta, per_notch, plan.invert_wheel),
            ),
        }
    }

    fn dispatch_wheel(
        &mut self,
        session: &HidppSessionId,
        plan: &DispatchPlan,
        increments: i16,
        resolution: WheelResolution,
    ) {
        let Some(rotation) = WheelRotation::from_increments(increments) else {
            return;
        };
        let key = session.device_key();
        let button = rotation.button();
        let configuration = WheelConfiguration::for_plan(plan);
        let action = configuration.action(rotation);
        let wheels = self.wheels.for_session(session);
        match wheels.advance(
            rotation,
            action,
            ScrollScale::new(resolution, configuration.sensitivity),
            Instant::now(),
        ) {
            WheelOutput::Idle => {}
            WheelOutput::Scroll(delta) => {
                debug!(key, ?button, action = %action.label(), ?delta, "thumb wheel → scroll");
                self.outputs.post_scroll(session, delta);
            }
            WheelOutput::FireAction(repeats) => {
                debug!(key, ?button, action = %action.label(), repeats, "thumb wheel → action");
                for _ in 0..repeats {
                    self.outputs.actions.dispatch_pointer_action(
                        action,
                        Some(key),
                        plan.pointer_target,
                    );
                }
            }
        }
    }
}

/// The software DPI change an unbound spy button stands for.
fn spy_native_kind(button: ButtonId, down: bool) -> Option<SpyNativeDpi> {
    match (button, down) {
        (ButtonId::DpiUp, true) => Some(SpyNativeDpi::Step { up: true }),
        (ButtonId::DpiDown, true) => Some(SpyNativeDpi::Step { up: false }),
        (ButtonId::DpiShift, true) => Some(SpyNativeDpi::ShiftDown),
        (ButtonId::DpiShift, false) => Some(SpyNativeDpi::ShiftUp),
        _ => None,
    }
}

/// The horizontal scroll one held-wheel report stands for: away from the
/// user scrolls left and toward the user right, matching the thumb wheel's
/// default bindings, flipped when the device's wheel scrolls inverted (Logi
/// Options+ flips it for natural scrolling the same way).
fn held_wheel_scroll(delta: i16, per_notch: NonZeroU8, inverted: bool) -> ScrollDelta {
    let notches = f64::from(delta) / f64::from(per_notch.get());
    let rightward = if inverted { notches } else { -notches };
    ScrollDelta::wheel_ticks(rightward, 0.0)
}

/// The scroll a diverted main wheel's movement stands for: `delta` units
/// away from the user scroll up by `delta / per_notch` notches, as the wheel
/// does natively. It is reversed for the device's inversion, which the
/// wheel's native invert bit no longer applies while diverted, and for the
/// OS's natural scrolling, which macOS applies to the wheel's own events but
/// not to synthesised ones; both on cancel out.
fn main_wheel_scroll(
    delta: i16,
    per_notch: NonZeroU8,
    inverted: bool,
    natural: bool,
) -> ScrollDelta {
    let notches = f64::from(delta) / f64::from(per_notch.get());
    let upward = if inverted == natural {
        notches
    } else {
        -notches
    };
    ScrollDelta::wheel_ticks(0.0, upward)
}

#[cfg(test)]
mod tests;
