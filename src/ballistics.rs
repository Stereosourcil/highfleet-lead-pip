//! Where to point a gun so that its shell meets a moving target.
//!
//! The shell is flown step by step exactly as the game does it (Steam 1.163):
//! * `FireShell` 0x1400300d0: starts 10 units in front of the gun;
//! * `Body_InitializeCannonShell` 0x140052a80: gun's own velocity + aim * speed * random(0.98, 1.2);
//! * `Body_PreStepUpdate` 0x14001d440: air drag, force = drag * 1.29 * 0.5 * v^2;
//! * `b2Island_Solve` 0x140323be0: 0.02 s steps, gravity 9.82, damping 0.05, at most 40 units per step.
//!
//! World axes: x to the right, y down.

const STEP: f32 = 0.02;
const GRAVITY: f32 = 9.82;
const DAMPING: f32 = 0.05;
const MAX_SPEED: f32 = 2000.0;
const MUZZLE: f32 = 10.0;
/// Middle of the game's random launch speed factor (0.98 to 1.2).
const SPEED_FACTOR: f32 = 1.09;
/// 1.29 * 0.5 / mass of a 180 mm shell. `CreateShell` 0x14004edd0 makes it a triangle of diameter 0.375 and
/// density 6666.67; mass = area * smaller side * density = 85.6.
const DRAG_FACTOR: f32 = 1.29 * 0.5 / 85.6;
/// Longer flights are not worth aiming at: the target has turned long before.
const MAX_FLIGHT: f32 = 14.0;
const PASSES: usize = 24;
/// Good enough (units).
const PRECISION: f32 = 0.5;

pub type Vec2 = [f32; 2];

