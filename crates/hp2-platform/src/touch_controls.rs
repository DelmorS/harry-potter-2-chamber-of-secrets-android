//! On-screen touch controls: a floating left move stick, a drag-to-look area
//! on the rest of the screen and a few buttons, driven by SDL finger events.
//!
//! The module is pure policy: finger events go in, [`Out`] input events come
//! out, and [`overlay`] returns what the engine should draw. Everything is
//! laid out in "height units" (screen height = 1, screen width = `aspect`) so
//! buttons stay round on any display.
//!
//! Active when [`enabled`]: always on Android (`HP2_TOUCH_CONTROLS=0` turns it
//! off), elsewhere only with `HP2_TOUCH_CONTROLS=1`. Menus keep the plain
//! SDL touch-to-mouse path ([`MenuTap`] only makes one tap hover *and* click).
//!
//! The layout depends on the [`Scene`] the engine reports: cutscenes keep only
//! SKIP and pause, a spell lesson (the arrow mini game) shows pause and four
//! arrow buttons instead of everything else, and the SPELL button (cycles the
//! duel spell) only exists while a duel runs.

use crate::input_event::{ik, ist};
use std::sync::{LazyLock, Mutex, atomic::{AtomicU32, Ordering}};

/// Whether the on-screen controls exist at all.
pub fn enabled() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| match std::env::var("HP2_TOUCH_CONTROLS").as_deref() {
        Ok("0") => false,
        Ok(_) => true,
        Err(_) => cfg!(target_os = "android"),
    });
    *ENABLED
}

/// Look speed multiplier on top of the mouse sensitivity (`HP2_TOUCH_LOOK`).
fn look_gain() -> f32 {
    static GAIN: LazyLock<f32> = LazyLock::new(|| {
        std::env::var("HP2_TOUCH_LOOK").ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0)
    });
    *GAIN
}

/// Stick radius and button geometry, in height units.
const STICK_RADIUS: f32 = 0.13;
const STICK_HOME: (f32, f32) = (0.30, 0.70);
/// Fingers starting left of this fraction of the width (and not on a button) drive the stick.
const STICK_ZONE: f32 = 0.42;
/// Stick deflection (0..1) that presses / releases a walk key.
const WALK_PRESS: f32 = 0.35;
const WALK_RELEASE: f32 = 0.25;
/// Forward, backward, strafe left, strafe right.
const WALK_KEYS: [i32; 4] = [ik::W, ik::S, ik::A, ik::D];
/// Radius of the stick dead area relative to the stick radius.
const STICK_INNER_DEAD: f32 = 0.12;
/// Travel (height units) of a finger held on a button before it starts to look.
const DRAG_SLOP: f32 = 0.03;
/// Stick travel past this fraction of the radius counts as full deflection (run).
const STICK_FULL: f32 = 0.8;

/// Drawn state of one control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    /// Centre and radius in height units.
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub label: &'static str,
    pub pressed: bool,
    /// The moving knob of a stick, in height units; `None` for buttons and idle sticks.
    pub knob: Option<(f32, f32)>,
}

struct Button {
    /// Offset from the right/bottom edges (height units) of the centre.
    from_right: f32,
    from_bottom: f32,
    r: f32,
    label: &'static str,
    key: i32,
}

const BUTTONS: [Button; 12] = [
    // CAST sits well up and in from the corner; the corner below/right of it is free for looking.
    Button { from_right: 0.45, from_bottom: 0.75, r: 0.10, label: "CAST", key: ik::LEFT_MOUSE },
    Button { from_right: 0.58, from_bottom: 0.16, r: 0.10, label: "JUMP", key: ik::CTRL },
    Button { from_right: 0.76, from_bottom: 0.45, r: 0.08, label: "SPELL", key: ik::SPACE },
    Button { from_right: 0.12, from_bottom: 0.55, r: 0.07, label: "POTION", key: ik::Q },
    Button { from_right: 0.12, from_bottom: 0.74, r: 0.07, label: "MAP", key: ik::TAB },
    // SKIP next to pause along the top edge: both are all a cutscene shows.
    Button { from_right: 0.30, from_bottom: 0.92, r: 0.07, label: "SKIP", key: ik::ENTER },
    Button { from_right: 0.12, from_bottom: 0.92, r: 0.07, label: "II", key: ik::ESCAPE },
    // Spell lesson arrows (stock bindings: arrow keys -> bSpellLessonUp/Down/Left/Right), a cross
    // under the right thumb. Only shown during a lesson.
    Button { from_right: 0.42, from_bottom: 0.62, r: 0.10, label: "UP", key: ik::UP },
    Button { from_right: 0.42, from_bottom: 0.20, r: 0.10, label: "DOWN", key: ik::DOWN },
    Button { from_right: 0.63, from_bottom: 0.41, r: 0.10, label: "LEFT", key: ik::LEFT },
    Button { from_right: 0.21, from_bottom: 0.41, r: 0.10, label: "RIGHT", key: ik::RIGHT },
    // Broom action (kick a rival, catch the Snitch): mid-height under the right thumb.
    Button { from_right: 0.36, from_bottom: 0.45, r: 0.10, label: "GRAB", key: ik::LEFT_MOUSE },
];

