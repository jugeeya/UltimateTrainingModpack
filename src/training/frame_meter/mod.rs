mod history;

use self::history::{History, State, WIDTH};
use super::combo;
use crate::common::{is_in_hitstun, menu::QUICK_MENU_ACTIVE, try_get_module_accessor};
use skyline::nn::ui2d::{Pane, ResColor};
use smash::app::{
    lua_bind::{AttackModule, MotionModule, StatusModule, StopModule, WorkModule},
    BattleObjectModuleAccessor,
};
use smash::lib::lua_const::{
    COLLISION_KIND_MASK_HIT, FIGHTER_INSTANCE_WORK_ID_INT_HIT_STOP_SLOW_FRAME,
    FIGHTER_STATUS_KIND_GUARD, FIGHTER_STATUS_KIND_GUARD_DAMAGE,
};
use smash::ui2d::{SmashPane, SmashTextBox};
use std::sync::atomic::{AtomicBool, Ordering};
use training_mod_consts::{FighterId, OnOff, MENU};
use training_mod_sync::*;

#[derive(Clone, Copy)]
struct ActiveFrame {
    motion: u64,
    frame: f32,
    slow: bool,
}
static LAST_ACTIVE: RwLock<[Option<ActiveFrame>; 2]> = RwLock::new([None; 2]);
static PENDING: AtomicBool = AtomicBool::new(false);
static HISTORY: RwLock<History> = RwLock::new(History::EMPTY);
static LAST_DRAW: RwLock<Option<History>> = RwLock::new(None);
static CELL_NAMES: LazyLock<Vec<String>> =
    LazyLock::new(|| (0..2 * WIDTH).map(|i| format!("FM{i}")).collect());
static LABEL_NAMES: LazyLock<Vec<String>> =
    LazyLock::new(|| (0..2 * WIDTH).map(|i| format!("FMN{i}")).collect());
const DIGIT_TEXT: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

pub(super) fn reset() {
    PENDING.store(false, Ordering::Relaxed);
    assign(&LAST_ACTIVE, [None; 2]);
    assign(&HISTORY, History::EMPTY);
}

unsafe fn classify(
    fighter: &mut BattleObjectModuleAccessor,
    previous: &mut Option<ActiveFrame>,
) -> State {
    let status = StatusModule::status_kind(fighter);
    let last = previous.take();
    if (0..8).any(|id| AttackModule::is_attack(fighter, id, false)) {
        // The attacker's hitbox can persist throughout hitlag even when
        // is_stop is false. Count the contact frame once, then show the freeze.
        let active = ActiveFrame {
            motion: MotionModule::motion_kind(fighter),
            frame: MotionModule::frame(fighter),
            slow: WorkModule::get_int(fighter, *FIGHTER_INSTANCE_WORK_ID_INT_HIT_STOP_SLOW_FRAME)
                > 0,
        };
        *previous = Some(active);
        // Direct hits can advance the motion fractionally while the collision
        // is frozen. Use the hit-stop slowdown counter during these frames.
        let frozen = last.is_some_and(|prior| {
            prior.motion == active.motion
                && ((prior.slow && active.slow)
                    || prior.frame == active.frame
                    || (prior.frame.floor() == active.frame.floor()
                        && AttackModule::is_infliction_status(fighter, *COLLISION_KIND_MASK_HIT))
                    || StopModule::is_hit(fighter))
        });
        return if frozen {
            State::Stopped
        } else {
            State::Active
        };
    }
    if StopModule::is_stop(fighter) {
        State::Stopped
    } else if status == *FIGHTER_STATUS_KIND_GUARD_DAMAGE {
        State::Shieldstun
    } else if is_in_hitstun(fighter) {
        State::Hitstun
    } else if status == *FIGHTER_STATUS_KIND_GUARD || combo::is_actionable(fighter) {
        State::Ready
    } else {
        State::Busy
    }
}

