//! Lead pip for the 180 mm guns (HighFleet Steam 1.163, Modloader v4).
//!
//! When the player's ship carries a working 180 mm gun, a small diamond around the ship shows where to aim to hit the
//! target. `battle` reads the ships, `ballistics` finds the direction, `pip` draws.
//!
//! The only hook is the entry of `BattleHud_DrawCombatMarkers`: hf_ally (its call), hf_elite_pilots (its end),
//! hf_visual_overhaul, hf_coop and hf_qol (calls inside it) use other places of it. Nothing in the game is changed.

mod ballistics;
mod battle;
mod entry_hook;
mod pip;

use std::{
    ffi::{c_char, CStr},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use patchy::PatchSession;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

highfleet_mod_api::export_logger!();

const IMAGE_BASE: usize = 0x1_4000_0000;
const CONFIG_PATH: &str = "Modloader/config/hf_lead_pip.json";

/// `BattleHud_DrawCombatMarkers(player ship)`: `mov rax,rsp; mov [rax+0x10],rbx`.
const HUD_PASS: usize = 0x1_4029_c5c0;
const HUD_PASS_BYTES: [u8; 7] = [0x48, 0x8b, 0xc4, 0x48, 0x89, 0x58, 0x10];
type HudPassFn = unsafe extern "win64" fn(usize, usize, usize, usize) -> usize;

static SUPPORTED: AtomicBool = AtomicBool::new(false);
static HUD_PASS_GATEWAY: AtomicUsize = AtomicUsize::new(0);
/// A panic while drawing turns the pip off instead of taking the game down.
static BROKEN: AtomicBool = AtomicBool::new(false);

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Config {
    enabled: bool,
    /// The game's calibre keys that get the pip: 25 = 180 mm (15 = 100, 20 = 130).
    calibre_keys: Vec<i32>,
    /// Distance from the ship's centre (pixels); the aim arrow is at 100.
    radius_px: f64,
    size: f64,
    opacity: f64,
    /// RRGGBB.
    colour: String,
    /// The same once the aim is right.
    colour_ready: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            calibre_keys: vec![25],
            radius_px: 112.0,
            size: 1.25,
            opacity: 0.9,
            colour: "ffffff".into(),
            colour_ready: "40ff60".into(),
        }
    }
}

fn read_config() -> Result<Config, String> {
    match std::fs::read_to_string(CONFIG_PATH) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let config = Config::default();
            let text = serde_json::to_string_pretty(&config).map_err(|error| error.to_string())?;
            std::fs::write(CONFIG_PATH, text).map_err(|error| error.to_string())?;
            Ok(config)
        }
        Err(error) => Err(error.to_string()),
    }
}

fn colour(text: &str, default: u32) -> u32 {
    let digits = text.trim_start_matches('#');
    u32::from_str_radix(digits, 16).ok().filter(|_| digits.len() == 6).unwrap_or_else(|| {
        log::warn!("hf_lead_pip: colour \"{text}\" is not RRGGBB; {default:06x} is used");
        default
    })
}

#[no_mangle]
unsafe extern "C" fn version(version: *const c_char) -> bool {
    if version.is_null() {
        return false;
    }
    // SAFETY: Modloader v4 passes a live NUL-terminated string.
    let supported = unsafe { CStr::from_ptr(version) }.to_bytes() == b"Steam 1.163";
    SUPPORTED.store(supported, Ordering::Relaxed);
    supported
}

#[no_mangle]
unsafe extern "C" fn init() -> bool {
    log::info!("hf_lead_pip v{}", env!("CARGO_PKG_VERSION"));
    // SAFETY: null asks for the main executable's module.
    if !SUPPORTED.load(Ordering::Relaxed) || unsafe { GetModuleHandleA(std::ptr::null()) } as usize != IMAGE_BASE {
        log::error!("hf_lead_pip: needs Steam 1.163; nothing installed");
        return false;
    }
    let config = match read_config() {
        Ok(config) => config,
        Err(error) => {
            log::error!("hf_lead_pip: {CONFIG_PATH}: {error}; nothing installed");
            return false;
        }
    };
    if !config.enabled {
        log::info!("hf_lead_pip: disabled in {CONFIG_PATH}");
        return true;
    }
    pip::configure(pip::Settings {
        colour: colour(&config.colour, 0xff_ffff),
        colour_ready: colour(&config.colour_ready, 0x40_ff60),
        calibres: config.calibre_keys,
        radius: config.radius_px.clamp(20.0, 500.0) as f32,
        size: config.size.clamp(0.5, 4.0) as f32,
        opacity: config.opacity.clamp(0.05, 1.0) as f32,
    });
    // SAFETY: loader initialisation, before any battle; the bytes are checked.
    match unsafe { install() } {
        Ok(()) => {
            log::info!("hf_lead_pip: installed");
            true
        }
        Err(error) => {
            log::error!("hf_lead_pip: not installed: {error}");
            false
        }
    }
}

unsafe fn install() -> Result<(), String> {
    let mut session = PatchSession::new();
    unsafe {
        let gateway = entry_hook::prepare_entry(&mut session, HUD_PASS, &HUD_PASS_BYTES, hud_pass as *const ())?;
        HUD_PASS_GATEWAY.store(gateway, Ordering::Relaxed);
        session.install_permanently().map_err(|error| error.to_string())?;
    }
    Ok(())
}

unsafe extern "win64" fn hud_pass(a: usize, b: usize, c: usize, d: usize) -> usize {
    // SAFETY: the gateway is the original function, same ABI.
    let result = unsafe {
        let original: HudPassFn = std::mem::transmute(HUD_PASS_GATEWAY.load(Ordering::Relaxed));
        original(a, b, c, d)
    };
    if !BROKEN.load(Ordering::Relaxed) && std::panic::catch_unwind(|| unsafe { pip::draw() }).is_err() {
        BROKEN.store(true, Ordering::Relaxed);
        log::error!("hf_lead_pip: internal error; the pip is off until the game restarts");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_config_is_the_default() {
        let shipped: serde_json::Value = serde_json::from_str(include_str!("../config/hf_lead_pip.json")).unwrap();
        assert_eq!(shipped, serde_json::to_value(Config::default()).unwrap());
    }
}