/// What the player is doing, as reported by the engine; it decides which controls exist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    /// A cutscene runs: only SKIP and pause (takes precedence over the rest).
    pub cutscene: bool,
    /// The spell lesson arrow game: only pause and the arrows; no stick, no looking.
    pub lesson: bool,
    /// A duel runs: the SPELL button (cycles the duel spell) is shown.
    pub duel: bool,
    /// Harry flies a broom (Quidditch, flying lessons): the stick steers the broom through the
    /// arrow keys, the right side does not look around, and GRAB replaces CAST and JUMP.
    pub broom: bool,
}

impl Scene {
    /// The stick and drag-to-look exist.
    fn free_movement(self) -> bool {
        !self.cutscene && !self.lesson
    }

    /// Whether button `index` is shown and reacts in this scene.
    fn shows(self, index: usize) -> bool {
        let label = BUTTONS[index].label;
        if self.cutscene {
            return matches!(label, "SKIP" | "II");
        }
        match label {
            "II" => true,
            // Skipping only means something in a cutscene.
            "SKIP" => false,
            "UP" | "DOWN" | "LEFT" | "RIGHT" => self.lesson,
            _ if self.lesson => false,
            // On a broom the one action (kick a rival, catch the Snitch) has its own button.
            "GRAB" => self.broom,
            "CAST" | "JUMP" if self.broom => false,
            "SPELL" => self.duel,
            // Nothing to jump over on a duelling platform.
            "JUMP" => !self.duel,
            _ => true,
        }
    }

    fn bits(self) -> u32 {
        u32::from(self.cutscene) | u32::from(self.lesson) << 1 | u32::from(self.duel) << 2 | u32::from(self.broom) << 3
    }

    fn from_bits(bits: u32) -> Self {
        Self { cutscene: bits & 1 != 0, lesson: bits & 2 != 0, duel: bits & 4 != 0, broom: bits & 8 != 0 }
    }
}

/// Proportional broom steering through the stock arrow-key bindings (`bBroomPitchUp/Down`,
/// `bBroomYawLeft/Right`). `BroomHarry` reads a held key as full deflection, so a partly pushed
/// stick holds its key on that fraction of frames (first-order sigma-delta): the steering averages
/// out to the stick position. The analog alternatives are worse: the `JoyX/JoyY` broom axes scale
/// with the frame rate, and the mouse axes steer a virtual pad that drifts with every drag.
#[derive(Default)]
pub struct BroomSteer {
    /// Up, down, left, right.
    acc: [f32; 4],
    held: [bool; 4],
}

/// Keys of [`BroomSteer`] in its order.
pub const BROOM_KEYS: [i32; 4] = [ik::UP, ik::DOWN, ik::LEFT, ik::RIGHT];

impl BroomSteer {
    /// One frame for stick axes `x`, `y` in `-1..=1` (y down). Returns key transitions.
    pub fn step(&mut self, x: f32, y: f32) -> Vec<(i32, i32)> {
        let amount = |v: f32| ((v - 0.12) / (0.85 - 0.12)).clamp(0.0, 1.0);
        let want = [amount(-y), amount(y), amount(-x), amount(x)];
        let mut out = Vec::new();
        for i in 0..4 {
            let on = if want[i] <= 0.0 {
                self.acc[i] = 0.0;
                false
            } else {
                self.acc[i] += want[i];
                if self.acc[i] >= 1.0 {
                    self.acc[i] -= 1.0;
                    true
                } else {
                    false
                }
            };
            if on != self.held[i] {
                self.held[i] = on;
                out.push((BROOM_KEYS[i], if on { ist::PRESS } else { ist::RELEASE }));
            }
        }
        out
    }

    /// Lets go of every key.
    pub fn release(&mut self) -> Vec<(i32, i32)> {
        self.step(0.0, 0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Stick { origin: (f32, f32), at: (f32, f32) },
    /// Drag-to-look. `casting`: the finger came down as the second half of a double tap and holds
    /// CAST (left mouse) until it lifts, aiming as it moves.
    Look { start: (f32, f32), since: f32, travel: f32, casting: bool },
    /// A held button. Dragging the finger past `DRAG_SLOP` also looks around (key stays held).
    Button { index: usize, start: (f32, f32), dragging: bool },
    /// A finger that does nothing (it landed on a hidden control during a cutscene).
    Ignore,
}

/// One input effect for the pump, in the order produced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Key { key: i32, action: i32 },
    /// Relative look in window pixels (`dx`, `dy`), `dy` positive downwards.
    Look { dx: f32, dy: f32 },
}

#[derive(Default)]
struct State {
    /// W, S, A, D held by the stick (the keyboard bindings carry the full 300 units of speed;
    /// the stock `JoyX/JoyY` bindings are ~150x weaker and `JoyX` turns instead of strafing).
    walk: [bool; 4],
    /// On a broom: the stick deflection (x, y; y down) and the arrow keys it pulses.
    broom_stick: (f32, f32),
    steer: BroomSteer,
    aspect: f32,
    fingers: Vec<(i64, Role)>,
    pressed: [bool; BUTTONS.len()],
    /// Which controls exist (see [`Scene`]).
    scene: Scene,
    /// Seconds on a monotonic clock, set before each event.
    now: f32,
    /// End time and position of the last short tap in the look area (first half of a double tap).
    last_tap: Option<(f32, (f32, f32))>,
}

/// Double tap in the look area + hold = cast: a tap is shorter than this (seconds) ...
const TAP_MAX_TIME: f32 = 0.25;
/// ... and travels less than this (height units) ...
const TAP_MAX_TRAVEL: f32 = 0.04;
/// ... and the second touch lands within this time after it lifted ...
const DOUBLE_TAP_GAP: f32 = 0.30;
/// ... and this close to it (height units).
const DOUBLE_TAP_DISTANCE: f32 = 0.18;

impl State {
    fn aspect(&self) -> f32 {
        if self.aspect >= 0.5 { self.aspect } else { 16.0 / 9.0 }
    }

