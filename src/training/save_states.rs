use smash::app::{lua_bind::*, Item};
use smash::cpp::l2c_value::LuaConst;
use smash::lib::lua_const::*;
use smash::phx::{Hash40, Vector3f};
use smash::{app, hash40};
use std::mem::MaybeUninit;
use std::ptr;

use crate::button_config;
use crate::common::{
    filesystem, is_dead, is_operation_cpu, is_training_mode, try_get_module_accessor,
};
use crate::training::buff;
use crate::training::character_specific::steve::{self, SteveState};
use crate::training::character_specific::{ice_climbers, ptrainer};
use crate::training::charge::{self, ChargeState};
use crate::training::input_record;
use crate::training::items;
use crate::training::reset;
use crate::training::ui::notifications;
use crate::{get_stage_offset, info, is_ptrainer, stage_id, warn, ITEM_MANAGER_ADDR, MENU};
use training_mod_consts::{
    get_random_float, get_random_int, CharacterItem, FighterId, OnOff, RecordTrigger, SaveDamage,
    SaveStateMirroring, SAVE_STATES_TOML_PATH,
};
use training_mod_sync::*;

use serde::{Deserialize, Serialize};
use strum_macros::Display;

const ARTICLE_ALLOWLIST: [(LuaConst, LuaConst); 9] = [
    (
        FIGHTER_KIND_MIIFIGHTER,
        FIGHTER_MIIFIGHTER_GENERATE_ARTICLE_HAT,
    ),
    (
        FIGHTER_KIND_MIISWORDSMAN,
        FIGHTER_MIISWORDSMAN_GENERATE_ARTICLE_HAT,
    ),
    (
        FIGHTER_KIND_MIIGUNNER,
        FIGHTER_MIIGUNNER_GENERATE_ARTICLE_HAT,
    ),
    (FIGHTER_KIND_ROSETTA, FIGHTER_ROSETTA_GENERATE_ARTICLE_TICO),
    (FIGHTER_KIND_PICKEL, FIGHTER_PICKEL_GENERATE_ARTICLE_TABLE),
    (FIGHTER_KIND_ELIGHT, FIGHTER_ELIGHT_GENERATE_ARTICLE_ESWORD),
    (FIGHTER_KIND_EFLAME, FIGHTER_EFLAME_GENERATE_ARTICLE_ESWORD),
    (FIGHTER_KIND_PIKMIN, FIGHTER_PIKMIN_GENERATE_ARTICLE_PIKMIN),
    (
        FIGHTER_KIND_DUCKHUNT,
        FIGHTER_DUCKHUNT_GENERATE_ARTICLE_RETICLE,
    ),
];

