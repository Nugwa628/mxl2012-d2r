//! Median XL 2012 quality-of-life client mod (`median_qol.wasm`): the automap area level line and the voice-line chat limiter.
//!
//! The rules live in [`area_level`] and [`vo_chat`] (pure, native-testable); this file wires them to the Core Wasm host ABI.

pub mod area_level;
pub mod vo_chat;

use std::sync::Mutex;

use d2r_mod_sdk::hud::{self, HOOK_HUD_TICK, HOOK_UI_SUBTITLE, HudTickPayload, UiSubtitlePayload, json};
use d2r_mod_sdk::{HookPhase, JsonCodec, ModApp, export_wasm_mod, host_read_asset, log_info, log_warn};

use crate::area_level::{AreaLevelState, Update};
use crate::vo_chat::Throttle;

const HOOK_WORLD_ENTER: &str = "lifecycle.world_enter";
const HOOK_WORLD_LEAVE: &str = "lifecycle.world_leave";
const LEVELS_PATH: &str = "data/global/excel/levels.txt";

const CB_HUD_TICK: u32 = 1;
const CB_UI_SUBTITLE: u32 = 2;
const CB_WORLD_ENTER: u32 = 3;
const CB_WORLD_LEAVE: u32 = 4;

const INVOKE_CONTINUE: i64 = 0;
const INVOKE_ERROR: i64 = -2;
const CANCEL_BIT: u64 = 0x8000_0000;

struct Qol {
    area: AreaLevelState,
    throttle: Throttle,
    clock: Clock,
    last_error: Option<String>,
}

static STATE: Mutex<Option<Qol>> = Mutex::new(None);

/// Monotonic millisecond clock built from the `hud.tick` frame deltas; it starts at 1 because 0 means "no line yet".
#[derive(Default)]
pub struct Clock {
    seconds: f64,
}

impl Clock {
    const MAX_STEP_SECONDS: f64 = 10.0;

    pub fn advance(&mut self, dt_seconds: f32) {
        let dt = f64::from(dt_seconds);
        if dt.is_finite() && dt > 0.0 {
            self.seconds += dt.min(Self::MAX_STEP_SECONDS);
        }
    }

    pub fn now_ms(&self) -> u64 {
        1 + (self.seconds * 1000.0) as u64
    }
}

fn with_state<R>(f: impl FnOnce(&mut Qol) -> R) -> Option<R> {
    let mut guard = STATE.lock().ok()?;
    guard.as_mut().map(f)
}

fn load_levels(state: &mut Qol) {
    if state.area.has_levels() {
        return;
    }
    match host_read_asset(LEVELS_PATH) {
        Some(bytes) => {
            state.area.set_levels(area_level::parse_levels(&bytes));
            log_info("qol: levels.txt loaded for the area level line");
        }
        None => log_warn("qol: levels.txt is not readable; no area level line"),
    }
}

fn setup(app: &mut ModApp) {
    *STATE.lock().expect("state lock") = Some(Qol {
        area: AreaLevelState::default(),
        throttle: Throttle::default(),
        clock: Clock::default(),
        last_error: None,
    });
    app.register_hook(HOOK_HUD_TICK, HookPhase::After, 0, CB_HUD_TICK);
    app.register_hook(HOOK_UI_SUBTITLE, HookPhase::Before, 0, CB_UI_SUBTITLE);
    app.register_hook(HOOK_WORLD_ENTER, HookPhase::After, 0, CB_WORLD_ENTER);
    app.register_hook(HOOK_WORLD_LEAVE, HookPhase::After, 0, CB_WORLD_LEAVE);
    app.log_info("median-xl-2012-qol initialized");
}

fn teardown(_app: &mut ModApp) {
    let was_shown = with_state(|s| s.area.reset()).unwrap_or(false);
    if was_shown {
        let _ = hud::clear_layer(area_level::LAYER_ID);
    }
    *STATE.lock().expect("state lock") = None;
}

export_wasm_mod!(setup, teardown);

fn apply_update(state: &mut Qol, update: Update) {
    let result = match update {
        Update::Keep => return,
        Update::Set(layer) => hud::set_layer(&layer),
        Update::Clear => hud::clear_layer(area_level::LAYER_ID),
    };
    match result {
        Ok(()) => state.last_error = None,
        Err(err) => {
            state.area.invalidate();
            if state.last_error.as_deref() != Some(err.as_str()) {
                log_warn(&format!("qol: area level layer update failed: {err}"));
                state.last_error = Some(err);
            }
        }
    }
}