    fn centre(&self, index: usize) -> (f32, f32) {
        let b = &BUTTONS[index];
        // Every button hangs off the right edge; the interface margin pushes it in from the
        // right and away from the nearer of the top and bottom edges.
        let m = crate::safe_area::margin_units();
        let y = 1.0 - b.from_bottom;
        (self.aspect() - b.from_right - m, if y < 0.5 { y + m } else { y - m })
    }

    fn hit_button(&self, x: f32, y: f32) -> Option<usize> {
        // Slightly generous so thumbs do not miss.
        (0..BUTTONS.len()).filter(|&i| self.scene.shows(i)).find(|&i| {
            let (cx, cy) = self.centre(i);
            let r = BUTTONS[i].r * 1.25;
            (x - cx).powi(2) + (y - cy).powi(2) <= r * r
        })
    }

    /// Converts a stick offset to axis values in `-1..=1`.
    fn stick_axes(origin: (f32, f32), at: (f32, f32)) -> (f32, f32) {
        let (dx, dy) = (at.0 - origin.0, at.1 - origin.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < STICK_RADIUS * STICK_INNER_DEAD {
            return (0.0, 0.0);
        }
        let scale = ((len / (STICK_RADIUS * STICK_FULL)).min(1.0)) / len;
        (dx * scale, dy * scale)
    }

    fn down(&mut self, id: i64, nx: f32, ny: f32, out: &mut Vec<Out>) {
        if self.fingers.iter().any(|(f, _)| *f == id) {
            return;
        }
        let aspect = self.aspect();
        let (x, y) = (nx * aspect, ny);
        let role = if let Some(i) = self.hit_button(x, y) {
            if !self.pressed[i] {
                let already = BUTTONS[i].key == ik::LEFT_MOUSE && self.cast_held();
                self.pressed[i] = true;
                if !already {
                    out.push(Out::Key { key: BUTTONS[i].key, action: ist::PRESS });
                }
            }
            Role::Button { index: i, start: (x, y), dragging: false }
        } else if !self.scene.free_movement() {
            Role::Ignore
        } else if nx < STICK_ZONE && !self.fingers.iter().any(|(_, r)| matches!(r, Role::Stick { .. })) {
            let margin = STICK_RADIUS;
            let origin = (x.clamp(margin, aspect - margin), y.clamp(margin, 1.0 - margin));
            Role::Stick { origin, at: (x, y) }
        } else if self.scene.broom {
            // The broom steers with the stick only; looking would fight it for the camera.
            Role::Ignore
        } else {
            let double = nx >= STICK_ZONE && self.last_tap.is_some_and(|(at, (tx, ty))| {
                self.now - at <= DOUBLE_TAP_GAP && (x - tx).hypot(y - ty) <= DOUBLE_TAP_DISTANCE
            });
            if double {
                self.last_tap = None;
                if !self.cast_held() {
                    out.push(Out::Key { key: ik::LEFT_MOUSE, action: ist::PRESS });
                }
            }
            Role::Look { start: (x, y), since: self.now, travel: 0.0, casting: double }
        };
        self.fingers.push((id, role));
    }

    /// Whether left mouse (cast) is already held by the CAST button or a double-tap finger.
    fn cast_held(&self) -> bool {
        BUTTONS.iter().zip(self.pressed).any(|(b, on)| on && b.key == ik::LEFT_MOUSE)
            || self.fingers.iter().any(|(_, r)| matches!(r, Role::Look { casting: true, .. }))
    }

    fn motion(&mut self, id: i64, nx: f32, ny: f32, ndx: f32, ndy: f32, window: (f32, f32), out: &mut Vec<Out>) {
        let aspect = self.aspect();
        let Some((_, role)) = self.fingers.iter_mut().find(|(f, _)| *f == id) else { return };
        match role {
            Role::Stick { origin, at } => {
                *at = (nx * aspect, ny);
                let (ax, ay) = Self::stick_axes(*origin, *at);
                if self.scene.broom {
                    // Steered once per frame by `tick`.
                    self.broom_stick = (ax, ay);
                    return;
                }
                // Screen-up is negative y. Hysteresis keeps a key from flickering at the edge.
                let want = |held: bool, v: f32| if held { v > WALK_RELEASE } else { v > WALK_PRESS };
                let next = [want(self.walk[0], -ay), want(self.walk[1], ay), want(self.walk[2], -ax), want(self.walk[3], ax)];
                self.set_walk(next, out);
            }
            Role::Look { start, travel, .. } => {
                *travel = travel.max((nx * aspect - start.0).hypot(ny - start.1));
                let gain = look_gain();
                out.push(Out::Look { dx: ndx * window.0 * gain, dy: ndy * window.1 * gain });
            }
            Role::Ignore => {}
            Role::Button { start, dragging, .. } => {
                // Cast/jump held under the thumb while the same finger drags: look around too.
                let here = (nx * aspect, ny);
                if !*dragging && (here.0 - start.0).hypot(here.1 - start.1) > DRAG_SLOP {
                    *dragging = true;
                }
                if *dragging && !self.scene.broom {
                    let gain = look_gain();
                    out.push(Out::Look { dx: ndx * window.0 * gain, dy: ndy * window.1 * gain });
                }
            }
        }
    }

    fn up(&mut self, id: i64, out: &mut Vec<Out>) {
        let Some(position) = self.fingers.iter().position(|(f, _)| *f == id) else { return };
        match self.fingers.remove(position).1 {
            Role::Stick { .. } => {
                self.set_walk([false; 4], out);
                self.broom_stick = (0.0, 0.0);
            }
            Role::Button { index: i, .. } => {
                if self.pressed[i] && !self.fingers.iter().any(|(_, r)| matches!(r, Role::Button { index, .. } if *index == i)) {
                    self.pressed[i] = false;
                    // Cast stays down while a double-tap finger still holds it.
                    if !(BUTTONS[i].key == ik::LEFT_MOUSE && self.cast_held()) {
                        out.push(Out::Key { key: BUTTONS[i].key, action: ist::RELEASE });
                    }
                }
            }
            Role::Look { start, since, travel, casting } => {
                if casting {
                    if !self.cast_held() {
                        out.push(Out::Key { key: ik::LEFT_MOUSE, action: ist::RELEASE });
                    }
                } else if self.now - since <= TAP_MAX_TIME && travel <= TAP_MAX_TRAVEL {
                    self.last_tap = Some((self.now, start));
                }
            }
            Role::Ignore => {}
        }
    }

    fn set_walk(&mut self, next: [bool; 4], out: &mut Vec<Out>) {
        for (i, key) in WALK_KEYS.iter().enumerate() {
            if next[i] != self.walk[i] {
                self.walk[i] = next[i];
                out.push(Out::Key { key: *key, action: if next[i] { ist::PRESS } else { ist::RELEASE } });
            }
        }
    }

    /// Switches the layout. Lets go of the stick, looking and every button the new scene hides
    /// (their fingers become inert), so Harry does not keep walking or casting.
    fn set_scene(&mut self, scene: Scene, out: &mut Vec<Out>) {
        if self.scene == scene {
            return;
        }
        if scene.broom != self.scene.broom {
            // The stick changes meaning: whatever it held goes.
            self.set_walk([false; 4], out);
            self.broom_stick = (0.0, 0.0);
            for (key, action) in self.steer.release() {
                out.push(Out::Key { key, action });
            }
        }
        self.scene = scene;
        let free = scene.free_movement();
        let hidden: Vec<i64> = self.fingers.iter()
            .filter(|(_, role)| match role {
                Role::Button { index, .. } => !scene.shows(*index),
                Role::Look { .. } => !free || scene.broom,
                Role::Stick { .. } => !free,
                Role::Ignore => false,
            })
            .map(|(id, _)| *id)
            .collect();
        for id in hidden {
            self.up(id, out);
            self.fingers.push((id, Role::Ignore));
        }
    }

    /// Drops every finger, releasing whatever they held.
    fn release_all(&mut self, out: &mut Vec<Out>) {
        let ids: Vec<i64> = self.fingers.iter().map(|(id, _)| *id).collect();
        for id in ids {
            self.up(id, out);
        }
    }
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));
static SHOWN: AtomicU32 = AtomicU32::new(0);

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Sets the window aspect (width / height) used for layout.
pub fn set_aspect(width: i32, height: i32) {
    if width > 0 && height > 0 {
        lock().aspect = width as f32 / height as f32;
    }
}

/// `SDL_FINGERDOWN`/`SDL_FINGERUP`/`SDL_FINGERMOTION` (normalized 0..1 positions).
pub fn finger(kind: u32, id: i64, x: f32, y: f32, dx: f32, dy: f32, window: (f32, f32)) -> Vec<Out> {
    static EPOCH: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    let mut out = Vec::new();
    let mut state = lock();
    state.now = EPOCH.elapsed().as_secs_f32();
    match kind {
        crate::input_pump::sdl_event::FINGERDOWN => state.down(id, x, y, &mut out),
        crate::input_pump::sdl_event::FINGERMOTION => state.motion(id, x, y, dx, dy, window, &mut out),
        crate::input_pump::sdl_event::FINGERUP => state.up(id, &mut out),
        _ => {}
    }
    out
}

#[cfg(feature = "sdl")]
mod sdl_touch {
    use std::os::raw::c_int;
    #[repr(C)]
    pub struct Finger {
        pub id: i64,
        pub x: f32,
        pub y: f32,
        pub pressure: f32,
    }
    unsafe extern "C" {
        pub fn SDL_GetNumTouchDevices() -> c_int;
        pub fn SDL_GetTouchDevice(index: c_int) -> i64;
        pub fn SDL_GetNumTouchFingers(touch: i64) -> c_int;
        pub fn SDL_GetTouchFinger(touch: i64, index: c_int) -> *mut Finger;
    }
}

/// Ids of the fingers SDL currently sees on the screen; `None` without SDL.
#[cfg(feature = "sdl")]
pub fn live_finger_ids() -> Option<Vec<i64>> {
    let mut ids = Vec::new();
    // SAFETY: plain queries of SDL's touch state from the thread that pumps events; the returned
    // finger pointers are read immediately and not kept.
    unsafe {
        for device in 0..sdl_touch::SDL_GetNumTouchDevices() {
            let touch = sdl_touch::SDL_GetTouchDevice(device);
            for index in 0..sdl_touch::SDL_GetNumTouchFingers(touch) {
                let finger = sdl_touch::SDL_GetTouchFinger(touch, index);
                if !finger.is_null() {
                    ids.push((*finger).id);
                }
            }
        }
    }
    Some(ids)
}

/// Releases controls whose finger SDL no longer reports. A cancelled touch (system edge gesture,
/// notification shade, a call) never delivers `FINGERUP`; without this the stick would stay held and
/// Harry keep walking by himself.
pub fn reconcile(live: &[i64]) -> Vec<Out> {
    let mut out = Vec::new();
    let mut state = lock();
    let lost: Vec<i64> = state.fingers.iter().map(|(id, _)| *id).filter(|id| !live.contains(id)).collect();
    for id in lost {
        state.up(id, &mut out);
    }
    out
}

/// Releases everything held (menu opened, focus lost, controls disabled).
pub fn release_all() -> Vec<Out> {
    let mut out = Vec::new();
    lock().release_all(&mut out);
    out
}

static SCENE: AtomicU32 = AtomicU32::new(0);

/// Reports the current [`Scene`]; the engine calls it from the HUD draw, [`sync_scene`] applies
/// it on the input side.
pub fn request_scene(scene: Scene) {
    SCENE.store(scene.bits(), Ordering::Relaxed);
}

/// The scene last reported by the engine (one frame old while drawing).
pub fn reported_scene() -> Scene {
    Scene::from_bits(SCENE.load(Ordering::Relaxed))
}

/// Applies the requested scene. Returns the key releases of the controls it hides while a finger
/// holds them.
pub fn sync_scene() -> Vec<Out> {
    let mut out = Vec::new();
    lock().set_scene(Scene::from_bits(SCENE.load(Ordering::Relaxed)), &mut out);
    out
}

/// Once per pump frame: pulses the broom arrow keys for the stick (see [`BroomSteer`]).
pub fn tick() -> Vec<Out> {
    let mut state = lock();
    let (x, y) = if state.scene.broom { state.broom_stick } else { (0.0, 0.0) };
    state.steer.step(x, y).into_iter().map(|(key, action)| Out::Key { key, action }).collect()
}

/// Whether any finger currently drives a control.
pub fn busy() -> bool {
    !lock().fingers.is_empty()
}

/// What to draw: the stick (at its home spot while idle) and the buttons of the current scene.
pub fn overlay() -> Vec<Item> {
    let state = lock();
    let mut items = Vec::with_capacity(BUTTONS.len() + 1);
    if state.scene.free_movement() {
        let stick = state.fingers.iter().find_map(|(_, role)| match role {
            Role::Stick { origin, at } => Some((*origin, *at)),
            _ => None,
        });
        items.push(match stick {
            Some((origin, at)) => {
                let (ax, ay) = State::stick_axes(origin, at);
                Item { x: origin.0, y: origin.1, r: STICK_RADIUS, label: "", pressed: true, knob: Some((origin.0 + ax * STICK_RADIUS, origin.1 + ay * STICK_RADIUS)) }
            }
            None => Item { x: STICK_HOME.0 + crate::safe_area::margin_units(), y: STICK_HOME.1 - crate::safe_area::margin_units(), r: STICK_RADIUS, label: "", pressed: false, knob: None },
        });
    }
    for (i, b) in BUTTONS.iter().enumerate().filter(|(i, _)| state.scene.shows(*i)) {
        let (x, y) = state.centre(i);
        items.push(Item { x, y, r: b.r, label: b.label, pressed: state.pressed[i], knob: None });
    }
    SHOWN.store(items.len() as u32, Ordering::Relaxed);
    items
}

/// Window aspect used by the layout (for the overlay painter).
pub fn aspect() -> f32 {
    lock().aspect()
}

/// Makes a menu tap hover first and click a couple of frames later.
///
/// SDL turns a finger into `MOUSEMOTION` + `MOUSEBUTTONDOWN` back to back;
/// the stock controls only react to a click on a control they already saw the
/// pointer enter, so the first tap used to only hover.
#[derive(Debug, Default)]
pub struct MenuTap {
    /// Frames until the press is delivered; `None` when no tap is pending.
    delay: Option<u8>,
    down: bool,
    release_wanted: bool,
}

/// Pump frames between hover and press.
const TAP_DELAY_FRAMES: u8 = 2;

impl MenuTap {
    /// A touch-generated button press arrived.
    pub fn press(&mut self) {
        self.delay = Some(TAP_DELAY_FRAMES);
        self.release_wanted = false;
    }