#[derive(Serialize, Deserialize, PartialEq, Copy, Clone, Debug, Display, Default)]
pub enum LoadingState {
    BeginLoad,
    KillPlayer,
    WaitForAlive,
    WaitForPokemonSwitch,
    PosMove,
    NanaPosMove,
    ApplyDamage,
    ApplyItem,
    ApplyCharge,
    WaitForCopyAbility,
    ApplyBuff,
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
const COLLISION_HEIGHT_TOLERANCE: f32 = 2.0;
const COLLISION_POSITION_TOLERANCE: f32 = 0.5;
const COLLISION_NON_FIGHTER_FLAG: u32 = 1 << 27;

#[repr(C)]
pub(super) struct GroundCollisionInfo {
    _before_kind: [MaybeUninit<u8>; 0x3ac],
    object_kind: i32,
    _before_previous_y: [MaybeUninit<u8>; 0x4c4 - 0x3b0],
    previous_y: f32,
    _before_flags: [MaybeUninit<u8>; 0x5d8 - 0x4c8],
    flags: u32,
    _before_current_x: [MaybeUninit<u8>; 0x630 - 0x5dc],
    current_x: f32,
    current_y: f32,
}

static MIRROR_STATE: RwLock<f32> = RwLock::new(1.0);
static SLOT_TO_LOAD: RwLock<usize> = RwLock::new(0);
static LOADING_STATE_PLAYER: LazyLock<RwLock<LoadingState>> =
    LazyLock::new(|| RwLock::new(LoadingState::default()));
static LOADING_STATE_CPU: LazyLock<RwLock<LoadingState>> =
    LazyLock::new(|| RwLock::new(LoadingState::default()));
static SAVE_STATE_SLOTS: LazyLock<RwLock<SaveStateSlots>> = LazyLock::new(|| {
    let save_state_slots = filesystem::read_toml(SAVE_STATES_TOML_PATH).unwrap_or_else(|error| {
        warn!("Could not load previous save state settings! {error}");
        SaveStateSlots::default()
    });
    info!("Initialized SAVE_STATE_SLOTS");
    RwLock::new(save_state_slots)
});

fn save_to_file() {
    filesystem::write_toml(SAVE_STATES_TOML_PATH, &read(&SAVE_STATE_SLOTS));
}

fn roll_slot_to_load() {
    let menu = read(&MENU);
    assign(
        &SLOT_TO_LOAD,
        menu.save_slot_to_load
            .get_random()
            .into_idx()
            .unwrap_or_else(|| menu.save_slot_to_save.into_idx().unwrap_or(0)),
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

fn set_loading_state(is_cpu: bool, state: LoadingState) {
    if is_cpu {
        assign(&LOADING_STATE_CPU, state);
    } else {
        assign(&LOADING_STATE_PLAYER, state);
    }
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
        PosMove => NanaPosMove,
        NanaPosMove => ApplyDamage,
        ApplyDamage => ApplyItem,
        ApplyItem => ApplyCharge,
        ApplyCharge => WaitForCopyAbility,
        WaitForCopyAbility => ApplyBuff,
        ApplyBuff => Finalize,
        Finalize => Finalize,
        NoAction => NoAction,
    };
}

pub unsafe fn once_per_frame_per_fighter(module_accessor: &mut app::BattleObjectModuleAccessor) {
    if read(&MENU).save_state_enable == OnOff::OFF {
        return;
    }

    if !is_loading() && button_config::combo_passes(button_config::ButtonCombo::SaveState) {
        create_save_state()
    } else if should_begin_load(module_accessor) {
        begin_load();
    }
}

pub unsafe fn advance_active_load(module_accessor: &mut app::BattleObjectModuleAccessor) {
    if read(&MENU).save_state_enable == OnOff::ON {
        process_load_save_state(module_accessor);
    }
}

pub(super) unsafe fn restore_collision_history(ground_collision_info: *mut GroundCollisionInfo) {
    if !is_training_mode() {
        return;
    }
    let Some(collision) = ground_collision_info.as_mut() else {
        return;
    };
    if collision.flags & COLLISION_NON_FIGHTER_FLAG != 0 {
        return;
    }

    let current_x = collision.current_x;
    let current_y = collision.current_y;
    if collision.previous_y <= current_y + COLLISION_HEIGHT_TOLERANCE {
        return;
    }

    let position_set = |state| {
        !matches!(
            state,
            BeginLoad | KillPlayer | WaitForAlive | WaitForPokemonSwitch | PosMove | NoAction
        )
    };
    let player_position_set = position_set(read(&LOADING_STATE_PLAYER));
    let cpu_position_set = position_set(read(&LOADING_STATE_CPU));
    if !player_position_set && !cpu_position_set {
        return;
    }

    let slot = read(&SLOT_TO_LOAD);
    let slots = read(&SAVE_STATE_SLOTS);
    let matches_position = |saved: &SavedState| {
        let target = saved_position(*saved);
        (target.x - current_x).abs() < COLLISION_POSITION_TOLERANCE
            && (target.y - current_y).abs() < COLLISION_POSITION_TOLERANCE
    };
    let matches_saved_position = (player_position_set
        && slots.player.get(slot).is_some_and(matches_position))
        || (cpu_position_set && slots.cpu.get(slot).is_some_and(matches_position));
    if matches_saved_position {
        // Placement does not update this height; avoid sweeping through platforms above the save.
        collision.previous_y = current_y;
        info!(
            "Restored collision history for fighter {} at y={current_y:.3}",
            collision.object_kind
        );
    }
}

unsafe fn wait_for_alive(module_accessor: &mut app::BattleObjectModuleAccessor) -> bool {
    on_ptrainer_death(module_accessor);
    if is_dead(module_accessor) {
        return false;
    }
    on_death(app::utility::get_kind(module_accessor), module_accessor);
    if is_ptrainer(module_accessor) {
        WorkModule::on_flag(
            ptrainer::get_ptrainer_module_accessor(module_accessor),
            *WEAPON_PTRAINER_PTRAINER_INSTANCE_WORK_ID_FLAG_ENABLE_CHANGE_POKEMON,
        );
    }
    true
}

unsafe fn process_load_save_state(module_accessor: &mut app::BattleObjectModuleAccessor) {
    if ice_climbers::is_nana(module_accessor) {
        process_nana_load(module_accessor);
        return;
    }
    let is_cpu = is_operation_cpu(module_accessor);
    let slot_to_load = read(&SLOT_TO_LOAD);
    let save_state = if is_cpu {
        read(&SAVE_STATE_SLOTS).cpu[slot_to_load]
    } else {
        read(&SAVE_STATE_SLOTS).player[slot_to_load]
    };
    // Advance immediate steps together; position moves return for a game frame.
    loop {
        let loading_state = if is_cpu {
            read_clone(&LOADING_STATE_CPU)
        } else {
            read_clone(&LOADING_STATE_PLAYER)
        };
        match loading_state {
            BeginLoad => {
                if is_cpu {
                    reset::on_reset();
                }
                next_loading_state(is_cpu);
            }
            KillPlayer => {
                on_ptrainer_death(module_accessor);
                if !is_dead(module_accessor) {
                    StatusModule::change_status_force(
                        module_accessor,
                        *FIGHTER_STATUS_KIND_DEAD,
                        true,
                    );
                    return;
                }
                next_loading_state(is_cpu);
            }
            WaitForAlive => {
                if !wait_for_alive(module_accessor) {
                    return;
                }
                next_loading_state(is_cpu);
            }
            WaitForPokemonSwitch => {
                if is_ptrainer(module_accessor)
                    && !ptrainer::is_switched(ptrainer::get_ptrainer_module_accessor(
                        module_accessor,
                    ))
                {
                    return;
                }
                next_loading_state(is_cpu);
            }
            PosMove => {
                move_to_saved_position(module_accessor, save_state);
                next_loading_state(is_cpu);
                return;
            }
            NanaPosMove => {
                if ice_climbers::is_popo(module_accessor) {
                    if ice_climbers::try_get_nana_boma(module_accessor).is_some() {
                        return;
                    }
                    warn!(
                        "Save state Nana unavailable: side={} state={} slot={}",
                        if is_cpu { "cpu" } else { "player" },
                        loading_state,
                        slot_to_load + 1,
                    );
                }
                set_loading_state(is_cpu, ApplyDamage);
            }
            WaitForCopyAbility => {
                if app::utility::get_kind(module_accessor) == *FIGHTER_KIND_KIRBY
                    && WorkModule::is_flag(module_accessor, 0x20000104)
                {
                    return;
                }
                next_loading_state(is_cpu);
            }
            ApplyBuff => {
                if buff::is_buffable(module_accessor) {
                    if !buff::handle_buffs(module_accessor) {
                        return;
                    }
                    buff::restart_buff(module_accessor);
                }
                next_loading_state(is_cpu);
            }
            ApplyDamage => {
                if !is_cpu {
                    match read(&MENU).save_damage_player {
                        SaveDamage::SAVED => {
                            set_damage(module_accessor, save_state.percent);
                        }
                        SaveDamage::RANDOM => {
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

                if let Some(steve_state) = save_state.steve_state {
                    steve::load_steve_state(module_accessor, steve_state);
                }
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
                if read(&LOADING_STATE_PLAYER) != Finalize || read(&LOADING_STATE_CPU) != Finalize {
                    return;
                }
                let cpu_boma = &mut *try_get_module_accessor(FighterId::CPU)
                    .expect("Could not get CPU module accessor in save state finalization");
                SoundModule::play_se_no3d(
                    cpu_boma,
                    Hash40::new("se_system_position_reset"),
                    true,
                    true,
                );
                let menu = read(&MENU);
                if menu.record_trigger.contains(&RecordTrigger::SAVESTATE) {
                    input_record::lockout_record();
                } else if read(&SAVE_STATE_SLOTS).player[read(&SLOT_TO_LOAD)].situation_kind
                    != SITUATION_KIND_CLIFF
                {
                    if let Some(slot) = menu.save_state_playback.get_random().into_idx() {
                        input_record::playback(Some(slot));
                    }
                }
                assign(&LOADING_STATE_PLAYER, NoAction);
                assign(&LOADING_STATE_CPU, NoAction);
                return;
            }
            NoAction => {
                return;
            }
        }
    }
}

unsafe fn process_nana_load(module_accessor: &mut app::BattleObjectModuleAccessor) {
    let is_cpu = is_operation_cpu(module_accessor);
    let loading_state = if is_cpu {
        read_clone(&LOADING_STATE_CPU)
    } else {
        read_clone(&LOADING_STATE_PLAYER)
    };
    if loading_state != NanaPosMove {
        return;
    }
    if is_dead(module_accessor) {
        return;
    }

    let slot_to_load = read(&SLOT_TO_LOAD);
    let save_state = if is_cpu {
        read(&SAVE_STATE_SLOTS).cpu[slot_to_load]
    } else {
        read(&SAVE_STATE_SLOTS).player[slot_to_load]
    };
    move_to_saved_position(module_accessor, save_state);
    next_loading_state(is_cpu);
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
    let slots = read(&SAVE_STATE_SLOTS);
    let slot = read(&SLOT_TO_LOAD);
    if is_operation_cpu(module_accessor) {
        slots.cpu[slot].charge
    } else {
        slots.player[slot].charge
    }
}

pub fn end_copy_ability(module_accessor: &mut app::BattleObjectModuleAccessor) {
    let is_cpu = is_operation_cpu(module_accessor);
    let state = if is_cpu {
        read(&LOADING_STATE_CPU)
    } else {
        read(&LOADING_STATE_PLAYER)
    };
    if state == WaitForCopyAbility {
        next_loading_state(is_cpu);
    }
}

pub unsafe fn get_state_pokemon(
    ptrainer_module_accessor: &mut app::BattleObjectModuleAccessor,
) -> u32 {
    let pokemon_module_accessor = ptrainer::get_pokemon_module_accessor(ptrainer_module_accessor);
    let cpu_module_accessor = try_get_module_accessor(FighterId::CPU)
        .expect("Could not get CPU module accessor in get_state_pokemon");
    let slots = read(&SAVE_STATE_SLOTS);
    let slot = read(&SLOT_TO_LOAD);
    let fighter_kind = if ptr::eq(pokemon_module_accessor, cpu_module_accessor) {
        slots.cpu[slot].fighter_kind
    } else {
        slots.player[slot].fighter_kind
    };
    (fighter_kind - *FIGHTER_KIND_PZENIGAME) as u32
}

unsafe fn on_ptrainer_death(module_accessor: &mut app::BattleObjectModuleAccessor) {
    if !is_ptrainer(module_accessor) {
        return;
    }
    let ptrainer_module_accessor = ptrainer::get_ptrainer_module_accessor(module_accessor);
    WorkModule::off_flag(
        ptrainer_module_accessor,
        *WEAPON_PTRAINER_PTRAINER_INSTANCE_WORK_ID_FLAG_ENABLE_CHANGE_POKEMON,
    );
    MotionModule::set_rate(ptrainer_module_accessor, 1000.0);
    if let Some(masterball) = ptrainer::get_ptrainer_mball_module_accessor(ptrainer_module_accessor)
    {
        MotionModule::set_rate(masterball, 1000.0);
        ArticleModule::set_visibility_whole(
            ptrainer_module_accessor,
            *WEAPON_PTRAINER_PTRAINER_GENERATE_ARTICLE_MBALL,
            false,
            app::ArticleOperationTarget(*ARTICLE_OPE_TARGET_ALL),
        );
    }
}

unsafe fn on_death(fighter_kind: i32, module_accessor: &mut app::BattleObjectModuleAccessor) {
    SoundModule::stop_all_sound(module_accessor);
    for article_idx in 0..=0x25 {
        if ARTICLE_ALLOWLIST
            .iter()
            .any(|allowed| allowed.0 == fighter_kind && allowed.1 == article_idx)
        {
            continue;
        }
        if ArticleModule::is_exist(module_accessor, article_idx) {
            let article = ArticleModule::get_article(module_accessor, article_idx);
            let object_id = Article::get_battle_object_id(article);
            ArticleModule::remove_exist_object_id(module_accessor, object_id as u32);
        }
    }
    let item_mgr = *(read(&ITEM_MANAGER_ADDR) as *mut *mut app::ItemManager);
    for item_idx in 0..ItemManager::get_num_of_active_item_all(item_mgr) {
        let item = ItemManager::get_active_item(item_mgr, item_idx);
        if item != 0 {
            let object_id = app::lua_bind::Item::get_battle_object_id(item as *mut Item);
            ItemManager::remove_item_from_id(item_mgr, object_id as u32);
        }
    }
    MotionAnimcmdModule::set_sleep(module_accessor, true);
    SoundModule::pause_se_all(module_accessor, true);
    ControlModule::stop_rumble(module_accessor, true);
    SoundModule::stop_all_sound(module_accessor);
    SlowModule::clear_whole(module_accessor);
    CameraModule::zoom_out(module_accessor, 0);
    EffectModule::kill_kind(
        module_accessor,
        Hash40::new("sys_bg_criticalhit"),
        false,
        false,
    );
    EffectModule::remove_screen(module_accessor, Hash40::new("bg_criticalhit"), 0);
    for quake_kind in *CAMERA_QUAKE_KIND_NONE..=*CAMERA_QUAKE_KIND_MAX {
        CameraModule::stop_quake(module_accessor, quake_kind);
    }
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

unsafe fn saved_position(save_state: SavedState) -> Vector3f {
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
    pos
}

unsafe fn move_to_saved_position(
    module_accessor: &mut app::BattleObjectModuleAccessor,
    save_state: SavedState,
) {
    SoundModule::stop_all_sound(module_accessor);
    MotionAnimcmdModule::set_sleep(module_accessor, false);
    SoundModule::pause_se_all(module_accessor, false);
    ControlModule::stop_rumble(module_accessor, false);
    KineticModule::clear_speed_all(module_accessor);
    let pos = saved_position(save_state);
    PostureModule::set_pos(module_accessor, &pos);
    PostureModule::set_lr(module_accessor, read(&MIRROR_STATE) * save_state.lr);
    correct_status(module_accessor, save_state.situation_kind);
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

unsafe fn create_save_state() {
    assign(&MIRROR_STATE, 1.0);
    let save_slot_to_save = read(&MENU).save_slot_to_save;
    let idx = save_slot_to_save.into_idx().unwrap_or(0);
    notifications::clear_notification("Save State");
    notifications::notification(
        "Save State".to_string(),
        format!("Saved Slot {}", idx + 1),
        120,
    );
    info!("Saving save state slot {}...", idx + 1);
    let player_boma =
        &mut *try_get_module_accessor(FighterId::Player).expect("Could not get player_boma!");
    let cpu_boma = &mut *try_get_module_accessor(FighterId::CPU).expect("Could not get cpu_boma!");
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
