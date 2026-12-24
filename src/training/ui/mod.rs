#![allow(clippy::mut_from_ref)]
#[cfg(feature = "layout_arc_from_file")]
use byte_unit::MEBIBYTE;
use sarc::SarcFile;
use skyline::nn::ui2d::*;
use smash::ui2d::{SmashPane, SmashTextBox};
use training_mod_consts::{OnOff, MENU};

use crate::common::menu::QUICK_MENU_ACTIVE;
use crate::common::offsets::{OFFSET_DRAW, OFFSET_LAYOUT_ANIMATE, OFFSET_LAYOUT_ARC_MALLOC};
use crate::common::{is_ready_go, is_training_mode};
#[cfg(feature = "layout_arc_from_file")]
use crate::consts::LAYOUT_ARC_PATH;
use crate::training::frame_counter;
use training_mod_sync::*;

mod damage;
mod display;
mod input_log;
pub mod menu;
pub mod notifications;

pub unsafe fn set_icon_text(pane: &mut TextBox, icons: &[u16]) {
    pane.set_text_string("");

    let it = pane.text_buf as *mut u16;
    pane.text_len = icons.len() as u16;
    for (idx, icon) in icons.iter().enumerate() {
        *(it.add(idx)) = *icon;
    }

    // Add nullptr at end to be sure
    *(it.add(icons.len())) = 0x0;
}

pub fn fade_out(pane: &mut Pane, current_frame: u32, total_frames: u32) {
    if current_frame >= total_frames {
        pane.alpha = 255;
        pane.global_alpha = 255;
    } else if current_frame > 0 {
        // Logarithmic fade out
        let alpha = ((255.0 / (total_frames as f32 + 1.0).log10())
            * (current_frame as f32 + 1.0).log10()) as u8;
        pane.alpha = alpha;
        pane.global_alpha = alpha;

        // Linear fade out
        // let alpha = ((current_frame as f32 / 100.0) * 255.0) as u8;
        // pane.alpha = alpha;
        // pane.global_alpha = alpha;
    } else {
        pane.alpha = 0;
        pane.global_alpha = 0;
    }
}

#[skyline::hook(offset = *OFFSET_DRAW)]
pub unsafe fn handle_draw(layout: *mut Layout, draw_info: u64, cmd_buffer: u64) {
    let layout_name = skyline::from_c_str((*layout).layout_name);
    let root_pane = &mut *(*layout).root_pane;

    // Set HUD to invisible if HUD is toggled off
    if is_training_mode()
        && is_ready_go()
        && [
            "info_playercursor",
            "info_playercursor_item",
            "info_melee",
            "info_radar_a",
            "info_radar_b",
        ]
        .contains(&layout_name.as_str())
    {
        // InfluencedAlpha means "Should my children panes' alpha be influenced by mine, as the parent?"
        root_pane.flags |= 1 << PaneFlag::InfluencedAlpha as u8;
        root_pane.set_visible(read(&MENU).hud == OnOff::ON && !read(&QUICK_MENU_ACTIVE));
    }

    damage::draw(root_pane, &layout_name);

    if layout_name == "info_training" {
        frame_counter::tick_real();
        input_log::draw(root_pane);
        display::draw(root_pane);
        super::frame_meter::draw(root_pane);
        menu::draw(root_pane);
    }

    original!()(layout, draw_info, cmd_buffer);
}

/// The game's own Training Mode menu has 88 option parts using this layout. The game animates them every frame,
/// even while the menu is closed. None of the modpack's own layouts use this name.
const VANILLA_MENU_OPTION_LAYOUT: &[u8] = b"info_training_btn0_03_itemsw";

/// Called once per frame for every layout, including the parts inside other layouts, to advance its animations.
/// Skips the vanilla menu's options while that menu is closed. They carry on from where they were when it opens.
#[skyline::hook(offset = *OFFSET_LAYOUT_ANIMATE)]
pub unsafe fn handle_layout_animate(layout: *mut Layout, step: f32) {
    let layout_name = std::ffi::CStr::from_ptr((*layout).layout_name as *const _).to_bytes();
    if layout_name == VANILLA_MENU_OPTION_LAYOUT
        && is_training_mode()
        && !read(&menu::VANILLA_MENU_ACTIVE)
    {
        return;
    }

    original!()(layout, step)
}