    /// A touch-generated button release arrived.
    pub fn release(&mut self) {
        self.release_wanted = true;
    }

    /// Advances one pump frame; returns the key event due now, if any.
    pub fn frame(&mut self) -> Option<(i32, i32)> {
        if let Some(left) = self.delay {
            if left > 0 {
                self.delay = Some(left - 1);
                return None;
            }
            self.delay = None;
            self.down = true;
            return Some((ik::LEFT_MOUSE, ist::PRESS));
        }
        if self.down && self.release_wanted {
            self.down = false;
            self.release_wanted = false;
            return Some((ik::LEFT_MOUSE, ist::RELEASE));
        }
        None
    }

    /// A press or release is still queued.
    pub fn pending(&self) -> bool {
        self.delay.is_some() || self.down
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> State {
        State { aspect: 2.0, ..State::default() }
    }

    #[test]
    fn broom_steer_holds_keys_in_proportion() {
        let mut steer = BroomSteer::default();
        // Half way between the dead zone and full: the key is held about half the frames.
        let x = 0.12 + (0.85 - 0.12) * 0.5;
        let mut held = 0;
        let mut on = false;
        for _ in 0..100 {
            for (key, action) in steer.step(x, 0.0) {
                assert_eq!(key, ik::RIGHT);
                on = action == ist::PRESS;
            }
            held += usize::from(on);
        }
        assert!((45..=55).contains(&held), "held {held} of 100");
        // Full deflection holds it every frame; letting go releases it.
        let mut steer = BroomSteer::default();
        assert_eq!(steer.step(0.0, -1.0), vec![(ik::UP, ist::PRESS)]);
        assert!(steer.step(0.0, -1.0).is_empty());
        assert_eq!(steer.release(), vec![(ik::UP, ist::RELEASE)]);
    }

    #[test]
    fn broom_scene_steers_with_the_stick_and_never_looks() {
        let mut st = fresh();
        let mut out = Vec::new();
        st.set_scene(Scene { broom: true, ..Scene::default() }, &mut out);
        st.down(1, 0.15, 0.7, &mut out);
        st.motion(1, 0.15, 0.55, 0.0, -0.15, (1000.0, 500.0), &mut out);
        assert!(!st.walk[0] && st.broom_stick.1 < -0.8);
        // The right side is inert; GRAB is the only action button.
        st.down(2, 0.95, 0.9, &mut out);
        st.motion(2, 0.90, 0.9, -0.05, 0.0, (1000.0, 500.0), &mut out);
        assert!(out.is_empty());
        let shown: Vec<&str> = (0..BUTTONS.len()).filter(|&i| st.scene.shows(i)).map(|i| BUTTONS[i].label).collect();
        assert!(shown.contains(&"GRAB") && !shown.contains(&"CAST") && !shown.contains(&"JUMP"));
    }

    #[test]
    fn cutscene_keeps_only_skip_and_pause() {
        let mut st = fresh();
        let mut out = Vec::new();
        st.down(1, 0.15, 0.7, &mut out); // stick
        st.motion(1, 0.15, 0.55, 0.0, -0.15, (1000.0, 500.0), &mut out);
        assert!(st.walk[0]);
        out.clear();
        st.set_scene(Scene { cutscene: true, ..Scene::default() }, &mut out);
        assert_eq!(out, vec![Out::Key { key: ik::W, action: ist::RELEASE }]);
        // The finger stays down but is inert now.
        out.clear();
        st.motion(1, 0.15, 0.40, 0.0, -0.15, (1000.0, 500.0), &mut out);
        assert!(out.is_empty());
        // CAST is hidden: a tap on it does nothing; SKIP still works.
        let cast = st.centre(0);
        st.down(2, cast.0 / 2.0, cast.1, &mut out);
        assert!(out.is_empty());
        let skip = st.centre(5);
        st.down(3, skip.0 / 2.0, skip.1, &mut out);
        assert_eq!(out, vec![Out::Key { key: ik::ENTER, action: ist::PRESS }]);
        // Looking is off too.
        out.clear();
        st.down(4, 0.7, 0.2, &mut out);
        st.motion(4, 0.75, 0.2, 0.05, 0.0, (1000.0, 500.0), &mut out);
        assert!(out.is_empty());
    }

    fn index_of(label: &str) -> usize {
        BUTTONS.iter().position(|b| b.label == label).unwrap()
    }

    #[test]
    fn spell_lesson_shows_only_pause_and_arrows() {
        let mut st = fresh();
        let mut out = Vec::new();
        let cast = st.centre(index_of("CAST"));
        st.down(1, cast.0 / 2.0, cast.1, &mut out);
        assert_eq!(out, vec![Out::Key { key: ik::LEFT_MOUSE, action: ist::PRESS }]);
        out.clear();
        st.set_scene(Scene { lesson: true, ..Scene::default() }, &mut out);
        assert_eq!(out, vec![Out::Key { key: ik::LEFT_MOUSE, action: ist::RELEASE }]);
        let shown: Vec<&str> = (0..BUTTONS.len()).filter(|&i| st.scene.shows(i)).map(|i| BUTTONS[i].label).collect();
        assert_eq!(shown, ["II", "UP", "DOWN", "LEFT", "RIGHT"]);
        // Each arrow presses its arrow key (bSpellLesson* bindings) and releases it.
        for (label, key) in [("UP", ik::UP), ("DOWN", ik::DOWN), ("LEFT", ik::LEFT), ("RIGHT", ik::RIGHT)] {
            out.clear();
            let (x, y) = st.centre(index_of(label));
            st.down(10, x / 2.0, y, &mut out);
            st.up(10, &mut out);
            assert_eq!(out, vec![Out::Key { key, action: ist::PRESS }, Out::Key { key, action: ist::RELEASE }], "{label}");
        }
        // No stick and no looking.
        out.clear();
        st.down(2, 0.15, 0.7, &mut out);
        st.motion(2, 0.15, 0.45, 0.0, -0.25, (1000.0, 500.0), &mut out);
        assert!(out.is_empty());
        // Arrows do not overlap one another.
        let arrows = ["UP", "DOWN", "LEFT", "RIGHT"].map(index_of);
        for &a in &arrows {
            for &b in &arrows {
                if a == b { continue; }
                let ((ax, ay), (bx, by)) = (st.centre(a), st.centre(b));
                assert!((ax - bx).hypot(ay - by) > (BUTTONS[a].r + BUTTONS[b].r) * 1.25, "{} vs {}", BUTTONS[a].label, BUTTONS[b].label);
            }
        }
    }

    #[test]
    fn buttons_shown_together_do_not_overlap() {
        let st = fresh();
        let scenes = [Scene::default(), Scene { duel: true, ..Scene::default() }, Scene { lesson: true, ..Scene::default() }, Scene { cutscene: true, ..Scene::default() }];
        for scene in scenes {
            let shown: Vec<usize> = (0..BUTTONS.len()).filter(|&i| scene.shows(i)).collect();
            for &a in &shown {
                for &b in &shown {
                    if a >= b { continue; }
                    let ((ax, ay), (bx, by)) = (st.centre(a), st.centre(b));
                    // Touch targets are 1.25x the drawn radius.
                    assert!((ax - bx).hypot(ay - by) > (BUTTONS[a].r + BUTTONS[b].r) * 1.25,
                        "{scene:?}: {} vs {}", BUTTONS[a].label, BUTTONS[b].label);
                }
            }
        }
    }

    #[test]
    fn the_corner_below_cast_looks() {
        let mut st = fresh();
        let mut out = Vec::new();
        // Where CAST used to be (0.30 from the right, 0.34 from the bottom).
        let (x, y) = (st.aspect() - 0.30, 1.0 - 0.34);
        st.down(1, x / st.aspect(), y, &mut out);
        st.motion(1, x / st.aspect() + 0.01, y, 0.01, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Look { dx: 0.01 * 2000.0 * look_gain(), dy: 0.0 }]);
    }

