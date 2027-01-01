//! The pip: a small diamond around the player's ship, just outside the aim arrow, in the direction to shoot in.
//! Turn the arrow onto it and fire.
//!
//! * hollow = turn towards it; full, in the other colour = the aim is right;
//! * faint = the shell would disappear before it reaches the target.
//!
//! The arrow is drawn 100 pixels from the ship (`BattleHud_DrawCombatMarkers`), at the angle of the aim: same centre,
//! same angle here.

use std::{
    cell::RefCell,
    sync::{atomic::{AtomicI32, Ordering}, OnceLock},
    time::Instant,
};

use crate::{
    ballistics::{self, Vec2},
    battle::{self, PLAYERS},
};

const HUD_ENABLED: usize = 0x1_43a1_1961;
/// `(point, absolute, zoom)`, then rounding to a pixel.
const WORLD_TO_SCREEN: usize = 0x1_401a_dfc0;
const FLOOR_POINT: usize = 0x1_402e_51c0;
/// `Gfx_DrawWorldLine(from, to, width, argb, blend, already on screen, z, argb2 (1 = same), extra)`.
const DRAW_LINE: usize = 0x1_4024_8ba0;

const LINE: f32 = 2.0;
/// Time constant of the pip's movement (s): hides the small jolts of recoil and collisions.
const SMOOTH: f32 = 0.04;
/// The aim is right within this share of the target's radius, and never tighter or looser than this (radians).
const HIT_SHARE: f32 = 0.5;
const TIGHTEST: f32 = 0.013;
const LOOSEST: f32 = 0.10;
const OUT_OF_RANGE: f32 = 0.35;