// Allocate a static amount of memory that Smash isn't allowed to deallocate,
// in order for us to be able to swap the 'layout.arc' with the current
// version of the file in between loads of training mode.
#[cfg(feature = "layout_arc_from_file")]
const LAYOUT_ARC_SIZE: usize = (5 * MEBIBYTE) as usize;
#[cfg(feature = "layout_arc_from_file")]
static mut LAYOUT_ARC: &mut [u8; LAYOUT_ARC_SIZE] = &mut [0u8; LAYOUT_ARC_SIZE];

/// We are editing the info_training/layout.arc and replacing the original file with our
/// modified version from `LAYOUT_ARC_PATH`
///
/// When we edit the layout we are doing two things.
///
/// 1. Creating a new BFLYT inside the layout.arc for whatever component we are making. For example,
/// the slider menu button.
///
/// 2. Adding a Parts pane to the info_training.bflyt with the "Part Name" matching the name of
/// our new BFLYT without the file extension (mimicking how it's done with native Parts panes)
///
/// # Warnings
/// When creating a BFLYT from an existing one we need to edit the names of the panes so that
/// the default animations no longer modify them.  Otherwise the game will override properties,
/// i.e. material colours, and we won't be able to control them properly.
///
/// Once we have the file edited and saved to the correct location we can access the pane
/// from the layout as we normally would in our Draw function
/// `(root_pane.find_pane_by_name_recursive("name_of_parts_pane")`.
///
/// # Usage
/// Now say I want to edit background colour of the button's label.
/// I would have to grab the parts pane and find the pane I want to modify on it, then I'd be able
/// to make the modifications as I normally would.
///
/// ```rust
/// let slider_button = root_pane.find_pane_by_name_recursive("name_of_parts_pane");
/// let label_bg = slider_button.find_pane_by_name_recursive("name_of_picture_pane");
///
/// let label_material = &mut *label_bg.as_picture().material;
///
/// label_material.set_white_res_color(LABEL_WHITE_SELECTED_COLOR);
/// label_material.set_black_res_color(LABEL_BLACK_SELECTED_COLOR);
/// ```
#[skyline::hook(offset = *OFFSET_LAYOUT_ARC_MALLOC, inline)]
unsafe fn handle_layout_arc_malloc(ctx: &mut skyline::hooks::InlineCtx) {
    if !is_training_mode() {
        return;
    }

    let decompressed_file = ctx.registers[21].x() as *const u8;
    let decompressed_size = ctx.registers[1].x() as usize;

    let layout_arc = SarcFile::read(std::slice::from_raw_parts(
        decompressed_file,
        decompressed_size,
    ))
    .expect("Could not read layout.arc SarcFile!");
    let training_layout = layout_arc.files.iter().find(|f| {
        f.name.is_some() && f.name.as_ref().unwrap() == &String::from("blyt/info_training.bflyt")
    });
    if training_layout.is_none() {
        return;
    }

    let inject_arc;
    let inject_arc_size: u64;

    #[cfg(feature = "layout_arc_from_file")]
    #[allow(static_mut_refs)]
    {
        let inject_arc_from_file =
            std::fs::read(LAYOUT_ARC_PATH).expect("Could not read layout.arc from file!");
        inject_arc_size = inject_arc_from_file.len() as u64;

        // Copy read file to global
        inject_arc_from_file
            .iter()
            .enumerate()
            .for_each(|(idx, byte)| LAYOUT_ARC[idx] = *byte);
        inject_arc = LAYOUT_ARC.as_ptr();
    }

    #[cfg(not(feature = "layout_arc_from_file"))]
    {
        include_flate::flate!(static INJECT_ARC_FROM_FILE: [u8] from "src/static/layout/layout.arc");

        inject_arc = INJECT_ARC_FROM_FILE.as_ptr();
        inject_arc_size = INJECT_ARC_FROM_FILE.len() as u64;
    }

    // Decompressed file pointer
    ctx.registers[21].set_x(inject_arc as u64);

    // Decompressed size is in each of these registers
    ctx.registers[1].set_x(inject_arc_size);
    ctx.registers[23].set_x(inject_arc_size);
    ctx.registers[24].set_x(inject_arc_size);
}

pub trait PaneExt {
    unsafe fn find_pane_by_name_recursive_expect(&self, name: &str) -> &mut Pane;
}

impl PaneExt for Pane {
    unsafe fn find_pane_by_name_recursive_expect(&self, name: &str) -> &mut Pane {
        self.find_pane_by_name_recursive(name)
            .unwrap_or_else(|| panic!("Could not find pane {}", name))
    }
}

pub fn init() {
    skyline::install_hooks!(handle_draw, handle_layout_animate, handle_layout_arc_malloc);
}
