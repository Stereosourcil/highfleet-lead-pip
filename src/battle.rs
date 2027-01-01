//! What the pip needs from the battle: the players' ships, their big guns, their target. Read only.

use crate::ballistics::{Shell, Vec2};

const GET_PROFILE: usize = 0x1_4029_2a90;
const PROFILE_PLAYERS: usize = 0x50; // + n * 0x18: Creature*
const PROFILE_COUNT: usize = 0xa8; // i32
pub const PLAYERS: usize = 2;
/// Vector of every ship: stride LINK, ship at +8.
const SHIPS: usize = 0x1_43fa_a5d8;
const MAX_SHIPS: usize = 256;

const LINK: usize = 0x18;
const LINK_TARGET: usize = 8;
const NODE_CODE: usize = 0x28; // u8: & 0xf = 0xf for a body, & 0x2f = 0x2f for a ship
const NODE_STATE: usize = 0x48; // i32: 0 = gone
const NODE_MASTER: usize = 0x88;
const NODE_OWNER: usize = 0xb8;
const BODY_VELOCITY: usize = 0x130;
const SHIP_SIDE: usize = 0xad4; // f32: < 0 = enemy
const SHIP_TARGET: usize = 0xb00; // locked ship
const SHIP_AIM: usize = 0xbb4; // f32: angle on the screen, 0 = up, clockwise (`Input_UpdateMouseAim` 0x14018b310)
const SHIP_DRIVER: usize = 0xbdc; // i32: 6, 7 = dead
const SHIP_GUNS: [usize; 2] = [0x13a8, 0x13c0]; // vectors of links
const MAX_GUNS: usize = 256;
const SHIP_CENTRE: usize = 0x1840;
const SHIP_RADIUS: usize = 0x1850;
const GUN_AMMO: usize = 0x850; // i32: index in the ammo table
/// `Node_GetWorldPosition(body, out)`.
const WORLD_POSITION: usize = 0x1_4004_8b60;

const AMMO_LIST: usize = 0x1_43a1_3be0; // begin, end
const AMMO_SIZE: usize = 0x188;
const AMMO_CALIBRE: usize = 0x154; // i32
const AMMO_SPEED: usize = 0x158;
const AMMO_DRAG: usize = 0x15c;
const AMMO_PIERCING: usize = 0x164;
const AMMO_LIFE: usize = 0x16c;
/// `movaps xmm1, xmm10`: piercing shells live 1 second. hf_qol can remove it (`enable_unblocked_ttl`).
const PIERCING_LIFE: usize = 0x1_4005_2af2;

unsafe fn read<T: Copy>(address: usize) -> T {
    unsafe { (address as *const T).read_unaligned() }
}

fn plausible(p: usize) -> bool {
    (0x1_0000..0x7fff_ffff_0000).contains(&p) && p.is_multiple_of(8)
}

unsafe fn point(address: usize) -> Option<Vec2> {
    let p = unsafe { read::<Vec2>(address) };
    p.iter().all(|c| c.is_finite()).then_some(p)
}

unsafe fn alive(ship: usize) -> bool {
    unsafe {
        plausible(ship)
            && read::<u8>(ship + NODE_CODE) & 0x2f == 0x2f
            && read::<i32>(ship + NODE_STATE) != 0
            && !matches!(read::<i32>(ship + SHIP_DRIVER), 6 | 7)
    }
}

/// The targets of the links in the vector at `vector`.
unsafe fn links(vector: usize, most: usize) -> impl Iterator<Item = usize> {
    let (begin, end) = unsafe { (read::<usize>(vector), read::<usize>(vector + 8)) };
    let sane = plausible(begin) && end >= begin && (end - begin) % LINK == 0 && (end - begin) / LINK <= most;
    let end = if sane { end } else { begin };
    (begin..end).step_by(LINK).map(|link| unsafe { read::<usize>(link + LINK_TARGET) })
}

/// The players' ships still flying (one, or two with hf_coop).
///
/// # Safety
/// Game thread, during a battle; the same goes for the other functions here.
pub unsafe fn players() -> [Option<usize>; PLAYERS] {
    unsafe {
        let get: unsafe extern "win64" fn() -> usize = std::mem::transmute(GET_PROFILE);
        let profile = get();
        if !plausible(profile) {
            return [None; PLAYERS];
        }
        let count = read::<i32>(profile + PROFILE_COUNT).clamp(1, PLAYERS as i32) as usize;
        std::array::from_fn(|n| {
            let ship = if n < count { read::<usize>(profile + PROFILE_PLAYERS + n * LINK) } else { 0 };
            alive(ship).then_some(ship)
        })
    }
}

