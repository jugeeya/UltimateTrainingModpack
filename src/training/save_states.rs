use smash::app::lua_bind::*;
use smash::lib::lua_const::*;
use smash::phx::{Hash40, Vector3f};
use smash::{app, hash40};

use crate::button_config;
use crate::common::{get_module_accessor, is_dead, is_operation_cpu};
use crate::training::buff;
use crate::training::character_specific::ice_climbers;
use crate::training::character_specific::steve::{self, SteveState};
use crate::training::charge::{self, ChargeState};
use crate::training::input_record;
use crate::training::items;
use crate::training::reset;
use crate::training::ui::notifications;
use crate::{get_stage_offset, info, stage_id, warn, MENU};
use training_mod_consts::{
    get_random_float, get_random_int, CharacterItem, FighterId, OnOff, SaveDamage,
    SaveStateMirroring, SAVE_STATES_TOML_PATH,
};
use training_mod_sync::*;

use serde::{Deserialize, Serialize};
use strum_macros::Display;

#[derive(Serialize, Deserialize, PartialEq, Copy, Clone, Debug, Display, Default)]
pub enum LoadingState {
    BeginLoad,
    KillPlayer,
    WaitForAlive,
    WaitForPokemonSwitch,
    PosMove,
    WaitForCopyAbility,
    ApplyBuff,
    ApplyDamage,
    ApplyCharge,
    ApplyItem,
    Finalize,
    #[default]
    NoAction,
}
use LoadingState::*;

#[derive(Serialize, Deserialize, Copy, Clone, Debug)]
pub struct SavedState {
    pub x: f32,
    pub y: f32,
    pub percent: f32,
    pub lr: f32,
    pub situation_kind: i32,
    pub fighter_kind: i32,
    pub charge: ChargeState,
    pub steve_state: Option<SteveState>,
}

impl Default for SavedState {
    fn default() -> Self {
        SavedState {
            x: 0.0,
            y: 0.0,
            percent: 0.0,
            lr: 1.0,
            situation_kind: 0,
            fighter_kind: -1,
            charge: ChargeState::default(),
            steve_state: Some(SteveState::default()),
        }
    }
}

impl SavedState {
    unsafe fn from_module_accessor(
        module_accessor: &mut app::BattleObjectModuleAccessor,
    ) -> SavedState {
        SavedState {
            x: PostureModule::pos_x(module_accessor),
            y: PostureModule::pos_y(module_accessor),
            percent: DamageModule::damage(module_accessor, 0),
            lr: PostureModule::lr(module_accessor),
            situation_kind: StatusModule::situation_kind(module_accessor),
            fighter_kind: app::utility::get_kind(module_accessor),
            charge: charge::get_charge(module_accessor),
            steve_state: steve::save_steve_state(module_accessor),
        }
    }
}

#[derive(Serialize, Deserialize, Copy, Clone, Debug, Default)]
pub struct SaveStateSlots {
    player: [SavedState; NUM_SAVE_STATE_SLOTS],
    cpu: [SavedState; NUM_SAVE_STATE_SLOTS],
}

const NUM_SAVE_STATE_SLOTS: usize = 5;
static MIRROR_STATE: RwLock<f32> = RwLock::new(1.0);
static SLOT_TO_LOAD: RwLock<usize> = RwLock::new(0);
static LOADING_STATE_PLAYER: LazyLock<RwLock<LoadingState>> =
    LazyLock::new(|| RwLock::new(LoadingState::default()));
static LOADING_STATE_CPU: LazyLock<RwLock<LoadingState>> =
    LazyLock::new(|| RwLock::new(LoadingState::default()));
static SAVE_STATE_SLOTS: LazyLock<RwLock<SaveStateSlots>> = LazyLock::new(|| {
    let save_state_slots = if let Ok(data) = std::fs::read_to_string(SAVE_STATES_TOML_PATH) {
        info!("Previous save state settings found. Loading...");
        toml::from_str::<SaveStateSlots>(&data).unwrap_or_default()
    } else {
        warn!("Could not load previous save state settings! Creating defaults...");
        SaveStateSlots::default()
    };
    info!("Initialized SAVE_STATE_SLOTS");
    RwLock::new(save_state_slots)
});

