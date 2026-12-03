use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::time::Instant;

use gpui::{Rgba, ScrollHandle, Window, point, px};

use crate::models::MotionSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionProfile {
    /// Hover highlights, borders, subtle lifts.
    Hover,
    /// Click / active press-in and release.
    Press,
    /// Sliding navigation and tab indicator pills.
    Pill,
    /// Popovers, modals, dropdowns, search bar, context menus, toasts.
    Panel,
    /// Full-height expanded player sheet.
    Sheet,
    /// Page / tab content transitions.
    Route,
    /// Smooth carousel horizontal scrolling.
    Scroll,
}

impl MotionProfile {
    /// Base (angular_frequency, damping_ratio) at fluidness = 1.0.
    fn params(self, sleek_curves: bool) -> (f32, f32) {
        match self {
            // Smooth, visibly fluid hover (~260ms settle at 1.0)
            Self::Hover => (15.0, if sleek_curves { 0.94 } else { 1.0 }),
            // Tactile click/press spring (~180ms settle)
            Self::Press => (22.0, if sleek_curves { 0.82 } else { 1.0 }),
            // Sleek gliding pill with subtle spring settle when sleek_curves is on
            Self::Pill => (13.5, if sleek_curves { 0.84 } else { 0.98 }),
            // Silky modal / popover / dropdown / search open & close
            Self::Panel => (13.0, if sleek_curves { 0.90 } else { 1.0 }),
            // Lush full-screen sheet slide
            Self::Sheet => (13.5, if sleek_curves { 0.93 } else { 1.0 }),
            // Smooth route / tab crossfade & glide
            Self::Route => (11.5, if sleek_curves { 0.95 } else { 1.0 }),
            // Smooth inertial carousel scroll
            Self::Scroll => (10.5, 0.96),
        }
    }

    fn settle_epsilon(self) -> (f32, f32) {
        match self {
            Self::Scroll => (0.35, 1.5),
            _ => (0.0015, 0.008),
        }
    }
}

struct SpringEntry {
    value: f32,
    velocity: f32,
    target: f32,
    profile: MotionProfile,
    settled: bool,
    last_touched: Instant,
}

struct DelayedTransition {
    start_val: f32,
    current: f32,
    target: f32,
    changed_at: Instant,
    delay_ms: f32,
    duration_ms: f32,
    settled: bool,
    last_touched: Instant,
}

struct ScrollAnim {
    handle: ScrollHandle,
    current_x: f32,
    velocity: f32,
    target_x: f32,
    last_touched: Instant,
}

struct MotionEngine {
    settings: MotionSettings,
    last_frame: Instant,
    springs: HashMap<u64, SpringEntry>,
    transitions: HashMap<u64, DelayedTransition>,
    hover_flags: HashMap<u64, bool>,
    press_flags: HashMap<u64, bool>,
    scrolls: HashMap<u64, ScrollAnim>,
    last_prune: Instant,
}