pub(super) unsafe fn begin_frame(fighter: &mut BattleObjectModuleAccessor, loading: bool) {
    if read(&MENU).frame_meter != OnOff::ON {
        return;
    }
    // Only the primary CPU advances the meter, even with partners or extra CPUs.
    if try_get_module_accessor(FighterId::CPU) != Some(fighter as *mut _) {
        return;
    }
    if loading {
        return reset();
    }
    // Fighter callbacks precede attack scripts. Read after scripts, when the HUD
    // draws, or finish the previous tick here if the game skipped a draw.
    if PENDING.swap(true, Ordering::Relaxed) {
        record(fighter);
    }
}

unsafe fn record(cpu: &mut BattleObjectModuleAccessor) {
    let Some(player) = try_get_module_accessor(FighterId::Player).and_then(|p| p.as_mut()) else {
        return reset();
    };
    let mut last = lock_write(&LAST_ACTIVE);
    let pair = [classify(player, &mut last[0]), classify(cpu, &mut last[1])];
    lock_write(&HISTORY).push(pair);
}

fn color(state: State) -> ResColor {
    let (r, g, b) = match state {
        State::Empty => (9, 11, 16),
        State::Ready => (0, 188, 36),
        State::Busy => (4, 55, 255),
        State::Active => (255, 7, 3),
        State::Hitstun => (255, 178, 0),
        State::Shieldstun => (134, 9, 255),
        State::Stopped => (255, 255, 255),
    };
    ResColor { r, g, b, a: 255 }
}

fn digit_color(state: State) -> (u8, u8, u8) {
    match state {
        State::Busy | State::Shieldstun => (255, 255, 255),
        _ => (0, 0, 0),
    }
}

pub(super) unsafe fn draw(root: &Pane) {
    let Some(meter) = root.find_pane_by_name_recursive("FrameMeter") else {
        return;
    };
    let menu = read(&MENU);
    if menu.frame_meter != OnOff::ON {
        meter.set_visible(false);
        reset();
        return;
    }
    // Repeated draws during frame advance must not consume additional columns.
    if PENDING.swap(false, Ordering::Relaxed) {
        if let Some(cpu) = try_get_module_accessor(FighterId::CPU).and_then(|p| p.as_mut()) {
            record(cpu);
        } else {
            reset();
        }
    }
    let visible = menu.hud == OnOff::ON && !read(&QUICK_MENU_ACTIVE);
    let was_visible = meter.flags & 1 != 0;
    meter.set_visible(visible);
    if !visible {
        return;
    }

    // Repaint after a HUD reload or visibility change. Never retain game pointers.
    let history = read(&HISTORY);
    let previous = lock_write(&LAST_DRAW).replace(history);
    let previous = previous.filter(|_| was_visible);
    let digits = history.digits();
    let previous_digits = previous.map(|last| last.digits());
    if let Some(back) = meter.find_pane_by_name_recursive("FMBack") {
        let material = &mut *back.as_picture().material;
        let black = ResColor {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        };
        material.set_black_res_color(black);
        material.set_white_res_color(black);
    }
    for (i, name) in CELL_NAMES.iter().enumerate() {
        let state = history.frames[i % WIDTH][i / WIDTH];
        let state_unchanged = previous
            .as_ref()
            .is_some_and(|last| last.frames[i % WIDTH][i / WIDTH] == state);
        if !state_unchanged {
            if let Some(cell) = meter.find_pane_by_name_recursive(name) {
                let material = &mut *cell.as_picture().material;
                material.set_black_res_color(color(state));
                material.set_white_res_color(color(state));
            }
        }
        let digit = digits[i % WIDTH][i / WIDTH];
        if state_unchanged
            && previous_digits
                .as_ref()
                .is_some_and(|last| last[i % WIDTH][i / WIDTH] == digit)
        {
            continue;
        }
        if let Some(label) = meter.find_pane_by_name_recursive(&LABEL_NAMES[i]) {
            let label = label.as_textbox();
            label.set_text_string(digit.map_or("", |value| DIGIT_TEXT[value as usize]));
            let (r, g, b) = digit_color(state);
            label.set_color(r, g, b, 255);
        }
    }
}