fn save_to_file() {
    let save_state_slots = read(&SAVE_STATE_SLOTS);
    let save_states_str = toml::to_string_pretty(&save_state_slots)
        .expect("Error serializing save state information");
    std::fs::write(SAVE_STATES_TOML_PATH, save_states_str)
        .expect("Could not write save state information to file");
}

fn roll_slot_to_load() {
    assign(
        &SLOT_TO_LOAD,
        read(&MENU)
            .save_slot_to_load
            .get_random()
            .into_idx()
            .unwrap_or(0),
    );
}

fn roll_mirror_state() {
    let mirror_state = read(&MIRROR_STATE);
    assign(
        &MIRROR_STATE,
        match read(&MENU).save_state_mirroring {
            SaveStateMirroring::NONE => 1.0,
            SaveStateMirroring::ALTERNATE => -1.0 * mirror_state,
            SaveStateMirroring::RANDOM => ([-1.0, 1.0])[get_random_int(2) as usize],
            _ => panic!(
                "Invalid value in should_mirror: {}",
                read(&MENU).save_state_mirroring
            ),
        },
    );
}

fn next_loading_state(is_cpu: bool) {
    let mut loading_state = if is_cpu {
        lock_write(&LOADING_STATE_CPU)
    } else {
        lock_write(&LOADING_STATE_PLAYER)
    };
    *loading_state = match *loading_state {
        BeginLoad => KillPlayer,
        KillPlayer => WaitForAlive,
        WaitForAlive => WaitForPokemonSwitch,
        WaitForPokemonSwitch => PosMove,
        PosMove => WaitForCopyAbility,
        WaitForCopyAbility => ApplyBuff,
        ApplyBuff => ApplyDamage,
        ApplyDamage => ApplyCharge,
        ApplyCharge => ApplyItem,
        ApplyItem => Finalize,
        Finalize => NoAction,
        NoAction => BeginLoad,
    };
}

pub unsafe fn once_per_frame_per_fighter(module_accessor: &mut app::BattleObjectModuleAccessor) {
    if create_save_state_condition() {
        create_save_state()
    } else {
        process_load_save_state(module_accessor);
    }
}