impl MotionEngine {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            settings: MotionSettings::default(),
            last_frame: now,
            springs: HashMap::new(),
            transitions: HashMap::new(),
            hover_flags: HashMap::new(),
            press_flags: HashMap::new(),
            scrolls: HashMap::new(),
            last_prune: now,
        }
    }

    fn is_instant(&self) -> bool {
        self.settings.fluidness <= 0.02
    }

    fn effective_omega(&self, profile: MotionProfile) -> (f32, f32) {
        let (base_omega, zeta) = profile.params(self.settings.sleek_curves);
        let f = self.settings.fluidness.clamp(0.15, 1.5);
        // Higher fluidness -> lower omega -> longer, sleeker curve.
        let omega = base_omega / f.powf(0.85);
        (omega, zeta)
    }

    fn step(&mut self) -> bool {
        let now = Instant::now();
        // Clamp dt so a heavy layout/image frame never skips the start of an animation.
        let raw_dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let dt = raw_dt.clamp(0.002, 0.024);

        let instant = self.is_instant();
        let mut any_active = false;

        for entry in self.springs.values_mut() {
            if entry.settled {
                continue;
            }
            if instant {
                entry.value = entry.target;
                entry.velocity = 0.0;
                entry.settled = true;
                continue;
            }

            let (omega, zeta) = {
                let (base_omega, z) = entry.profile.params(self.settings.sleek_curves);
                let f = self.settings.fluidness.clamp(0.15, 1.5);
                (base_omega / f.powf(0.85), z)
            };

            integrate_spring(
                &mut entry.value,
                &mut entry.velocity,
                entry.target,
                omega,
                zeta,
                dt,
            );

            let (pos_eps, vel_eps) = entry.profile.settle_epsilon();
            if (entry.target - entry.value).abs() <= pos_eps && entry.velocity.abs() <= vel_eps {
                entry.value = entry.target;
                entry.velocity = 0.0;
                entry.settled = true;
            } else {
                any_active = true;
            }
        }

        // Step active smooth carousel scrolls.
        let (scroll_omega, scroll_zeta) = self.effective_omega(MotionProfile::Scroll);
        let (scroll_pos_eps, scroll_vel_eps) = MotionProfile::Scroll.settle_epsilon();
        self.scrolls.retain(|_, anim| {
            if instant {
                let cur = anim.handle.offset();
                anim.handle.set_offset(point(px(anim.target_x), cur.y));
                return false;
            }
            integrate_spring(
                &mut anim.current_x,
                &mut anim.velocity,
                anim.target_x,
                scroll_omega,
                scroll_zeta,
                dt,
            );
            let cur = anim.handle.offset();
            if (anim.target_x - anim.current_x).abs() <= scroll_pos_eps
                && anim.velocity.abs() <= scroll_vel_eps
            {
                anim.handle.set_offset(point(px(anim.target_x), cur.y));
                false
            } else {
                anim.handle.set_offset(point(px(anim.current_x), cur.y));
                any_active = true;
                true
            }
        });

        // Step CSS-style delayed ease-in-out transitions.
        let fluid = self.settings.fluidness.clamp(0.15, 1.5);
        for entry in self.transitions.values_mut() {
            if entry.settled {
                continue;
            }
            if instant {
                entry.current = entry.target;
                entry.settled = true;
                continue;
            }
            let delay = entry.delay_ms * fluid.clamp(0.4, 1.4);
            let dur = (entry.duration_ms * fluid.clamp(0.4, 1.5)).max(1.0);
            let elapsed_ms = now.duration_since(entry.changed_at).as_secs_f32() * 1000.0;
            if elapsed_ms < delay {
                entry.current = entry.start_val;
                any_active = true;
            } else {
                let u = ((elapsed_ms - delay) / dur).clamp(0.0, 1.0);
                let eased = if u < 0.5 {
                    4.0 * u * u * u
                } else {
                    1.0 - (-2.0 * u + 2.0).powi(3) * 0.5
                };
                entry.current = entry.start_val + (entry.target - entry.start_val) * eased;
                if u >= 1.0 {
                    entry.current = entry.target;
                    entry.settled = true;
                } else {
                    any_active = true;
                }
            }
        }

        // Periodically prune stale idle zero-value springs to keep memory bounded.
        if now.duration_since(self.last_prune).as_secs() >= 15 {
            self.last_prune = now;
            self.springs.retain(|_, e| {
                !e.settled
                    || e.value.abs() > 0.001
                    || now.duration_since(e.last_touched).as_secs() < 20
            });
            self.transitions.retain(|_, e| {
                !e.settled
                    || e.current.abs() > 0.001
                    || now.duration_since(e.last_touched).as_secs() < 20
            });
            self.hover_flags.retain(|k, v| *v || self.springs.contains_key(k));
            self.press_flags.retain(|k, v| *v || self.springs.contains_key(k));
        }

        any_active
    }
}

fn integrate_spring(
    value: &mut f32,
    velocity: &mut f32,
    target: f32,
    omega: f32,
    zeta: f32,
    dt: f32,
) {
    // 4-step semi-implicit Euler integration for unconditional stability at any refresh rate.
    const SUBSTEPS: usize = 4;
    let h = dt / (SUBSTEPS as f32);
    let k = omega * omega;
    let c = 2.0 * zeta * omega;
    for _ in 0..SUBSTEPS {
        let accel = (target - *value) * k - (*velocity) * c;
        *velocity += accel * h;
        *value += *velocity * h;
    }
}

thread_local! {
    static ENGINE: RefCell<MotionEngine> = RefCell::new(MotionEngine::new());
}

pub fn hash_key(id: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

fn hash_key_with_salt(id: &str, salt: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    salt.hash(&mut h);
    id.hash(&mut h);
    h.finish()
}

/// Sync user motion settings and advance all active springs for this frame.
/// Call once at the start of `EchoApp::render` and pair with `schedule_if_active` at the end.
pub fn tick_frame(settings: MotionSettings) {
    ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        e.settings = settings;
        let _ = e.step();
    });
}

/// Ensure the next frame is scheduled if any spring is currently active.
/// Call at the end of `EchoApp::render` so springs newly created/updated during render also animate.
pub fn schedule_if_active(window: &mut Window) {
    let active = ENGINE.with(|eng| {
        let e = eng.borrow();
        !e.is_instant()
            && (e.springs.values().any(|s| !s.settled)
                || e.transitions.values().any(|t| !t.settled)
                || !e.scrolls.is_empty())
    });
    if active {
        window.request_animation_frame();
    }
}