pub unsafe fn centre(ship: usize) -> Option<Vec2> {
    unsafe { point(ship + SHIP_CENTRE) }
}

/// Where the player aims (every gun follows it).
pub unsafe fn aim_angle(ship: usize) -> f32 {
    unsafe { read::<f32>(ship + SHIP_AIM) }
}

/// Velocity of the body that carries `node`.
unsafe fn velocity(mut node: usize) -> Option<Vec2> {
    for _ in 0..64 {
        let master = unsafe { read::<usize>(node + NODE_MASTER) };
        if !plausible(master) || unsafe { read::<u8>(master + NODE_CODE) } & 0xf != 0xf {
            return unsafe { point(node + BODY_VELOCITY) };
        }
        node = master;
    }
    None
}

pub struct Guns {
    /// Middle of the guns.
    pub origin: Vec2,
    pub velocity: Vec2,
    pub shell: Shell,
    pub ammo: i32,
}

/// Record of a gun's ammo when its calibre is wanted.
unsafe fn ammo_record(gun: usize, calibres: &[i32]) -> Option<(i32, usize)> {
    let (begin, end) = unsafe { (read::<usize>(AMMO_LIST), read::<usize>(AMMO_LIST + 8)) };
    let index = unsafe { read::<i32>(gun + GUN_AMMO) };
    if !plausible(begin) || end <= begin || index < 0 || index as usize >= (end - begin) / AMMO_SIZE {
        return None;
    }
    let record = begin + index as usize * AMMO_SIZE;
    calibres.contains(&unsafe { read::<i32>(record + AMMO_CALIBRE) }).then_some((index, record))
}

/// The ship's working guns of the wanted calibres that hold the same shells as the first one.
pub unsafe fn guns(ship: usize, calibres: &[i32]) -> Option<Guns> {
    let mut found: Option<(i32, usize, usize)> = None;
    let (mut sum, mut count) = ([0.0f32; 2], 0);
    for gun in SHIP_GUNS.into_iter().flat_map(|group| unsafe { links(ship + group, MAX_GUNS) }) {
        if !plausible(gun) || unsafe { read::<i32>(gun + NODE_STATE) == 0 || read::<usize>(gun + NODE_OWNER) != ship } {
            continue;
        }
        let Some((ammo, record)) = (unsafe { ammo_record(gun, calibres) }) else { continue };
        if found.get_or_insert((ammo, record, gun)).0 != ammo {
            continue;
        }
        let mut at = [f32::NAN; 2];
        // SAFETY: a live gun of the ship; the game's own getter, called the same way by the HUD pass.
        unsafe {
            let position: unsafe extern "win64" fn(usize, *mut Vec2) -> *mut Vec2 = std::mem::transmute(WORLD_POSITION);
            position(gun, &mut at);
        }
        if at.iter().all(|c| c.is_finite()) {
            sum = [sum[0] + at[0], sum[1] + at[1]];
            count += 1;
        }
    }
    let (ammo, record, gun) = found.filter(|_| count > 0)?;
    unsafe {
        let shortened = read::<f32>(record + AMMO_PIERCING) != 0.0 && read::<[u8; 4]>(PIERCING_LIFE) != [0x90; 4];
        let shell = Shell {
            speed: read(record + AMMO_SPEED),
            drag: read(record + AMMO_DRAG),
            life: if shortened { 1.0 } else { read(record + AMMO_LIFE) },
        };
        let origin = sum.map(|c| c / count as f32);
        Some(Guns { origin, velocity: velocity(gun)?, shell, ammo })
    }
}

#[derive(Clone, Copy)]
pub struct Target {
    pub ship: usize,
    pub centre: Vec2,
    pub velocity: Vec2,
    pub radius: f32,
}

/// The ship the player has locked, else the nearest enemy.
pub unsafe fn target(ship: usize) -> Option<Target> {
    unsafe {
        let locked = read::<usize>(ship + SHIP_TARGET);
        let chosen = if locked != ship && alive(locked) {
            locked
        } else {
            let from = centre(ship)?;
            let distance = |to: Vec2| (to[0] - from[0]).hypot(to[1] - from[1]);
            links(SHIPS, MAX_SHIPS)
                .filter(|&other| alive(other) && read::<f32>(other + SHIP_SIDE) < 0.0)
                .filter_map(|other| centre(other).map(|at| (other, distance(at))))
                .min_by(|a, b| a.1.total_cmp(&b.1))?
                .0
        };
        let radius = read::<f32>(chosen + SHIP_RADIUS);
        Some(Target { ship: chosen, centre: centre(chosen)?, velocity: velocity(chosen)?, radius: if radius.is_finite() { radius } else { 0.0 } })
    }
}