unsafe fn process_load_save_state(module_accessor: &mut app::BattleObjectModuleAccessor) {
    if ice_climbers::is_nana(module_accessor) {
        return;
    };
    let is_cpu = is_operation_cpu(module_accessor);
    let nana_boma_opt = ice_climbers::try_get_nana_boma(module_accessor);
    let slot_to_load = read(&SLOT_TO_LOAD);
    let save_state = if is_cpu {
        read(&SAVE_STATE_SLOTS).cpu[slot_to_load]
    } else {
        read(&SAVE_STATE_SLOTS).player[slot_to_load]
    };
    // TODO!("Can we get away with just a read() instead of read_clone()?")
    let loading_state = if is_cpu {
        read_clone(&LOADING_STATE_CPU)
    } else {
        read_clone(&LOADING_STATE_PLAYER)
    };
    if loading_state != NoAction {
        info!("is_cpu: {}\tstate:{}", is_cpu, loading_state);
    }
    match loading_state {
        BeginLoad => {
            if is_cpu {
                reset::on_reset();
            }
            next_loading_state(is_cpu);
        }
        KillPlayer => {
            if !is_dead(module_accessor) {
                StatusModule::change_status_force(module_accessor, *FIGHTER_STATUS_KIND_DEAD, true);
                // Don't need to kill nana here, she dies when popo dies
            } else {
                next_loading_state(is_cpu);
            }
        }
        WaitForAlive => {
            if let Some(nana_boma) = nana_boma_opt {
                // Wait for both icies to become alive
                if !is_dead(module_accessor) && !is_dead(nana_boma.as_mut().unwrap()) {
                    next_loading_state(is_cpu);
                }
            } else {
                if !is_dead(module_accessor) {
                    next_loading_state(is_cpu);
                }
            }
        }
        WaitForPokemonSwitch => {
            next_loading_state(is_cpu);
        }
        PosMove => {
            SoundModule::stop_all_sound(module_accessor);
            MotionAnimcmdModule::set_sleep(module_accessor, false);
            SoundModule::pause_se_all(module_accessor, false);
            ControlModule::stop_rumble(module_accessor, false);
            KineticModule::clear_speed_all(module_accessor);
            let mirror_state = read(&MIRROR_STATE);
            let mut pos = if mirror_state == -1.0 {
                Vector3f {
                    x: mirror_state * (save_state.x - get_stage_offset(stage_id())),
                    y: save_state.y,
                    z: 0.0,
                }
            } else {
                Vector3f {
                    x: save_state.x,
                    y: save_state.y,
                    z: 0.0,
                }
            };
            adjust_ledge_pos(&mut pos, save_state.fighter_kind, save_state.situation_kind);
            let lr = mirror_state * save_state.lr;
            PostureModule::set_pos(module_accessor, &pos);
            PostureModule::set_lr(module_accessor, lr);
            correct_status(module_accessor, save_state.situation_kind);
            if let Some(nana_boma) = nana_boma_opt {
                PostureModule::set_pos(nana_boma.as_mut().unwrap(), &pos);
                PostureModule::set_lr(nana_boma.as_mut().unwrap(), lr);
                correct_status(nana_boma.as_mut().unwrap(), save_state.situation_kind);
            }
            next_loading_state(is_cpu);
        }
        WaitForCopyAbility => {
            next_loading_state(is_cpu);
        }
        ApplyBuff => {
            if buff::is_buffable(module_accessor) {
                if buff::handle_buffs(module_accessor) {
                    // returns true when done buffing fighter
                    buff::restart_buff(module_accessor);
                    next_loading_state(is_cpu);
                } else {
                    // Still in the process of applying buffs
                    // Don't move on to the next loading state
                }
            } else {
                next_loading_state(is_cpu);
            }
        }
        ApplyDamage => {
            if !is_cpu {
                match read(&MENU).save_damage_player {
                    SaveDamage::SAVED => {
                        set_damage(module_accessor, save_state.percent);
                    }
                    SaveDamage::RANDOM => {
                        // Gen random value
                        let pct: f32 = get_random_float(
                            read(&MENU).save_damage_limits_player.LOWER as f32,
                            read(&MENU).save_damage_limits_player.UPPER as f32,
                        );
                        set_damage(module_accessor, pct);
                    }
                    SaveDamage::DEFAULT => {}
                    _ => panic!(
                        "Invalid value in save_states()::save_damage_player: {}",
                        read(&MENU).save_damage_player
                    ),
                }
            } else {
                match read(&MENU).save_damage_cpu {
                    SaveDamage::SAVED => {
                        set_damage(module_accessor, save_state.percent);
                    }
                    SaveDamage::RANDOM => {
                        // Gen random value
                        let pct: f32 = get_random_float(
                            read(&MENU).save_damage_limits_cpu.UPPER as f32,
                            read(&MENU).save_damage_limits_cpu.LOWER as f32,
                        );
                        set_damage(module_accessor, pct);
                    }
                    SaveDamage::DEFAULT => {}
                    _ => panic!(
                        "Invalid value in save_states()::save_damage_cpu: {}",
                        read(&MENU).save_damage_cpu
                    ),
                }
            }
            next_loading_state(is_cpu);
        }
        ApplyCharge => {
            let fighter_kind = app::utility::get_kind(module_accessor);
            if save_state.fighter_kind == fighter_kind {
                charge::handle_charge(module_accessor, fighter_kind, save_state.charge);
            }

            save_state.steve_state.map(|steve_state| {
                steve::load_steve_state(module_accessor, steve_state);
            });
            next_loading_state(is_cpu);
        }
        ApplyItem => {
            let item = read(&MENU).character_item;
            if !is_cpu && item != CharacterItem::NONE {
                items::apply_item(item);
            }
            next_loading_state(is_cpu);
        }
        Finalize => {
            next_loading_state(is_cpu);
        }
        NoAction => {
            if should_begin_load(module_accessor) {
                begin_load();
            }
        }
    }
}

