mod history;

use self::history::{History, State, WIDTH};
use super::combo;
use crate::common::{is_in_hitstun, menu::QUICK_MENU_ACTIVE, try_get_module_accessor};
use skyline::nn::ui2d::{Pane, ResColor};
use smash::app::{
    lua_bind::{AttackModule, StatusModule, StopModule},
    BattleObjectModuleAccessor,
};
use smash::lib::lua_const::FIGHTER_STATUS_KIND_GUARD_DAMAGE;
use smash::ui2d::SmashPane;
use training_mod_consts::{FighterId, OnOff, MENU};
use training_mod_sync::*;

static HISTORY: RwLock<History> = RwLock::new(History::EMPTY);
static LAST_DRAW: RwLock<Option<History>> = RwLock::new(None);
static CELL_NAMES: LazyLock<Vec<String>> =
    LazyLock::new(|| (0..2 * WIDTH).map(|i| format!("FM{i}")).collect());

pub(super) fn reset() {
    assign(&HISTORY, History::EMPTY);
}

unsafe fn classify(fighter: &mut BattleObjectModuleAccessor) -> State {
    if StopModule::is_stop(fighter) {
        State::Stopped
    } else if StatusModule::status_kind(fighter) == *FIGHTER_STATUS_KIND_GUARD_DAMAGE {
        State::Shieldstun
    } else if is_in_hitstun(fighter) {
        State::Hitstun
    } else if (0..8).any(|id| AttackModule::is_attack(fighter, id, false)) {
        State::Active
    } else if combo::is_actionable(fighter) {
        State::Ready
    } else {
        State::Busy
    }
}

pub(super) unsafe fn sample(fighter: &mut BattleObjectModuleAccessor, loading: bool) {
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
    let Some(player) = try_get_module_accessor(FighterId::Player).and_then(|p| p.as_mut()) else {
        return reset();
    };
    let pair = [classify(player), classify(fighter)];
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
        if previous
            .as_ref()
            .is_some_and(|last| last.frames[i % WIDTH][i / WIDTH] == state)
        {
            continue;
        }
        if let Some(cell) = meter.find_pane_by_name_recursive(name) {
            let material = &mut *cell.as_picture().material;
            material.set_black_res_color(color(state));
            material.set_white_res_color(color(state));
        }
    }
}