fn on_hud_tick(payload: &[u8]) -> i64 {
    let Ok(tick) = HudTickPayload::from_json_bytes(payload) else {
        return INVOKE_ERROR;
    };
    with_state(|state| {
        state.clock.advance(tick.dt_seconds);
        load_levels(state);
        let update = state.area.update(tick.area_id);
        apply_update(state, update);
    });
    INVOKE_CONTINUE
}

fn on_world_enter(payload: &[u8]) -> i64 {
    let parsed = core::str::from_utf8(payload)
        .map_err(|e| e.to_string())
        .and_then(json::parse)
        .and_then(|v| v.field("difficulty")?.to_uint::<u8>());
    let Ok(difficulty) = parsed else {
        return INVOKE_ERROR;
    };
    with_state(|state| state.area.set_difficulty(Some(difficulty)));
    INVOKE_CONTINUE
}

fn on_world_leave() -> i64 {
    with_state(|state| {
        state.area.set_difficulty(None);
        let update = state.area.update(0);
        apply_update(state, update);
    });
    INVOKE_CONTINUE
}

fn on_ui_subtitle(payload: &[u8]) -> i64 {
    let Ok(mut subtitle) = UiSubtitlePayload::from_json_bytes(payload) else {
        return INVOKE_ERROR;
    };
    let throttled = with_state(|state| {
        let now = state.clock.now_ms();
        state.throttle.check(subtitle.voice_key.as_deref(), now) == vo_chat::Verdict::Throttled
    })
    .unwrap_or(false);
    if !throttled {
        return INVOKE_CONTINUE;
    }
    subtitle.suppress = true;
    pack_mutated(subtitle.to_json_bytes(), true)
}

/// Packs a rewritten payload for the host; the leaked box is freed by the host through `d2r_mod_dealloc` (capacity == length).
fn pack_mutated(bytes: Vec<u8>, cancel: bool) -> i64 {
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    let ptr = Box::into_raw(boxed) as *mut u8 as usize as u64;
    pack_return(ptr, len, cancel)
}

/// `d2r_mod_invoke` return for a rewritten payload: `(ptr << 32) | cancel bit 31 | (len & 0x7FFF_FFFF)`.
fn pack_return(ptr: u64, len: usize, cancel: bool) -> i64 {
    ((ptr << 32) | (len as u64 & 0x7FFF_FFFF) | if cancel { CANCEL_BIT } else { 0 }) as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_invoke(callback_id: u32, payload_ptr: i32, payload_len: i32) -> i64 {
    let payload = if payload_ptr > 0 && payload_len > 0 {
        // SAFETY: the host wrote `payload_len` bytes at `payload_ptr` through `d2r_mod_alloc` before this call.
        unsafe { core::slice::from_raw_parts(payload_ptr as *const u8, payload_len as usize) }
    } else {
        &[]
    };
    match callback_id {
        CB_HUD_TICK => on_hud_tick(payload),
        CB_UI_SUBTITLE => on_ui_subtitle(payload),
        CB_WORLD_ENTER => on_world_enter(payload),
        CB_WORLD_LEAVE => on_world_leave(),
        _ => INVOKE_CONTINUE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_starts_at_one_and_accumulates_sub_millisecond_steps() {
        let mut clock = Clock::default();
        assert_eq!(clock.now_ms(), 1);
        for _ in 0..160 {
            clock.advance(0.00625);
        }
        assert_eq!(clock.now_ms(), 1 + 1000);
    }

    #[test]
    fn clock_ignores_bad_steps_and_caps_long_ones() {
        let mut clock = Clock::default();
        clock.advance(f32::NAN);
        clock.advance(-1.0);
        clock.advance(f32::INFINITY);
        assert_eq!(clock.now_ms(), 1);
        clock.advance(60.0);
        assert_eq!(clock.now_ms(), 1 + 10_000);
    }

    #[test]
    fn pack_return_carries_pointer_length_and_cancel_bit() {
        let packed = pack_return(0x1234, 3, true) as u64;
        assert_eq!(packed >> 32, 0x1234);
        assert_eq!(packed & 0x7FFF_FFFF, 3);
        assert_ne!(packed & CANCEL_BIT, 0);
        let plain = pack_return(0x1234, 3, false) as u64;
        assert_eq!(plain & CANCEL_BIT, 0);
        assert_eq!(plain & 0x7FFF_FFFF, 3);
    }
}