fn should_begin_load(module_accessor: &mut app::BattleObjectModuleAccessor) -> bool {
    read(&MENU).save_state_enable == OnOff::ON
        && !ice_climbers::is_nana(module_accessor)
        && read(&LOADING_STATE_PLAYER) == NoAction
        && read(&LOADING_STATE_CPU) == NoAction
        && ((
            // Autoload on death
            read(&MENU).save_state_autoload == OnOff::ON && unsafe { is_dead(module_accessor) }
        ) || (
            // Button Combo
            button_config::combo_passes(button_config::ButtonCombo::LoadState)
        ))
}

fn begin_load() {
    assign(&LOADING_STATE_CPU, BeginLoad);
    assign(&LOADING_STATE_PLAYER, BeginLoad);
    roll_slot_to_load();
    roll_mirror_state();
    input_record::stop_playback();
}

pub fn is_loading() -> bool {
    read(&LOADING_STATE_CPU) != NoAction || read(&LOADING_STATE_PLAYER) != NoAction
}

pub fn is_killing() -> bool {
    [KillPlayer, WaitForAlive].contains(&read(&LOADING_STATE_CPU))
        || [KillPlayer, WaitForAlive].contains(&read(&LOADING_STATE_PLAYER))
}

pub fn get_charge_state(module_accessor: &mut app::BattleObjectModuleAccessor) -> ChargeState {
    // TODO!()
    ChargeState::default()
}

pub fn end_copy_ability(module_accessor: &mut app::BattleObjectModuleAccessor) {}

pub fn get_state_pokemon(module_accessor: &mut app::BattleObjectModuleAccessor) -> u32 {
    0
}

fn adjust_ledge_pos(pos: &mut Vector3f, fighter_kind: i32, situation_kind: i32) {
    // Adjusts save states for fighters who have grabbed the ledge
    if situation_kind != SITUATION_KIND_CLIFF {
        return;
    }

    let fighter_needs_ledge_adjust_far = [
        *FIGHTER_KIND_DONKEY,
        *FIGHTER_KIND_DEDEDE,
        *FIGHTER_KIND_KROOL,
    ]
    .contains(&fighter_kind);

    let fighter_needs_ledge_adjust_medium = [
        *FIGHTER_KIND_SAMUS,
        *FIGHTER_KIND_SAMUSD,
        *FIGHTER_KIND_MEWTWO,
        *FIGHTER_KIND_DOLLY,
    ]
    .contains(&fighter_kind);

    let fighter_needs_ledge_adjust_slight = [
        *FIGHTER_KIND_KOOPA,
        *FIGHTER_KIND_ELIGHT,
        *FIGHTER_KIND_SNAKE,
    ]
    .contains(&fighter_kind);

    if fighter_needs_ledge_adjust_far {
        pos.y += 6.0;
    } else if fighter_needs_ledge_adjust_medium {
        pos.y += 4.0;
    }
    if fighter_needs_ledge_adjust_slight {
        pos.y += 2.0;
    }
}

pub unsafe fn get_param_int(
    module_accessor: &mut app::BattleObjectModuleAccessor,
    param_type: u64,
    param_hash: u64,
) -> Option<i32> {
    if param_type == hash40("common") {
        if param_hash == hash40("dead_rebirth_wait_frame") {
            let jostle_frame = WorkModule::get_int(
                module_accessor,
                *FIGHTER_INSTANCE_WORK_ID_INT_HIT_STOP_IGNORE_JOSTLE_FRAME,
            );
            if jostle_frame > 1 {
                // Allow jostle to stop being ignored before we respawn
                WorkModule::set_int(
                    module_accessor,
                    1,
                    *FIGHTER_INSTANCE_WORK_ID_INT_HIT_STOP_IGNORE_JOSTLE_FRAME,
                );
            }
            // Remove Shulk Monado Art Damage Effects
            WorkModule::set_int(
                module_accessor,
                0,
                *FIGHTER_INSTANCE_WORK_ID_INT_SHULK_MONAD_ARTS_DAMAGE_FLASH_FRAME,
            );
            EffectModule::remove_common(module_accessor, Hash40::new("monad_arts_damage_buster"));
            EffectModule::remove_common(module_accessor, Hash40::new("monad_arts_damage_smash"));
            // TODO: We should try to remove all effects here
            return Some(1);
        }
        if param_hash == hash40("rebirth_move_frame") {
            return Some(0);
        }
        if param_hash == hash40("rebirth_move_frame_trainer") && is_loading() {
            return Some(0);
        }
        if param_hash == hash40("rebirth_wait_frame") {
            return Some(0);
        }
        if param_hash == hash40("rebirth_invincible_frame") {
            return Some(0);
        }
        if param_hash == hash40("rebirth_invincible_add_frame") {
            return Some(0);
        }
    }
    if param_type == hash40("param_mball")
        && param_hash == hash40("change_fly_frame")
        && is_loading()
    {
        return Some(0);
    }

    None
}

