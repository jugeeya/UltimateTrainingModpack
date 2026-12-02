use smash::app::lua_bind::WorkModule;
use smash::app::{sv_battle_object, utility, BattleObjectModuleAccessor};
use smash::lib::lua_const::{
    BATTLE_OBJECT_ID_INVALID, FIGHTER_KIND_NANA, FIGHTER_KIND_POPO,
    FIGHTER_POPO_INSTANCE_WORK_ID_INT_PARTNER_OBJECT_ID,
};

pub fn is_nana(module_accessor: &mut BattleObjectModuleAccessor) -> bool {
    unsafe { utility::get_kind(module_accessor) == *FIGHTER_KIND_NANA }
}

pub fn is_popo(module_accessor: &mut BattleObjectModuleAccessor) -> bool {
    unsafe { utility::get_kind(module_accessor) == *FIGHTER_KIND_POPO }
}

pub fn is_icies(module_accessor: &mut BattleObjectModuleAccessor) -> bool {
    is_popo(module_accessor) || is_nana(module_accessor)
}

pub unsafe fn try_get_nana_boma(
    module_accessor: &mut BattleObjectModuleAccessor,
) -> Option<*mut BattleObjectModuleAccessor> {
    if is_popo(module_accessor) {
        let nana_battle_object_id = WorkModule::get_int(
            module_accessor,
            *FIGHTER_POPO_INSTANCE_WORK_ID_INT_PARTNER_OBJECT_ID,
        );
        let nana_battle_object_id = nana_battle_object_id as u32;
        if nana_battle_object_id == *BATTLE_OBJECT_ID_INVALID as u32
            || !sv_battle_object::is_active(nana_battle_object_id)
        {
            return None;
        }
        let nana_boma = sv_battle_object::module_accessor(nana_battle_object_id);
        if nana_boma.is_null() || utility::get_kind(&mut *nana_boma) != *FIGHTER_KIND_NANA {
            return None;
        }
        Some(nana_boma)
    } else {
        None
    }
}
