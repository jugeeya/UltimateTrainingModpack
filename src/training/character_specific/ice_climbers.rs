use smash::app::lua_bind::WorkModule;
use smash::app::{utility, BattleObjectModuleAccessor, sv_battle_object};
use smash::lib::lua_const::{FIGHTER_KIND_NANA, FIGHTER_KIND_POPO, FIGHTER_POPO_INSTANCE_WORK_ID_INT_PARTNER_OBJECT_ID};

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
        Some(sv_battle_object::module_accessor(nana_battle_object_id as u32))
    } else {
        None
    }
}