#[derive(Clone, Copy, Debug)]
pub struct Shell {
    /// Muzzle speed of the ammo table, before the random factor.
    pub speed: f32,
    pub drag: f32,
    /// Seconds before it disappears.
    pub life: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Solution {
    /// Unit vector to aim along.
    pub aim: Vec2,
    pub flight: f32,
    /// The shell lives long enough to get there.
    pub in_range: bool,
}

fn length([x, y]: Vec2) -> f32 {
    x.hypot(y)
}

fn unit(v: Vec2) -> Option<Vec2> {
    let l = length(v);
    (l.is_finite() && l > 1e-3).then(|| [v[0] / l, v[1] / l])
}

/// One physics step.
fn step(p: &mut Vec2, v: &mut Vec2, drag: f32) {
    let brake = drag * DRAG_FACTOR * length(*v);
    let pull = [-brake * v[0], GRAVITY - brake * v[1]];
    for i in 0..2 {
        v[i] = (v[i] + pull[i] * STEP) * (1.0 - DAMPING * STEP);
    }
    let speed = length(*v);
    if speed > MAX_SPEED {
        *v = v.map(|c| c * MAX_SPEED / speed);
    }
    for i in 0..2 {
        p[i] += v[i] * STEP;
    }
}

/// Shot along `aim`: when the shell is as far from the gun as the target is, (shell, target, time).
fn fly(aim: Vec2, shell: Shell, own: Vec2, target: Vec2, moving: Vec2) -> Option<(Vec2, Vec2, f32)> {
    let speed = shell.speed * SPEED_FACTOR;
    let mut p = aim.map(|c| c * MUZZLE);
    let mut v = [own[0] + aim[0] * speed, own[1] + aim[1] * speed];
    let gap = |p: Vec2, t: f32| length([target[0] + moving[0] * t, target[1] + moving[1] * t]) - length(p);
    let mut before = gap(p, 0.0);
    if before <= 0.0 {
        return None;
    }
    for n in 0..(MAX_FLIGHT / STEP) as usize {
        let (from, t) = (p, n as f32 * STEP);
        step(&mut p, &mut v, shell.drag);
        let after = gap(p, t + STEP);
        if after <= 0.0 {
            let part = before / (before - after);
            let t = t + part * STEP;
            let hit = [from[0] + (p[0] - from[0]) * part, from[1] + (p[1] - from[1]) * part];
            return Some((hit, [target[0] + moving[0] * t, target[1] + moving[1] * t], t));
        }
        before = after;
    }
    None
}

/// `target` = target - gun, `moving` = its velocity (assumed constant), `own` = velocity of the gun's body.
pub fn solve(target: Vec2, moving: Vec2, own: Vec2, shell: Shell) -> Option<Solution> {
    let finite = [target, moving, own].iter().flatten().all(|c| c.is_finite());
    if !finite || !(shell.speed > 1.0 && shell.speed < 1.0e5) || !(0.0..1.0).contains(&shell.drag) {
        return None;
    }
    let mut aim = unit(target)?;
    for _ in 0..PASSES {
        let (p, q, flight) = fly(aim, shell, own, target, moving)?;
        let miss = [q[0] - p[0], q[1] - p[1]];
        if length(miss) < PRECISION {
            return Some(Solution { aim, flight, in_range: flight <= shell.life });
        }
        let reach = length(p);
        aim = unit([aim[0] * reach + miss[0], aim[1] * reach + miss[1]])?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ammo table, from the game's log.
    const HE: Shell = Shell { speed: 700.0, drag: 0.0, life: 30.0 };
    const AP: Shell = Shell { speed: 1500.0, drag: 0.001, life: 1.0 };
    const LG: Shell = Shell { speed: 500.0, drag: 0.0, life: 30.0 };

    /// Closest pass of a shell shot along `aim`, flown independently of the solver (finer steps).
    fn closest(aim: Vec2, s: Shell, own: Vec2, target: Vec2, moving: Vec2) -> f32 {
        let dt = 0.0005;
        let mut p = aim.map(|c| c * MUZZLE);
        let mut v = [own[0] + aim[0] * s.speed * SPEED_FACTOR, own[1] + aim[1] * s.speed * SPEED_FACTOR];
        let mut best = f32::MAX;
        for n in 0..28000 {
            let k = s.drag * DRAG_FACTOR * length(v);
            v = [v[0] - (k + DAMPING) * v[0] * dt, v[1] + (GRAVITY - (k + DAMPING) * v[1]) * dt];
            p = [p[0] + v[0] * dt, p[1] + v[1] * dt];
            let t = (n + 1) as f32 * dt;
            best = best.min(length([target[0] + moving[0] * t - p[0], target[1] + moving[1] * t - p[1]]));
        }
        best
    }

    #[test]
    fn hits_moving_targets_all_around() {
        let mut unreachable = 0;
        for shell in [HE, AP, LG] {
            for i in 0..24 {
                let a = i as f32 * std::f32::consts::TAU / 24.0;
                for range in [200.0, 700.0, 1400.0] {
                    for (moving, own) in [([0.0, 0.0], [0.0, 0.0]), ([180.0, -60.0], [-120.0, 90.0]), ([-90.0, 200.0], [150.0, 0.0])] {
                        let target = [a.cos() * range, a.sin() * range];
                        let Some(s) = solve(target, moving, own, shell) else {
                            // Then no direction at all may work: try them all.
                            let nearest = (0..720)
                                .map(|n| (n as f32 * 0.5).to_radians())
                                .map(|b| closest([b.cos(), b.sin()], shell, own, target, moving))
                                .fold(f32::MAX, f32::min);
                            assert!(nearest > 40.0, "{shell:?} {target:?} {moving:?}: a solution exists ({nearest})");
                            unreachable += 1;
                            continue;
                        };
                        let miss = closest(s.aim, shell, own, target, moving);
                        assert!(miss < 5.0, "{shell:?} {target:?} {moving:?}: missed by {miss}");
                    }
                }
            }
        }
        assert!(unreachable < 20, "{unreachable} of 648");
    }

    #[test]
    fn leads_ahead_and_aims_above_the_drop() {
        // Target on the right, going down (y grows downwards): aim below it.
        assert!(solve([1000.0, 0.0], [0.0, 150.0], [0.0; 2], HE).unwrap().aim[1] > 0.15);
        // Still target: aim slightly above it. Own speed downwards: aim further up.
        let still = solve([1000.0, 0.0], [0.0; 2], [0.0; 2], HE).unwrap().aim[1];
        assert!(still < 0.0);
        assert!(solve([1000.0, 0.0], [0.0; 2], [0.0, 100.0], HE).unwrap().aim[1] < still - 0.1);
    }

    #[test]
    fn says_when_the_shell_dies_first() {
        assert!(solve([1000.0, 0.0], [0.0; 2], [0.0; 2], AP).unwrap().in_range);
        assert!(!solve([2500.0, 0.0], [0.0; 2], [0.0; 2], AP).unwrap().in_range);
    }

    #[test]
    fn refuses_nonsense() {
        assert!(solve([f32::NAN, 0.0], [0.0; 2], [0.0; 2], HE).is_none());
        assert!(solve([0.0, 0.0], [0.0; 2], [0.0; 2], HE).is_none());
        assert!(solve([900.0, 0.0], [5000.0, 0.0], [0.0; 2], HE).is_none());
    }
}