    /// A point in the look area (right side, clear of every button), normalized.
    const LOOK_SPOT: (f32, f32) = (0.85, 0.85);

    #[test]
    fn double_tap_and_hold_casts_and_aims() {
        let mut st = fresh();
        let mut out = Vec::new();
        let (nx, ny) = LOOK_SPOT;
        st.now = 10.0;
        st.down(1, nx, ny, &mut out);
        st.now = 10.1;
        st.up(1, &mut out);
        assert!(out.is_empty(), "a single tap does nothing");
        st.now = 10.3;
        st.down(2, nx + 0.01, ny, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::PRESS }]);
        out.clear();
        // Moving the held finger aims.
        st.motion(2, nx + 0.03, ny, 0.02, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Look { dx: 0.02 * 2000.0 * look_gain(), dy: 0.0 }]);
        out.clear();
        st.now = 11.5;
        st.up(2, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::RELEASE }]);
    }

    #[test]
    fn slow_or_dragged_taps_do_not_cast() {
        let (nx, ny) = LOOK_SPOT;
        // Second touch too late.
        let mut st = fresh();
        let mut out = Vec::new();
        st.now = 1.0;
        st.down(1, nx, ny, &mut out);
        st.now = 1.1;
        st.up(1, &mut out);
        st.now = 1.6;
        st.down(2, nx, ny, &mut out);
        assert!(out.is_empty());
        // First touch was a look drag, not a tap.
        let mut st = fresh();
        st.now = 1.0;
        st.down(1, nx, ny, &mut out);
        st.motion(1, nx + 0.05, ny, 0.05, 0.0, (2000.0, 1000.0), &mut out);
        st.now = 1.1;
        st.up(1, &mut out);
        out.clear();
        st.now = 1.2;
        st.down(2, nx, ny, &mut out);
        assert!(out.is_empty());
        // Left side (stick zone) never casts.
        let mut st = fresh();
        st.now = 1.0;
        st.down(1, 0.2, 0.5, &mut out);
        st.up(1, &mut out);
        st.now = 1.1;
        st.down(2, 0.2, 0.5, &mut out);
        assert!(!out.iter().any(|o| matches!(o, Out::Key { key: ik::LEFT_MOUSE, .. })));
    }

    #[test]
    fn cast_button_and_double_tap_share_one_press() {
        let mut st = fresh();
        let mut out = Vec::new();
        let (nx, ny) = LOOK_SPOT;
        st.now = 5.0;
        st.down(1, nx, ny, &mut out);
        st.up(1, &mut out);
        st.down(2, nx, ny, &mut out);
        let cast = st.centre(index_of("CAST"));
        st.down(3, cast.0 / st.aspect(), cast.1, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::PRESS }]);
        out.clear();
        st.up(2, &mut out);
        assert!(out.is_empty(), "the button still holds cast");
        st.up(3, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::RELEASE }]);
    }

    #[test]
    fn skip_only_in_cutscenes() {
        let skip = index_of("SKIP");
        for scene in [Scene::default(), Scene { duel: true, ..Scene::default() }, Scene { lesson: true, ..Scene::default() }] {
            assert!(!scene.shows(skip), "{scene:?}");
        }
        assert!(Scene { cutscene: true, ..Scene::default() }.shows(skip));
    }

    #[test]
    fn spell_button_only_in_duels() {
        let mut st = fresh();
        let spell = index_of("SPELL");
        assert!(!st.scene.shows(spell));
        assert!(!st.scene.shows(index_of("UP")));
        assert!(st.scene.shows(index_of("JUMP")));
        let mut out = Vec::new();
        st.set_scene(Scene { duel: true, ..Scene::default() }, &mut out);
        assert!(st.scene.shows(spell));
        assert!(!st.scene.shows(index_of("JUMP")));
        let (x, y) = st.centre(spell);
        st.down(1, x / 2.0, y, &mut out);
        assert_eq!(out, vec![Out::Key { key: ik::SPACE, action: ist::PRESS }]);
        // Leaving the duel lets go of it.
        out.clear();
        st.set_scene(Scene::default(), &mut out);
        assert_eq!(out, vec![Out::Key { key: ik::SPACE, action: ist::RELEASE }]);
        assert_eq!(Scene::from_bits(Scene { cutscene: true, lesson: false, duel: true, broom: true }.bits()), Scene { cutscene: true, lesson: false, duel: true, broom: true });
    }

    #[test]
    fn stick_floats_to_the_first_touch_and_presses_walk_keys() {
        let mut s = fresh();
        let mut out = Vec::new();
        s.down(1, 0.2, 0.5, &mut out);
        assert!(out.is_empty());
        // Push up (screen y decreases) by the full travel.
        s.motion(1, 0.2, 0.5 - STICK_RADIUS, 0.0, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Key { key: ik::W, action: ist::PRESS }]);
        out.clear();
        // Moving up-right adds strafe right and keeps forward.
        s.motion(1, 0.2 + STICK_RADIUS / 2.0, 0.5 - STICK_RADIUS, 0.0, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Key { key: ik::D, action: ist::PRESS }]);
        out.clear();
        s.up(1, &mut out);
        assert_eq!(out, [Out::Key { key: ik::W, action: ist::RELEASE }, Out::Key { key: ik::D, action: ist::RELEASE }]);
    }

    #[test]
    fn buttons_press_and_release_once() {
        let mut s = fresh();
        let (cx, cy) = s.centre(0);
        let mut out = Vec::new();
        s.down(7, cx / 2.0, cy, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::PRESS }]);
        out.clear();
        s.up(7, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::RELEASE }]);
    }

    #[test]
    fn right_side_drag_looks() {
        let mut s = fresh();
        let mut out = Vec::new();
        s.down(3, 0.6, 0.2, &mut out);
        s.motion(3, 0.61, 0.2, 0.01, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Look { dx: 0.01 * 2000.0 * look_gain(), dy: 0.0 }]);
    }

    #[test]
    fn dragging_a_held_button_looks_while_the_key_stays_down() {
        let mut s = fresh();
        let (cx, cy) = s.centre(0);
        let mut out = Vec::new();
        s.down(5, cx / 2.0, cy, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::PRESS }]);
        out.clear();
        // A tiny wobble under the thumb must not turn the camera.
        s.motion(5, cx / 2.0 + 0.002, cy, 0.002, 0.0, (2000.0, 1000.0), &mut out);
        assert!(out.is_empty());
        // A real drag does, and releasing still lets go of the key.
        s.motion(5, cx / 2.0 + 0.05, cy, 0.05, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Look { dx: 0.05 * 2000.0 * look_gain(), dy: 0.0 }]);
        out.clear();
        s.up(5, &mut out);
        assert_eq!(out, [Out::Key { key: ik::LEFT_MOUSE, action: ist::RELEASE }]);
    }

    #[test]
    fn a_cancelled_finger_is_released_by_reconcile() {
        let mut s = fresh();
        let mut out = Vec::new();
        s.down(1, 0.2, 0.5, &mut out);
        s.motion(1, 0.2, 0.5 - STICK_RADIUS, 0.0, 0.0, (2000.0, 1000.0), &mut out);
        assert_eq!(out, [Out::Key { key: ik::W, action: ist::PRESS }]);
        out.clear();
        // SDL no longer reports finger 1 and no FINGERUP came.
        let lost: Vec<i64> = s.fingers.iter().map(|(id, _)| *id).filter(|id| ![9].contains(id)).collect();
        for id in lost { s.up(id, &mut out); }
        assert_eq!(out, [Out::Key { key: ik::W, action: ist::RELEASE }]);
        assert!(s.fingers.is_empty());
    }

    #[test]
    fn menu_tap_clicks_after_the_hover_frames() {
        let mut tap = MenuTap::default();
        tap.press();
        tap.release();
        assert_eq!(tap.frame(), None);
        assert_eq!(tap.frame(), None);
        assert_eq!(tap.frame(), Some((ik::LEFT_MOUSE, ist::PRESS)));
        assert_eq!(tap.frame(), Some((ik::LEFT_MOUSE, ist::RELEASE)));
        assert_eq!(tap.frame(), None);
        assert!(!tap.pending());
    }

    #[test]
    fn release_all_frees_held_buttons() {
        let mut s = fresh();
        let (cx, cy) = s.centre(1);
        let mut out = Vec::new();
        s.down(1, cx / 2.0, cy, &mut out);
        out.clear();
        s.release_all(&mut out);
        assert_eq!(out, [Out::Key { key: ik::CTRL, action: ist::RELEASE }]);
    }
}