pub struct Settings {
    pub calibres: Vec<i32>,
    pub radius: f32,
    pub size: f32,
    pub opacity: f32,
    pub colour: u32,
    pub colour_ready: u32,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();
/// Last ammo logged (one line per change).
static LOGGED: AtomicI32 = AtomicI32::new(-1);

#[derive(Clone, Copy)]
struct Shown {
    target: usize,
    angle: f32,
    at: Instant,
}

thread_local! {
    static SHOWN: RefCell<[Option<Shown>; PLAYERS]> = const { RefCell::new([None; PLAYERS]) };
}

pub fn configure(settings: Settings) {
    let _ = SETTINGS.set(settings);
}

/// Screen angle of a direction: 0 = up, clockwise, like the game's arrow.
fn angle_of([x, y]: Vec2) -> f32 {
    x.atan2(-y)
}

fn wrap(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

fn follow(before: Option<Shown>, target: usize, angle: f32, now: Instant) -> Shown {
    let angle = match before {
        Some(b) if b.target == target => {
            let dt = now.saturating_duration_since(b.at).as_secs_f32();
            wrap(b.angle + wrap(angle - b.angle) * (1.0 - (-dt / SMOOTH).exp()))
        }
        _ => angle,
    };
    Shown { target, angle, at: now }
}

/// How far off the aim may be and still hit.
fn tolerance(radius: f32, distance: f32) -> f32 {
    (HIT_SHARE * radius / distance.max(1.0)).atan().clamp(TIGHTEST, LOOSEST)
}

/// Runs after the game's battle HUD pass.
///
/// # Safety
/// Game thread, from the HUD pass, which owns the battle camera.
pub unsafe fn draw() {
    let Some(s) = SETTINGS.get() else { return };
    if unsafe { (HUD_ENABLED as *const u8).read() } == 0 {
        return;
    }
    for (n, ship) in unsafe { battle::players() }.into_iter().enumerate() {
        let shown = ship.and_then(|ship| unsafe { draw_for(s, n, ship) });
        SHOWN.with_borrow_mut(|all| all[n] = shown);
    }
}

unsafe fn draw_for(s: &Settings, n: usize, ship: usize) -> Option<Shown> {
    let guns = unsafe { battle::guns(ship, &s.calibres) }?;
    let target = unsafe { battle::target(ship) }?;
    let way = [target.centre[0] - guns.origin[0], target.centre[1] - guns.origin[1]];
    let solution = ballistics::solve(way, target.velocity, guns.velocity, guns.shell)?;
    if LOGGED.swap(guns.ammo, Ordering::Relaxed) != guns.ammo {
        log::info!(
            "hf_lead_pip: ammo {} (speed {}, drag {}, life {} s), target {:.0} u away, flight {:.2} s",
            guns.ammo, guns.shell.speed, guns.shell.drag, guns.shell.life, way[0].hypot(way[1]), solution.flight
        );
    }
    let before = SHOWN.with_borrow(|all| all[n]);
    let shown = follow(before, target.ship, angle_of(solution.aim), Instant::now());

    let off = wrap(unsafe { battle::aim_angle(ship) } - shown.angle).abs();
    let ready = solution.in_range && off <= tolerance(target.radius, way[0].hypot(way[1]));

    let mut centre = unsafe { battle::centre(ship) }?;
    // SAFETY: the game's own projection, as its HUD pass calls it.
    unsafe {
        let to_screen: unsafe extern "win64" fn(*mut Vec2, u8, f32) = std::mem::transmute(WORLD_TO_SCREEN);
        let floor: unsafe extern "win64" fn(*mut Vec2) = std::mem::transmute(FLOOR_POINT);
        to_screen(&mut centre, 0, 1.0);
        floor(&mut centre);
    }
    let opacity = s.opacity * if solution.in_range { 1.0 } else { OUT_OF_RANGE };
    let argb = ((opacity * 255.0).round() as u32) << 24 | if ready { s.colour_ready } else { s.colour };
    let place = |along: f32, across: f32| place(centre, shown.angle, s.radius + along * s.size, across * s.size);
    let corners = [place(6.0, 0.0), place(0.0, 5.0), place(-6.0, 0.0), place(0.0, -5.0)];
    for i in 0..4 {
        unsafe { line(corners[i], corners[(i + 1) % 4], LINE, argb) };
    }
    if ready {
        unsafe { line(place(3.0, 0.0), place(-3.0, 0.0), 5.0 * s.size, argb) };
    }
    Some(shown)
}

/// Point `out` pixels from the ship along `angle`, and `across` to its right.
fn place(centre: Vec2, angle: f32, out: f32, across: f32) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    [centre[0] + out * sin + across * cos, centre[1] - out * cos + across * sin]
}

unsafe fn line(from: Vec2, to: Vec2, width: f32, argb: u32) {
    type DrawLine = unsafe extern "win64" fn(u64, u64, f32, u32, u32, u8, f32, u32, f32);
    let pack = |[x, y]: Vec2| x.to_bits() as u64 | (y.to_bits() as u64) << 32;
    // SAFETY: the game's own line primitive. 3 = flat colour with ordinary transparency.
    unsafe {
        let draw: DrawLine = std::mem::transmute(DRAW_LINE);
        draw(pack(from), pack(to), width, argb, 3, 1, 0.0, 1, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sits_in_the_direction_of_the_aim() {
        for aim in [[1.0, 0.0], [0.0, -1.0], [-0.6, 0.8], [0.8, -0.6]] {
            let p = place([500.0, 400.0], angle_of(aim), 112.0, 0.0);
            assert!((p[0] - 500.0 - 112.0 * aim[0]).abs() < 0.01 && (p[1] - 400.0 - 112.0 * aim[1]).abs() < 0.01);
        }
    }

    #[test]
    fn follows_smoothly_and_jumps_to_a_new_target() {
        let start = Instant::now();
        let a = follow(None, 1, 3.1, start);
        assert_eq!(a.angle, 3.1);
        // Across +-180 degrees: the short way round.
        let b = follow(Some(a), 1, -3.1, start + Duration::from_millis(16));
        assert!(wrap(b.angle - 3.1) > 0.0 && wrap(b.angle - 3.1) < 0.0832);
        let c = follow(Some(b), 1, -3.1, start + Duration::from_millis(500));
        assert!(wrap(c.angle + 3.1).abs() < 1e-3);
        assert_eq!(follow(Some(c), 2, 1.0, start + Duration::from_millis(501)).angle, 1.0);
    }

    #[test]
    fn tolerance_shrinks_with_distance() {
        assert!(tolerance(80.0, 600.0) > tolerance(80.0, 1200.0));
        assert_eq!(tolerance(0.0, 1000.0), TIGHTEST);
        assert_eq!(tolerance(500.0, 100.0), LOOSEST);
    }
}