/// CSS-style transition with a short delay (`delay_ms`) followed by a smooth
/// cubic ease-in-out curve over `duration_ms` between `0.0` (inactive) and `1.0` (active).
pub fn transition_delayed(id: &str, active: bool, delay_ms: f32, duration_ms: f32) -> f32 {
    let target = if active { 1.0 } else { 0.0 };
    let key = hash_key(id);
    let now = Instant::now();
    ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        if e.is_instant() {
            e.transitions.remove(&key);
            return target;
        }
        let entry = e.transitions.entry(key).or_insert_with(|| DelayedTransition {
            start_val: target,
            current: target,
            target,
            changed_at: now,
            delay_ms,
            duration_ms,
            settled: true,
            last_touched: now,
        });
        entry.last_touched = now;
        entry.delay_ms = delay_ms;
        entry.duration_ms = duration_ms;
        if (entry.target - target).abs() > 0.001 {
            entry.start_val = entry.current;
            entry.target = target;
            entry.changed_at = now;
            entry.settled = false;
        }
        entry.current
    })
}

pub fn current_settings() -> MotionSettings {
    ENGINE.with(|eng| eng.borrow().settings)
}

/// Spring a scalar value smoothly toward `target`. Initializes at `initial` if not yet tracked.
pub fn spring_initial(
    id: impl AsRef<str>,
    initial: f32,
    target: f32,
    profile: MotionProfile,
) -> f32 {
    let key = hash_key(id.as_ref());
    spring_by_key(key, initial, target, profile)
}

/// Spring a scalar value smoothly toward `target`. Initializes at `target` if not yet tracked.
pub fn spring(id: impl AsRef<str>, target: f32, profile: MotionProfile) -> f32 {
    spring_initial(id, target, target, profile)
}

fn spring_by_key(key: u64, initial: f32, target: f32, profile: MotionProfile) -> f32 {
    ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        let instant = e.is_instant();
        let now = Instant::now();
        let entry = e.springs.entry(key).or_insert_with(|| {
            let start = if instant { target } else { initial };
            let settled = (start - target).abs() <= 0.0005;
            SpringEntry {
                value: start,
                velocity: 0.0,
                target,
                profile,
                settled,
                last_touched: now,
            }
        });
        entry.last_touched = now;
        entry.profile = profile;
        if (entry.target - target).abs() > 0.0005 {
            entry.target = target;
            if instant {
                entry.value = target;
                entry.velocity = 0.0;
                entry.settled = true;
            } else {
                entry.settled = false;
            }
        }
        entry.value
    })
}

/// Trigger a one-shot transition from `from` to `to` (e.g. route change or tab content change).
pub fn trigger_from(id: impl AsRef<str>, from: f32, to: f32, profile: MotionProfile) {
    let key = hash_key(id.as_ref());
    ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        let instant = e.is_instant();
        let now = Instant::now();
        let start = if instant { to } else { from };
        e.springs.insert(
            key,
            SpringEntry {
                value: start,
                velocity: 0.0,
                target: to,
                profile,
                settled: instant || (start - to).abs() <= 0.0005,
                last_touched: now,
            },
        );
    });
}

/// Set hover target for an element and request a redraw if changed.
pub fn set_hovered(id: &str, hovered: bool, window: &mut Window) {
    let key = hash_key_with_salt(id, 0x484F_5652);
    let changed = ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        let prev = e.hover_flags.insert(key, hovered).unwrap_or(false);
        if prev != hovered {
            let target = if hovered { 1.0 } else { 0.0 };
            let instant = e.is_instant();
            let now = Instant::now();
            let entry = e.springs.entry(key).or_insert(SpringEntry {
                value: if instant { target } else { 0.0 },
                velocity: 0.0,
                target,
                profile: MotionProfile::Hover,
                settled: instant,
                last_touched: now,
            });
            entry.target = target;
            entry.profile = MotionProfile::Hover;
            entry.last_touched = now;
            if instant {
                entry.value = target;
                entry.velocity = 0.0;
                entry.settled = true;
            } else {
                entry.settled = false;
            }
            true
        } else {
            false
        }
    });
    if changed {
        window.refresh();
    }
}

/// Current smooth hover progress in `0.0..=1.0` for `id`.
pub fn hover_progress(id: &str) -> f32 {
    let key = hash_key_with_salt(id, 0x484F_5652);
    ENGINE.with(|eng| {
        eng.borrow()
            .springs
            .get(&key)
            .map_or(0.0, |s| s.value.clamp(0.0, 1.0))
    })
}

