use smash::app::{utility, BattleObjectModuleAccessor};
use smash::lib::lua_const::{FIGHTER_KIND_NANA, FIGHTER_KIND_POPO};

pub fn is_nana(module_accessor: &mut BattleObjectModuleAccessor) -> bool {
    unsafe { utility::get_kind(module_accessor) == *FIGHTER_KIND_NANA }
}

pub fn is_popo(module_accessor: &mut BattleObjectModuleAccessor) -> bool {
    unsafe { utility::get_kind(module_accessor) == *FIGHTER_KIND_POPO }
}

pub fn is_icies(module_accessor: &mut BattleObjectModuleAccessor) -> bool {
    is_popo(module_accessor) || is_nana(module_accessor)
}