fn create_save_state_condition() -> bool {
    !is_loading() && button_config::combo_passes(button_config::ButtonCombo::SaveState)
}

unsafe fn create_save_state() {
    let save_slot_to_save = read(&MENU).save_slot_to_save;
    let idx = save_slot_to_save.into_idx().unwrap_or(0);
    notifications::clear_notification("Save State");
    notifications::notification(
        "Save State".to_string(),
        format!("Saved Slot {}", idx + 1),
        120,
    );
    info!("Saving save state slot {}...", idx + 1);
    let player_boma = get_module_accessor(FighterId::Player)
        .as_mut()
        .expect("Could not get player_boma!");
    let cpu_boma = get_module_accessor(FighterId::CPU)
        .as_mut()
        .expect("Could not get cpu_boma!");
    let player_save_state = SavedState::from_module_accessor(player_boma);
    let cpu_save_state = SavedState::from_module_accessor(cpu_boma);
    let mut save_state_slots = lock_write(&SAVE_STATE_SLOTS);
    (*save_state_slots).player[idx] = player_save_state;
    (*save_state_slots).cpu[idx] = cpu_save_state;
    drop(save_state_slots);

    let zeros = Vector3f {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    EffectModule::req_on_joint(
        player_boma,
        Hash40::new("sys_deku_flash"),
        Hash40::new("top"),
        &zeros,
        &zeros,
        0.25,
        &zeros,
        &zeros,
        true,
        *EFFECT_SUB_ATTRIBUTE_NO_JOINT_SCALE as u32
            | *EFFECT_SUB_ATTRIBUTE_FOLLOW as u32
            | *EFFECT_SUB_ATTRIBUTE_CONCLUDE_STATUS as u32,
        0,
        0,
    );
    info!("Committing save states to file");
    save_to_file();
    info!("Done saving states.");
    return;
}

unsafe fn correct_status(
    module_accessor: &mut app::BattleObjectModuleAccessor,
    situation_kind: i32,
) {
    let status = StatusModule::status_kind(module_accessor);
    if situation_kind == SITUATION_KIND_GROUND && status != FIGHTER_STATUS_KIND_WAIT {
        StatusModule::change_status_request(module_accessor, *FIGHTER_STATUS_KIND_WAIT, false);
    } else if situation_kind == SITUATION_KIND_AIR && status != FIGHTER_STATUS_KIND_FALL {
        StatusModule::change_status_request(module_accessor, *FIGHTER_STATUS_KIND_FALL, false);
    } else if situation_kind == SITUATION_KIND_CLIFF
        && status != FIGHTER_STATUS_KIND_FALL
        && status != FIGHTER_STATUS_KIND_CLIFF_CATCH_MOVE
        && status != FIGHTER_STATUS_KIND_CLIFF_CATCH
    {
        StatusModule::change_status_request(module_accessor, *FIGHTER_STATUS_KIND_FALL, false);
    } else {
    }
}

unsafe fn set_damage(module_accessor: &mut app::BattleObjectModuleAccessor, damage: f32) {
    DamageModule::heal(
        module_accessor,
        -1.0 * DamageModule::damage(module_accessor, 0),
        0,
    );
    DamageModule::add_damage(module_accessor, damage, 0);
}