/// Whether `id` currently has active pointer hover tracked by `set_hovered`.
pub fn is_hovered(id: &str) -> bool {
    let key = hash_key_with_salt(id, 0x484F_5652);
    ENGINE.with(|eng| eng.borrow().hover_flags.get(&key).copied().unwrap_or(false))
}

/// Set press/active target for an element and request a redraw if changed.
pub fn set_pressed(id: &str, pressed: bool, window: &mut Window) {
    let key = hash_key_with_salt(id, 0x5052_4553);
    let changed = ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        let prev = e.press_flags.insert(key, pressed).unwrap_or(false);
        if prev != pressed {
            let target = if pressed { 1.0 } else { 0.0 };
            let instant = e.is_instant();
            let now = Instant::now();
            let entry = e.springs.entry(key).or_insert(SpringEntry {
                value: if instant { target } else { 0.0 },
                velocity: 0.0,
                target,
                profile: MotionProfile::Press,
                settled: instant,
                last_touched: now,
            });
            entry.target = target;
            entry.profile = MotionProfile::Press;
            entry.last_touched = now;
            if instant {
                entry.value = target;
                entry.velocity = 0.0;
                entry.settled = true;
            } else {
                entry.settled = false;
            }
            true
        } else {
            false
        }
    });
    if changed {
        window.refresh();
    }
}

/// Current smooth press progress in `0.0..=1.0` for `id`.
pub fn press_progress(id: &str) -> f32 {
    let key = hash_key_with_salt(id, 0x5052_4553);
    ENGINE.with(|eng| {
        eng.borrow()
            .springs
            .get(&key)
            .map_or(0.0, |s| s.value.clamp(0.0, 1.0))
    })
}

/// Smoothly scroll a horizontal `ScrollHandle` by `delta_x` using spring physics.
pub fn smooth_scroll_x(
    id: impl AsRef<str>,
    handle: ScrollHandle,
    delta_x: f32,
    window: &mut Window,
) {
    let key = hash_key_with_salt(id.as_ref(), 0x5343_524C);
    let current = handle.offset();
    let max_w = f32::from(handle.max_offset().width).max(0.0);

    ENGINE.with(|eng| {
        let mut e = eng.borrow_mut();
        if e.is_instant() {
            let next_x = (f32::from(current.x) + delta_x).clamp(-max_w, 0.0);
            handle.set_offset(point(px(next_x), current.y));
            return;
        }
        let now = Instant::now();
        let entry = e.scrolls.entry(key).or_insert_with(|| ScrollAnim {
            handle: handle.clone(),
            current_x: f32::from(current.x),
            velocity: 0.0,
            target_x: f32::from(current.x),
            last_touched: now,
        });
        // If user manually dragged/wheeled, resync current_x.
        if (f32::from(current.x) - entry.current_x).abs() > 24.0 {
            entry.current_x = f32::from(current.x);
            entry.target_x = f32::from(current.x);
            entry.velocity = 0.0;
        }
        entry.handle = handle;
        entry.target_x = (entry.target_x + delta_x).clamp(-max_w, 0.0);
        entry.last_touched = now;
    });
    window.refresh();
}

/// Linearly interpolate two `Rgba` colors.
pub fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Scale an `Rgba` color's alpha by `factor`.
pub fn scale_alpha(c: Rgba, factor: f32) -> Rgba {
    Rgba {
        a: (c.a * factor.clamp(0.0, 1.0)).clamp(0.0, 1.0),
        ..c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_smoothly_to_target() {
        let mut val = 0.0f32;
        let mut vel = 0.0f32;
        let (omega, zeta) = MotionProfile::Panel.params(true);
        for _ in 0..120 {
            integrate_spring(&mut val, &mut vel, 1.0, omega, zeta, 1.0 / 60.0);
        }
        assert!((val - 1.0).abs() < 0.005, "val={val}");
        assert!(vel.abs() < 0.02, "vel={vel}");
    }

    #[test]
    fn lerp_rgba_interpolates_endpoints_and_midpoint() {
        let a = Rgba { r: 0.0, g: 0.2, b: 0.4, a: 0.0 };
        let b = Rgba { r: 1.0, g: 0.6, b: 0.8, a: 1.0 };
        let mid = lerp_rgba(a, b, 0.5);
        assert!((mid.r - 0.5).abs() < 1e-5);
        assert!((mid.g - 0.4).abs() < 1e-5);
        assert!((mid.b - 0.6).abs() < 1e-5);
        assert!((mid.a - 0.5).abs() < 1e-5);
    }
}
