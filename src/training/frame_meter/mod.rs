mod history;

use self::history::{History, State, WIDTH};
use super::combo;
use crate::common::{
    is_in_hitstun, is_in_shieldstun, menu::QUICK_MENU_ACTIVE, try_get_module_accessor,
};
use skyline::nn::ui2d::{Pane, ResColor};
use smash::app::{
    lua_bind::{AttackModule, StopModule},
    BattleObjectModuleAccessor,
};
use smash::ui2d::SmashPane;
use training_mod_consts::{FighterId, OnOff, MENU};
use training_mod_sync::*;

static HISTORY: RwLock<History> = RwLock::new(History::EMPTY);
static CELL_NAMES: LazyLock<Vec<String>> =
    LazyLock::new(|| (0..2 * WIDTH).map(|i| format!("FM{i}")).collect());

pub(super) fn reset() {
    assign(&HISTORY, History::EMPTY);
}

unsafe fn classify(fighter: &mut BattleObjectModuleAccessor) -> State {
    if StopModule::is_stop(fighter) {
        State::Stopped
    } else if is_in_shieldstun(fighter) {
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
        State::Empty => (36, 40, 52),
        State::Ready => (64, 222, 132),
        State::Busy => (68, 144, 252),
        State::Active => (255, 74, 72),
        State::Hitstun => (255, 207, 52),
        State::Shieldstun => (189, 104, 255),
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
    meter.set_visible(visible);
    if !visible {
        return;
    }

    let history = read(&HISTORY);
    for (i, name) in CELL_NAMES.iter().enumerate() {
        if let Some(cell) = meter.find_pane_by_name_recursive(name) {
            let material = &mut *cell.as_picture().material;
            let state = history.frames[i % WIDTH][i / WIDTH];
            material.set_black_res_color(color(state));
            material.set_white_res_color(color(state));
        }
    }
}
