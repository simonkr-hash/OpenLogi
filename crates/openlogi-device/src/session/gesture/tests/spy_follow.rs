//! A running `0x8110` spy following a new button set in place.

use super::spy::ArmedSpy;
use super::*;

const FILTER: u8 = 5;
const PROFILES: u8 = 6;
/// The G502 X PLUS mapping reports eleven slots, `1..=11` when native.
const NATIVE: [u8; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// A G502 X PLUS answering only what a spy session asks: the root, `0x8110`
/// and `0x8100` (found in Onboard mode).
fn g502() -> (ScriptedRawHidChannel, crate::replay::ReplayChannelHandle) {
    ScriptedRawHidChannel::with_dynamic_responder(|request| {
        let mut response = vec![0; 20];
        response[..4].copy_from_slice(&request[..4]);
        response[0] = 0x11;
        match (request[2], request[3] >> 4) {
            // Root: protocol version, then feature lookups.
            (0, 1) => response[4] = 4,
            (0, 0) => {
                response[4] = match u16::from_be_bytes([request[4], request[5]]) {
                    0x8110 => FILTER,
                    0x8100 => PROFILES,
                    _ => 0,
                }
            }
            (FILTER, 0) => response[4] = 11,
            (FILTER, 3) => response[4..15].copy_from_slice(&NATIVE),
            (FILTER, 1 | 2 | 4) | (PROFILES, 1) => {}
            (PROFILES, 2) => response[4] = 1,
            _ => panic!("unexpected spy request: {request:02x?}"),
        }
        Some(response)
    })
}

fn mapping_writes(reports: &[Vec<u8>]) -> Vec<Vec<u8>> {
    reports
        .iter()
        .filter(|report| report[2] == FILTER && report[3] >> 4 == 4)
        .map(|report| report[4..15].to_vec())
        .collect()
}

fn mode_writes(reports: &[Vec<u8>]) -> usize {
    reports
        .iter()
        .filter(|report| report[2] == PROFILES && report[3] >> 4 == 1)
        .count()
}

#[tokio::test]
async fn a_new_spy_set_rewrites_only_the_mapping() {
    let (raw, handle) = g502();
    let channel = scripted_channel(raw).await;
    let device = Device::new(channel.clone(), 0xff).await.unwrap();
    let spec = CaptureSpec {
        spy_buttons: vec![ButtonId::DpiUp, ButtonId::DpiDown],
        spy_model_key: Some(openlogi_core::binding::G502_X_PLUS_CONFIG_KEY.into()),
        ..CaptureSpec::default()
    };
    let mut spy = ArmedSpy::prepare(&device, &channel, 0xff, &spec)
        .await
        .unwrap()
        .expect("the G502 spies");
    spy.apply().await.unwrap();
    let armed = handle.written_reports();
    assert_eq!(mode_writes(&armed), 1, "arming enters Host mode once");

    let game = [
        ButtonId::DpiUp,
        ButtonId::DpiDown,
        ButtonId::Back,
        ButtonId::Forward,
    ];
    spy.retarget(&game).await.unwrap();

    let followed = handle.written_reports()[armed.len()..].to_vec();
    assert_eq!(
        mode_writes(&followed),
        0,
        "following must not leave Host mode: Onboard reloads the profile DPI"
    );
    // Bits 3 (G4), 5 (G5), 9 (DPI up) and 10 (DPI down) silenced.
    assert_eq!(
        mapping_writes(&followed),
        [vec![1, 2, 3, 0, 5, 0, 7, 8, 9, 0, 0]]
    );
    assert_eq!(*spy.buttons().lock(), game);

    // Back to the desktop set: G4/G5 are native again.
    spy.retarget(&game[..2]).await.unwrap();
    let back = handle.written_reports();
    assert_eq!(
        mapping_writes(&back).last().unwrap(),
        &vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0]
    );
    assert_eq!(mode_writes(&back), 1);

    // An unchanged set writes nothing.
    let before = handle.written_reports().len();
    spy.retarget(&game[..2]).await.unwrap();
    assert_eq!(handle.written_reports().len(), before);
}

/// What a capture session on the G502 follows in place: per-app spy and
/// `0x1b04` button sets (it has no `0x1b04`), but nothing that needs a fresh
/// arm.
#[tokio::test]
async fn a_session_follows_per_app_specs_in_place_and_rearms_for_the_rest() {
    let (raw, handle) = g502();
    let channel = scripted_channel(raw).await;
    let device = Device::new(channel.clone(), 0xff).await.unwrap();
    let desktop = CaptureSpec {
        spy_buttons: vec![ButtonId::DpiUp, ButtonId::DpiDown],
        spy_model_key: Some(openlogi_core::binding::G502_X_PLUS_CONFIG_KEY.into()),
        divert_buttons: vec![(0x0052, ButtonId::MiddleClick)],
        ..CaptureSpec::default()
    };
    let mut armed = ArmedControls::default();
    arm_controls_into(&device, &channel, 0xff, &desktop, &mut armed)
        .await
        .unwrap();
    assert!(armed.reprog.is_none(), "the G502 has no 0x1b04");
    let (owner, wanted) = tokio::sync::watch::channel(desktop.clone());
    let mut capture = GestureCapture::new(armed, desktop.clone(), wanted);
    let armed_writes = handle.written_reports().len();

    let game = CaptureSpec {
        spy_buttons: vec![
            ButtonId::DpiUp,
            ButtonId::DpiDown,
            ButtonId::Back,
            ButtonId::Forward,
        ],
        divert_buttons: Vec::new(),
        ..desktop.clone()
    };
    owner.send_replace(game.clone());
    capture.retarget().await.unwrap();
    let followed = handle.written_reports()[armed_writes..].to_vec();
    assert_eq!(mode_writes(&followed), 0);
    assert_eq!(mapping_writes(&followed).len(), 1);

    let thumb = CaptureSpec {
        capture_thumbwheel: true,
        ..game
    };
    owner.send_replace(thumb);
    assert!(
        capture.retarget().await.is_err(),
        "a change the firmware cannot follow ends the session for a fresh arm"
    );
}
