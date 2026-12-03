//! The in-game HUD drawn with `hp2-ui`, starting with the cutscene letterbox and subtitles.
//!
//! The HUD scripts keep their state machines (when a cutscene starts, what is said, when it
//! ends); only their drawing is taken over by script pre-call hooks:
//! * `CutSceneManager.DrawBorder`: the letterbox;
//! * `HPHud.DrawCutStyleText`: every cutscene subtitle and folio card description, with real word
//!   wrapping, centred lines and a drop shadow (the stock code guessed line counts with a fixed
//!   "+90" fudge factor and could overflow the border);
//! * `CutSceneManager.SlideIn/SlideOut.SetCurrBorderHeight`: the border used to slide 1/25 of its
//!   height per *rendered frame* (0.17 s at 144 fps, 0.8 s at 30 fps); it now slides at the
//!   30-fps speed whatever the frame rate.
//!
//! * `StatusItem.DrawItem` / `DrawCount`: every status counter (beans, potions, keys, cards...)
//!   that does not draw itself; counts get a contrasting shadow.
//!
//! `HP2_STOCK_HUD=1` restores the stock drawing.
use std::{cell::RefCell, collections::HashMap, ffi::c_void, ptr};

use hp2_abi::engine::generated::{UFunction, UObject};
use hp2_core::{core_access::{CoreAccess, RuntimeError, RuntimeResult}, name_owner::FindName, ScriptPreCallDecision};
use hp2_ui::{BlendMode, Color, DrawCmd, Fit, Font, Rect, Size, Store, TextAlign, TextureRef, Ui, col, label};

#[path = "ui_spell_selector.rs"]
mod spell_selector;

#[path = "ui_magic_strength.rs"]
mod magic_strength;
#[path = "ui_countdown.rs"]
mod countdown;

#[path = "ui_player_health.rs"]
mod player_health;
#[path = "ui_enemy_health.rs"]
mod enemy_health;
#[path = "ui_status_groups.rs"]
mod status_groups;
#[path = "ui_vendor.rs"]
mod vendor;
#[path = "ui_pickups.rs"]
mod pickups;
#[path = "ui_popups.rs"]
mod popups;
#[path = "ui_quidditch_bar.rs"]
mod quidditch_bar;
#[path = "ui_quidditch_score.rs"]
mod quidditch_score;
#[path = "ui_challenge_score.rs"]
mod challenge_score;
#[path = "ui_spell_lesson.rs"]
mod spell_lesson;
#[path = "ui_cutscene.rs"]
mod cutscene;
#[path = "ui_muggle_meter.rs"]
mod muggle_meter;
#[path = "ui_extra_hud.rs"]
mod extra_hud;
#[path = "ui_ceremony.rs"]
mod ceremony;
#[path = "ui_weapon_overlay.rs"]
mod weapon_overlay;

use crate::{
    stock_graphics_menu::{field, is_a, live, object, prop, read_boolean},
    ui_host::{find_texture, name_of, render_commands, DrawTarget, HostMetrics},
};

/// Stock border slide: 25 steps at the 30 fps the game was tuned for.
const SLIDE_SECONDS: f32 = 25. / 30.;
const SUBTITLE_SHADOW: Color = Color(0, 0, 0, 255);

fn enabled() -> bool {
    std::env::var_os("HP2_STOCK_HUD").is_none()
}


struct HudGuards<A, B> { _pre: A, _components: B }
impl<A, B> Drop for HudGuards<A, B> { fn drop(&mut self) {} }

fn warn(a: CoreAccess<'_>, error: &impl std::fmt::Display) {
    if let Ok(category) = a.intern_str("Warning", FindName::Add) {
        let _ = a.emit_log(category, &format!("Rust HUD: {error}").chars().map(u32::from).collect::<Vec<_>>());
    }
}

unsafe fn f32_of(a: CoreAccess<'_>, o: *mut UObject, name: &str) -> RuntimeResult<f32> {
    Ok(unsafe { prop(a, o, name, "Core.FloatProperty", 4)?.cast::<f32>().read_unaligned() })
}
unsafe fn set_f32(a: CoreAccess<'_>, o: *mut UObject, name: &str, value: f32) -> RuntimeResult<()> {
    unsafe { prop(a, o, name, "Core.FloatProperty", 4)?.cast::<f32>().write_unaligned(value) };
    Ok(())
}
unsafe fn int_of(a: CoreAccess<'_>, o: *mut UObject, name: &str) -> RuntimeResult<i32> {
    Ok(unsafe { prop(a, o, name, "Core.IntProperty", 4)?.cast::<i32>().read_unaligned() })
}

/// A HUD canvas: draws in pixels with the canvas' own natives.
pub(crate) struct CanvasTarget {
    pub(crate) canvas: *mut UObject,
    /// Render style for tiles; `None` keeps the canvas' current style (as `DrawIcon` does).
    pub(crate) tile_style: Option<u8>,
    /// Font slots: 0 big, 1 medium, 2 small, 3 tiny (the console's localized fonts).
    pub(crate) fonts: [*mut UObject; 4],
}

impl CanvasTarget {
    pub(crate) unsafe fn set_pos(&self, a: CoreAccess<'_>, x: f32, y: f32) -> RuntimeResult<()> {
        unsafe {
            set_f32(a, self.canvas, "CurX", x)?;
            set_f32(a, self.canvas, "CurY", y)?;
        }
        Ok(())
    }
    pub(crate) unsafe fn set_color(&self, a: CoreAccess<'_>, color: [u8; 4]) -> RuntimeResult<()> {
        unsafe { prop(a, self.canvas, "DrawColor", "Core.StructProperty", 4)?.cast::<[u8; 4]>().write_unaligned(color) };
        Ok(())
    }
    pub(crate) unsafe fn set_font(&self, a: CoreAccess<'_>, font: Font) -> RuntimeResult<()> {
        let slot = match font {
            Font::Slot(n) => usize::from(n).min(3),
            Font::Bold | Font::Heading => 0,
            Font::Normal => 1,
        };
        unsafe { prop(a, self.canvas, "Font", "Core.ObjectProperty", size_of::<*mut UObject>())?.cast::<*mut UObject>().write_unaligned(self.fonts[slot]) };
        Ok(())
    }
    pub(crate) unsafe fn text_size(&self, a: CoreAccess<'_>, text: &str, font: Font) -> RuntimeResult<(f32, f32)> {
        unsafe { self.set_font(a, font)? };
        // Canvas natives read their arguments from script bytecode, so call their Rust bodies directly.
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let size = unsafe { crate::canvas_owner::native_text_size(a, self.canvas.cast(), &units)? };
        Ok(size.map_or((0., 0.), |(w, h)| (w as f32, h as f32)))
    }
    /// `ERenderStyle`: 1 normal, 2 masked (what the stock HUD text uses).
    pub(crate) unsafe fn set_style(&self, a: CoreAccess<'_>, style: u8) -> RuntimeResult<()> {
        unsafe { prop(a, self.canvas, "Style", "Core.ByteProperty", 1)?.write(style) };
        Ok(())
    }
    pub(crate) unsafe fn tile(&self, a: CoreAccess<'_>, tex: *mut UObject, dest: Rect, src: Rect) -> RuntimeResult<()> {
        unsafe {
            if let Some(style) = self.tile_style {
                self.set_style(a, style)?;
            }
            self.set_pos(a, dest.x, dest.y)?;
            crate::canvas_owner::native_draw_tile(a, self.canvas.cast(), tex.cast(), dest.w, dest.h, src.x, src.y, src.w, src.h)?;
        }
        Ok(())
    }
}

impl DrawTarget for CanvasTarget {
    unsafe fn fill(&self, a: CoreAccess<'_>, rect: Rect, color: [u8; 4]) -> RuntimeResult<()> {
        let white = unsafe { find_texture(a, "UWindow.WhiteTexture")? };
        unsafe {
            self.set_color(a, color)?;
            self.tile(a, white, rect, Rect::new(0., 0., 1., 1.))
        }
    }
    unsafe fn texture_object(&self, a: CoreAccess<'_>, name: &str) -> RuntimeResult<*mut UObject> {
        if let Some(index) = name.strip_prefix('#').and_then(|i| i.parse::<i32>().ok()) {
            let object = a.object_at(index).cast::<UObject>();
            return if object.is_null() { Err(RuntimeError::new("HUD texture is gone")) } else { Ok(object) };
        }
        unsafe { find_texture(a, name) }
    }
    unsafe fn segment(&self, a: CoreAccess<'_>, tex: *mut UObject, dest: Rect, src: Rect, color: [u8; 4], blend: BlendMode) -> RuntimeResult<()> {
        unsafe {
            self.set_color(a, color)?;
            if let Some(style) = crate::ui_host::canvas_blend(blend) {
                self.set_style(a, style)?;
                self.set_pos(a, dest.x, dest.y)?;
                crate::canvas_owner::native_draw_tile(a, self.canvas.cast(), tex.cast(), dest.w, dest.h, src.x, src.y, src.w, src.h)
            } else {
                self.tile(a, tex, dest, src)
            }
        }
    }
    unsafe fn text_at(&self, a: CoreAccess<'_>, x: f32, y: f32, text: &str, font: Font, color: [u8; 4]) -> RuntimeResult<()> {
        unsafe {
            self.set_font(a, font)?;
            self.set_color(a, color)?;
            self.set_style(a, 2)?;
            self.set_pos(a, x, y)?;
            let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
            crate::canvas_owner::draw_text(a, self.canvas.cast(), &units, false, 0)?;
        }
        Ok(())
    }
}

/// Saves the canvas state the stock HUD code expects to find unchanged, and restores it.
pub(crate) struct CanvasState {
    canvas: *mut UObject,
    font: *mut UObject,
    color: [u8; 4],
    style: u8,
    pos: (f32, f32),
}

impl CanvasState {
    pub(crate) unsafe fn save(a: CoreAccess<'_>, canvas: *mut UObject) -> RuntimeResult<Self> {
        unsafe {
            Ok(Self {
                canvas,
                font: object(a, canvas, "Font")?,
                color: prop(a, canvas, "DrawColor", "Core.StructProperty", 4)?.cast::<[u8; 4]>().read_unaligned(),
                style: prop(a, canvas, "Style", "Core.ByteProperty", 1)?.read(),
                pos: (f32_of(a, canvas, "CurX")?, f32_of(a, canvas, "CurY")?),
            })
        }
    }
    pub(crate) unsafe fn restore(&self, a: CoreAccess<'_>) -> RuntimeResult<()> {
        unsafe {
            prop(a, self.canvas, "Font", "Core.ObjectProperty", size_of::<*mut UObject>())?.cast::<*mut UObject>().write_unaligned(self.font);
            prop(a, self.canvas, "DrawColor", "Core.StructProperty", 4)?.cast::<[u8; 4]>().write_unaligned(self.color);
            prop(a, self.canvas, "Style", "Core.ByteProperty", 1)?.write(self.style);
            set_f32(a, self.canvas, "CurX", self.pos.0)?;
            set_f32(a, self.canvas, "CurY", self.pos.1)?;
        }
        Ok(())
    }
}

/// Whether the player has no control because a cutscene runs: Harry captured by a cut script (the
/// same test that draws the top letterbox) or the HUD in cutscene mode. Anything missing reads as
/// "not a cutscene".
unsafe fn in_cutscene(a: CoreAccess<'_>, console: *mut UObject) -> bool {
    unsafe {
        let viewport = object(a, console, "Viewport").unwrap_or(ptr::null_mut());
        if !live(a, viewport) { return false; }
        let player = object(a, viewport, "Actor").unwrap_or(ptr::null_mut());
        if !live(a, player) { return false; }
        if read_boolean(a, player, "bIsCaptured").unwrap_or(false) { return true; }
        let hud = object(a, player, "myHUD").unwrap_or(ptr::null_mut());
        live(a, hud) && read_boolean(a, hud, "bCutSceneMode").unwrap_or(false)
    }
}

/// Which touch layout fits what the player is doing. A spell lesson is `Harry.CurrSpellLesson`
/// (set by `StartSpellLearning`, cleared by `EndSpellLearning`); a duel is a `SpellSelector`
/// registered with the HUD (`HPHud.managerSpellSelector`, unregistered when it is destroyed).
/// Anything missing reads as "no".
unsafe fn touch_scene(a: CoreAccess<'_>, console: *mut UObject) -> hp2_platform::touch_controls::Scene {
    unsafe {
        let mut scene = hp2_platform::touch_controls::Scene { cutscene: in_cutscene(a, console), ..Default::default() };
        let viewport = object(a, console, "Viewport").unwrap_or(ptr::null_mut());
        if !live(a, viewport) { return scene; }
        let player = object(a, viewport, "Actor").unwrap_or(ptr::null_mut());
        if !live(a, player) { return scene; }
        let lesson = object(a, player, "CurrSpellLesson").unwrap_or(ptr::null_mut());
        scene.lesson = live(a, lesson);
        // Quidditch and the flying lessons possess a `BroomHarry`.
        scene.broom = crate::ui_host::class_name_of(a, player) == "BroomHarry";
        let hud = object(a, player, "myHUD").unwrap_or(ptr::null_mut());
        if live(a, hud) {
            let selector = object(a, hud, "managerSpellSelector").unwrap_or(ptr::null_mut());
            scene.duel = live(a, selector);
        }
        scene
    }
}

/// See [`vendor::restore_full_frame_pointer`]; runs after the console drew in its 4:3 region.
pub(crate) unsafe fn restore_vendor_pointer(a: CoreAccess<'_>, console: *mut UObject, offset: (f32, f32)) -> RuntimeResult<()> {
    unsafe { vendor::restore_full_frame_pointer(a, console, offset) }
}

/// A small white dot with a dark rim where the controller's menu pointer is.
unsafe fn paint_pad_cursor(a: CoreAccess<'_>, console: *mut UObject, canvas: *mut UObject) -> RuntimeResult<()> {
    unsafe {
        let (w, h) = (int_of(a, canvas, "SizeX")? as f32, int_of(a, canvas, "SizeY")? as f32);
        let (fx, fy) = hp2_platform::input_pump::menu_pointer_fraction();
        let (cx, cy) = (fx * w, fy * h);
        let font = |name: &str| object(a, console, name);
        let fonts = [font("LocalBigFont")?, font("LocalMedFont")?, font("LocalSmallFont")?, font("LocalTinyFont")?];
        let saved = CanvasState::save(a, canvas)?;
        let target = CanvasTarget { canvas, tile_style: Some(1), fonts };
        let result = (|| -> RuntimeResult<()> {
            let white = find_texture(a, "UWindow.WhiteTexture")?;
            let r = (h * 0.012).max(4.);
            for (radius, color) in [(r, [20u8, 20, 30, 255]), (r * 0.7, [255, 255, 255, 255])] {
                target.set_color(a, color)?;
                const ROWS: i32 = 10;
                for row in 0..ROWS {
                    let t = (row as f32 + 0.5) / ROWS as f32 * 2. - 1.;
                    let half = (1. - t * t).sqrt() * radius;
                    let y = cy + (t - 1. / ROWS as f32) * radius;
                    target.tile(a, white, Rect::new(cx - half, y, half * 2., radius * 2. / ROWS as f32 + 0.5), Rect::new(0., 0., 1., 1.))?;
                }
            }
            Ok(())
        })();
        saved.restore(a)?;
        result
    }
}

/// Draws the on-screen touch controls (`hp2_platform::touch_controls`) over the finished HUD.
/// Layout is in screen-height units, so one canvas pixel step differs per axis on stretched
/// windows; shapes are squares in screen space after the viewport stretch.
pub(crate) unsafe fn paint_touch_controls(a: CoreAccess<'_>, console: *mut UObject, canvas: *mut UObject) -> RuntimeResult<()> {
    if !hp2_platform::touch_controls::enabled() || hp2_platform::overlay_input::capturing() || !live(a, console) || !live(a, canvas) {
        return Ok(());
    }
    // Menus, the folio and other UWindow pages use the plain pointer instead. The game hides
    // its cursor on a touch screen, so a pad-driven pointer gets a small dot.
    if hp2_platform::game_controller::menu_mode() {
        if hp2_platform::game_controller::in_use() {
            unsafe { paint_pad_cursor(a, console, canvas)? };
        }
        return Ok(());
    }
    hp2_platform::touch_controls::request_scene(unsafe { touch_scene(a, console) });
    // Playing with a game controller hides the buttons until the screen is touched again.
    if hp2_platform::game_controller::in_use() { return Ok(()); }
    let items = hp2_platform::touch_controls::overlay();
    let aspect = hp2_platform::touch_controls::aspect();
    unsafe {
        let (w, h) = (int_of(a, canvas, "SizeX")? as f32, int_of(a, canvas, "SizeY")? as f32);
        let font = |name: &str| object(a, console, name);
        let fonts = [font("LocalBigFont")?, font("LocalMedFont")?, font("LocalSmallFont")?, font("LocalTinyFont")?];
        let saved = CanvasState::save(a, canvas)?;
        // Translucent style adds the colour, so dim colours read as a faint overlay.
        let target = CanvasTarget { canvas, tile_style: Some(3), fonts };
        // One tile per control from a pre-drawn atlas; per-row tiles (below) cost ~700 DrawTile
        // calls a frame, about a tenth of the game thread on a phone.
        if let Some(atlas) = touch_atlas::texture(a) {
            let result = (|| -> RuntimeResult<()> {
                target.set_color(a, [255, 255, 255, 255])?;
                let cell = touch_atlas::CELL as f32;
                let scale = cell / 2. / touch_atlas::RADIUS;
                for item in &items {
                    let (cx, cy) = (item.x / aspect * w, item.y * h);
                    let (rx, ry) = (item.r / aspect * w * scale, item.r * h * scale);
                    let column = touch_atlas::LABELS.iter().position(|l| *l == item.label).unwrap_or(0);
                    let (sx, sy) = touch_atlas::origin(column * 2 + usize::from(item.pressed));
                    target.tile(a, atlas, Rect::new(cx - rx, cy - ry, rx * 2., ry * 2.), Rect::new(sx, sy, cell, cell))?;
                    if let Some((kx, ky)) = item.knob {
                        let (kx, ky) = (kx / aspect * w, ky * h);
                        let (kr, kry) = (rx * 0.42, ry * 0.42);
                        let (sx, sy) = touch_atlas::origin(touch_atlas::KNOB);
                        target.tile(a, atlas, Rect::new(kx - kr, ky - kry, kr * 2., kry * 2.), Rect::new(sx, sy, cell, cell))?;
                    }
                }
                Ok(())
            })();
            saved.restore(a)?;
            return result;
        }
        let result = (|| -> RuntimeResult<()> {
            let white = find_texture(a, "UWindow.WhiteTexture")?;
            let fill = |rect: Rect, color: [u8; 4]| -> RuntimeResult<()> {
                if rect.w <= 0. || rect.h <= 0. { return Ok(()); }
                target.set_color(a, color)?;
                target.tile(a, white, rect, Rect::new(0., 0., 1., 1.))
            };
            // Horizontal spans of an ellipse; `hole` leaves a ring.
            let disc = |cx: f32, cy: f32, rx: f32, ry: f32, hole: f32, color: [u8; 4]| -> RuntimeResult<()> {
                const ROWS: i32 = 22;
                for row in 0..ROWS {
                    let t = (row as f32 + 0.5) / ROWS as f32 * 2. - 1.;
                    let half = (1. - t * t).sqrt() * rx;
                    let inner = if hole > 0. { (1. - (t / hole).powi(2)).max(0.).sqrt() * rx * hole } else { 0. };
                    let y = cy + (t - 1. / ROWS as f32) * ry;
                    let height = ry * 2. / ROWS as f32 + 0.5;
                    if inner > 0. {
                        fill(Rect::new(cx - half, y, half - inner, height), color)?;
                        fill(Rect::new(cx + inner, y, half - inner, height), color)?;
                    } else {
                        fill(Rect::new(cx - half, y, half * 2., height), color)?;
                    }
                }
                Ok(())
            };
            for item in &items {
                let (cx, cy) = (item.x / aspect * w, item.y * h);
                let (rx, ry) = (item.r / aspect * w, item.r * h);
                let on = item.pressed;
                disc(cx, cy, rx, ry, 0., if on { [70, 70, 110, 255] } else { [22, 22, 32, 255] })?;
                disc(cx, cy, rx, ry, 0.92, if on { [190, 190, 255, 255] } else { [110, 110, 140, 255] })?;
                if let Some((kx, ky)) = item.knob {
                    let (kx, ky) = (kx / aspect * w, ky * h);
                    disc(kx, ky, rx * 0.42, ry * 0.42, 0., [120, 120, 170, 255])?;
                } else if item.label.is_empty() {
                    disc(cx, cy, rx * 0.2, ry * 0.2, 0., [60, 60, 85, 255])?;
                }
                if let Some(rows) = touch_icon(item.label) {
                    let (cols, lines) = (rows[0].len() as f32, rows.len() as f32);
                    let cell_x = rx * 1.15 / cols;
                    let cell_y = ry * 1.15 / lines;
                    let (x0, y0) = (cx - cols * cell_x / 2., cy - lines * cell_y / 2.);
                    let color = if on { [255, 255, 255, 255] } else { [215, 215, 240, 255] };
                    for (ry_i, line) in rows.iter().enumerate() {
                        let bytes = line.as_bytes();
                        let mut c = 0;
                        while c < bytes.len() {
                            if bytes[c] != b'#' { c += 1; continue; }
                            let start = c;
                            while c < bytes.len() && bytes[c] == b'#' { c += 1; }
                            fill(Rect::new(x0 + start as f32 * cell_x, y0 + ry_i as f32 * cell_y, (c - start) as f32 * cell_x + 0.5, cell_y + 0.5), color)?;
                        }
                    }
                }
            }
            Ok(())
        })();
        saved.restore(a)?;
        result
    }
}

/// The touch controls pre-drawn into one texture: row 0 idle, row 1 pressed, one column per
/// label (column 0 is the stick base), and the stick knob at row 2, column 0. Built once as a
/// 24-bit BMP in the private files dir and imported like the game's own `CreateTextureFromBMP`;
/// `None` (and the per-row fallback) if that fails.
mod touch_atlas {
    use super::*;

    /// 256 texels per button: the large CAST button is ~300 px across on a phone.
    pub(super) const CELL: u32 = 256;
    /// Button radius inside its cell, in texels (the rest is antialiasing margin).
    pub(super) const RADIUS: f32 = 122.;
    pub(super) const LABELS: [&str; 13] = ["", "CAST", "JUMP", "SPELL", "POTION", "MAP", "SKIP", "II", "UP", "DOWN", "LEFT", "RIGHT", "GRAB"];
    /// 8 x 4 cells (2048 x 1024, power of two): 26 button cells and the knob.
    const WIDTH: u32 = CELL * 8;
    const HEIGHT: u32 = CELL * 4;

    thread_local! {
        /// (object, index) of the imported texture, or (0, -1) after a failed import.
        static TEXTURE: std::cell::Cell<(usize, i32)> = const { std::cell::Cell::new((0, 0)) };
    }

    pub(super) fn texture(a: CoreAccess<'_>) -> Option<*mut UObject> {
        let (object, index) = TEXTURE.with(std::cell::Cell::get);
        if index < 0 {
            return None;
        }
        if object != 0 && a.object_at(index) == object as *mut UObject {
            return Some(object as *mut UObject);
        }
        let built = unsafe { import(a) };
        if let Err(error) = &built {
            eprintln!("HP2_TOUCH atlas unavailable: {error:?}");
        }
        let texture = built.ok().filter(|t| !t.is_null());
        TEXTURE.with(|cell| cell.set(texture.map_or((0, -1), |t| (t as usize, unsafe { (*t).index }))));
        texture
    }

    unsafe fn import(a: CoreAccess<'_>) -> RuntimeResult<*mut UObject> {
        let dir = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let path = dir.join("hp2_touch_atlas.bmp");
        std::fs::write(&path, bmp(&pixels())).map_err(|e| RuntimeError::new(&format!("touch atlas write: {e}")))?;
        let fstring = |text: &str| -> Vec<u32> { text.chars().map(u32::from).chain([0]).collect() };
        let mut name = fstring("HP2TouchAtlas");
        let mut file = fstring(&path.to_string_lossy());
        let array = |units: &mut Vec<u32>| hp2_abi::engine::generated::TArrayRaw { data: units.as_mut_ptr().cast(), num: units.len() as i32, max: units.len() as i32 };
        let (name_array, file_array) = (array(&mut name), array(&mut file));
        let texture = unsafe { crate::texture_owner::image::from_bmp(a, &name_array, &file_array)? };
        if !texture.is_null() {
            unsafe { a.add_root(texture) };
        }
        Ok(texture)
    }

    /// Top-left texel of atlas cell `index`: label `i` idle is `2 * i`, pressed `2 * i + 1`, the
    /// stick knob is [`KNOB`].
    pub(super) fn origin(index: usize) -> (f32, f32) {
        let columns = (WIDTH / CELL) as usize;
        (((index % columns) as u32 * CELL) as f32, ((index / columns) as u32 * CELL) as f32)
    }
    pub(super) const KNOB: usize = LABELS.len() * 2;

    /// Row-major RGB, top row first. The atlas is drawn with the translucent (additive) style,
    /// so black is transparent and every colour brightens the scene below: fills stay dark.
    fn pixels() -> Vec<[u8; 3]> {
        let mut image = vec![[0u8; 3]; (WIDTH * HEIGHT) as usize];
        let mut cell = |index: usize, shade: &dyn Fn(f32, f32) -> [f32; 3]| {
            let (ox, oy) = origin(index);
            let half = CELL as f32 / 2.;
            for y in 0..CELL {
                for x in 0..CELL {
                    // Centre of the texel in radius units (u right, v down).
                    let u = (x as f32 + 0.5 - half) / RADIUS;
                    let v = (y as f32 + 0.5 - half) / RADIUS;
                    let c = shade(u, v);
                    let out = &mut image[((oy as u32 + y) * WIDTH + ox as u32 + x) as usize];
                    for i in 0..3 { out[i] = c[i].round().clamp(0., 255.) as u8; }
                }
            }
        };
        for (column, label) in LABELS.iter().enumerate() {
            for on in [false, true] {
                cell(column * 2 + usize::from(on), &|u, v| button(label, on, u, v));
            }
        }
        cell(KNOB, &knob);
        image
    }

    /// Coverage (0..1) of a shape with signed distance `d` (radius units), antialiased over a texel.
    fn cover(d: f32) -> f32 {
        (0.5 - d * RADIUS).clamp(0., 1.)
    }

    fn mix(c: &mut [f32; 3], color: [f32; 3], amount: f32) {
        for i in 0..3 { c[i] += color[i] * amount; }
    }

    fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
    }

    /// A round glass button: a dark fill that lightens towards the rim, a soft highlight at the
    /// top, a crisp rim and the glyph with a faint glow.
    fn button(label: &str, on: bool, u: f32, v: f32) -> [f32; 3] {
        let r = u.hypot(v);
        let disc = cover(r - 1.);
        let mut c = [0f32; 3];
        if disc <= 0. { return c; }
        let (centre, edge) = if on { ([46., 50., 92.], [70., 76., 130.]) } else { ([10., 11., 20.], [26., 28., 48.]) };
        mix(&mut c, lerp3(centre, edge, r * r), disc);
        // Highlight: a soft ellipse in the upper part, as if lit from above.
        let hl = 1. - ((u / 0.75).powi(2) + ((v + 0.52) / 0.34).powi(2)).sqrt();
        if hl > 0. { mix(&mut c, if on { [40., 42., 70.] } else { [22., 23., 36.] }, hl.powf(1.5) * disc); }
        // Rim: a bright ring with a thin dark gap inside it.
        let rim = cover((r - 0.955).abs() - 0.035);
        mix(&mut c, if on { [190., 200., 255.] } else { [118., 124., 168.] }, rim);
        if on {
            let glow = (1. - ((r - 0.955).abs() / 0.12)).clamp(0., 1.);
            mix(&mut c, [40., 46., 90.], glow * glow * disc);
        }
        if label.is_empty() {
            // Stick base: four small direction marks near the rim.
            mix(&mut c, [70., 74., 110.], cover(direction_marks(u, v)));
            return c;
        }
        if label == "CAST" {
            // CAST can be held and dragged to aim: the same marks as the stick base.
            mix(&mut c, if on { [120., 128., 190.] } else { [70., 74., 110.] }, cover(direction_marks(u, v)));
        }
        let d = glyph(label, u, v);
        let ink = cover(d);
        let halo = (1. - (d / 0.12).clamp(0., 1.)).powi(2) * (1. - ink);
        mix(&mut c, if on { [70., 76., 140.] } else { [36., 38., 70.] }, halo);
        mix(&mut c, if on { [255., 255., 255.] } else { [222., 226., 245.] }, ink);
        c
    }

    /// Four small triangles near the rim, one pointing outwards along each axis.
    fn direction_marks(u: f32, v: f32) -> f32 {
        (0..4).map(|k| {
            let (s, co) = (k as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
            let (pu, pv) = (u * co + v * s, -u * s + v * co);
            tri(pu, pv, (0., -0.86), (0.09, -0.74), (-0.09, -0.74))
        }).fold(f32::MAX, f32::min)
    }

    fn knob(u: f32, v: f32) -> [f32; 3] {
        let r = u.hypot(v);
        let disc = cover(r - 1.);
        let mut c = lerp3([150., 154., 210.], [84., 88., 140.], r * r);
        for x in &mut c { *x *= disc; }
        let hl = 1. - ((u / 0.6).powi(2) + ((v + 0.45) / 0.3).powi(2)).sqrt();
        if hl > 0. { mix(&mut c, [50., 50., 70.], hl.powf(1.5)); }
        mix(&mut c, [70., 72., 100.], cover((r - 0.94).abs() - 0.05));
        c
    }

    /// Signed distance (radius units, negative inside) of the glyph of `label`.
    fn glyph(label: &str, u: f32, v: f32) -> f32 {
        match label {
            "CAST" => {
                // A wand with a four-pointed sparkle at its tip, handle bottom right.
                let u = -u;
                let stick = capsule(u, v, (-0.44, 0.44), (0.10, -0.10), 0.05);
                let handle = capsule(u, v, (-0.44, 0.44), (-0.22, 0.22), 0.085);
                let sparkle = star(u - 0.27, -(v + 0.27), 0.30, 4, 3.6);
                stick.min(handle).min(sparkle)
            }
            "JUMP" => {
                // Two stacked chevrons.
                let chevron = |y: f32| capsule(u, v, (-0.32, y + 0.17), (0., y - 0.15), 0.075)
                    .min(capsule(u, v, (0., y - 0.15), (0.32, y + 0.17), 0.075));
                chevron(-0.12).min(chevron(0.22))
            }
            "SPELL" => star(u, -(v - 0.04), 0.52, 5, 3.0) - 0.02,
            "POTION" => {
                // Flask outline with liquid in the lower half of the bulb.
                let bulb = (u.hypot(v - 0.17) - 0.34).min(rbox(u, v + 0.20, 0.10, 0.17, 0.0));
                let rim = rbox(u, v + 0.41, 0.16, 0.05, 0.03);
                let outline = bulb.abs() - 0.045;
                let liquid = (u.hypot(v - 0.17) - 0.24).max(0.1 - v);
                outline.min(rim).min(liquid)
            }
            "MAP" => {
                // A map folded in three panels.
                let xs = [-0.5, -0.167, 0.167, 0.5];
                let tops = [-0.30, -0.40, -0.30, -0.40];
                (0..3).map(|i| {
                    let (x0, x1, t0, t1) = (xs[i], xs[i + 1], tops[i], tops[i + 1]);
                    polygon(u, v, &[(x0, t0), (x1, t1), (x1, t1 + 0.70), (x0, t0 + 0.70)]) + 0.022
                }).fold(f32::MAX, f32::min)
            }
            "SKIP" => {
                let a = tri(u, v, (-0.50, -0.30), (-0.08, 0.), (-0.50, 0.30));
                let b = tri(u, v, (-0.10, -0.30), (0.32, 0.), (-0.10, 0.30));
                let bar = rbox(u - 0.42, v, 0.06, 0.30, 0.02);
                a.min(b).min(bar) - 0.015
            }
            "II" => rbox(u - 0.17, v, 0.085, 0.34, 0.04).min(rbox(u + 0.17, v, 0.085, 0.34, 0.04)),
            "GRAB" => {
                // An open hand: palm, four fingers and the thumb out to the left.
                let palm = rbox(u + 0.01, v - 0.17, 0.235, 0.21, 0.09);
                let fingers = [(-0.175, -0.33), (-0.06, -0.45), (0.06, -0.43), (0.175, -0.31)]
                    .iter()
                    .map(|&(x, top)| capsule(u, v, (x, 0.05), (x, top), 0.052))
                    .fold(f32::MAX, f32::min);
                let thumb = capsule(u, v, (-0.20, 0.18), (-0.43, -0.04), 0.06);
                palm.min(fingers).min(thumb)
            }
            "UP" => arrow(u, v),
            "DOWN" => arrow(u, -v),
            "LEFT" => arrow(v, u),
            "RIGHT" => arrow(v, -u),
            _ => f32::MAX,
        }
    }

    /// An arrow pointing up (towards negative v).
    fn arrow(u: f32, v: f32) -> f32 {
        let head = tri(u, v, (0., -0.52), (0.44, -0.04), (-0.44, -0.04));
        let shaft = rbox(u, v - 0.20, 0.15, 0.27, 0.03);
        head.min(shaft) - 0.02
    }

    fn capsule(u: f32, v: f32, a: (f32, f32), b: (f32, f32), r: f32) -> f32 {
        let (pu, pv, bu, bv) = (u - a.0, v - a.1, b.0 - a.0, b.1 - a.1);
        let h = ((pu * bu + pv * bv) / (bu * bu + bv * bv)).clamp(0., 1.);
        (pu - bu * h).hypot(pv - bv * h) - r
    }

    /// Box centred at the origin with half sizes `hx`, `hy` and corner radius `r`.
    fn rbox(u: f32, v: f32, hx: f32, hy: f32, r: f32) -> f32 {
        let (dx, dy) = (u.abs() - hx + r, v.abs() - hy + r);
        dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - r
    }

    fn tri(u: f32, v: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
        polygon(u, v, &[a, b, c])
    }

    /// Exact signed distance to a simple polygon (Inigo Quilez).
    fn polygon(u: f32, v: f32, points: &[(f32, f32)]) -> f32 {
        let mut d = (u - points[0].0).powi(2) + (v - points[0].1).powi(2);
        let mut s = 1f32;
        let mut j = points.len() - 1;
        for i in 0..points.len() {
            let (vi, vj) = (points[i], points[j]);
            let (eu, ev) = (vj.0 - vi.0, vj.1 - vi.1);
            let (wu, wv) = (u - vi.0, v - vi.1);
            let h = ((wu * eu + wv * ev) / (eu * eu + ev * ev)).clamp(0., 1.);
            d = d.min((wu - eu * h).powi(2) + (wv - ev * h).powi(2));
            let c = [v >= vi.1, v < vj.1, eu * wv > ev * wu];
            if c.iter().all(|&x| x) || c.iter().all(|&x| !x) { s = -s; }
            j = i;
        }
        s * d.sqrt()
    }

    /// Star with `n` points of outer radius `r`; `m` in `2..=n` sets the sharpness (Inigo Quilez).
    /// The first point is along +y of the given coordinates.
    fn star(x: f32, y: f32, r: f32, n: u32, m: f32) -> f32 {
        use std::f32::consts::PI;
        let an = PI / n as f32;
        let en = PI / m;
        let (acs, ecs) = ((an.cos(), an.sin()), (en.cos(), en.sin()));
        let bn = x.atan2(y).rem_euclid(2. * an) - an;
        let len = x.hypot(y);
        let (mut px, mut py) = (len * bn.cos() - r * acs.0, len * bn.sin().abs() - r * acs.1);
        let t = (-(px * ecs.0 + py * ecs.1)).clamp(0., r * acs.1 / ecs.1);
        px += ecs.0 * t;
        py += ecs.1 * t;
        px.hypot(py) * px.signum()
    }

    /// A bottom-up 24-bit BMP. The importer copies the three bytes of each pixel verbatim into the
    /// R, G, B bytes of an RGBA8 texture, so they are stored as R, G, B here (not BMP's B, G, R).
    fn bmp(rgb: &[[u8; 3]]) -> Vec<u8> {
        let data_len = (WIDTH * HEIGHT * 3) as usize;
        let mut out = Vec::with_capacity(54 + data_len);
        let u32le = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(b"BM");
        u32le(&mut out, 54 + data_len as u32);
        u32le(&mut out, 0);
        u32le(&mut out, 54);
        u32le(&mut out, 40);
        u32le(&mut out, WIDTH);
        u32le(&mut out, HEIGHT);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        for _ in 0..6 { u32le(&mut out, 0); }
        for y in (0..HEIGHT).rev() {
            for x in 0..WIDTH {
                out.extend_from_slice(&rgb[(y * WIDTH + x) as usize]);
            }
        }
        out
    }
}

/// Pixel icons of the touch buttons, keyed by `touch_controls::Item::label`.
fn touch_icon(label: &str) -> Option<&'static [&'static str]> {
    Some(match label {
        // Broom action: an open hand (kick a rival, catch the Snitch).
        "GRAB" => &[
            "....#......",
            "..#.#.#....",
            "..#.#.#.#..",
            "..#.#.#.#..",
            "..#.#.#.#..",
            "#.#######..",
            "##.######..",
            ".########..",
            "..#######..",
            "...#####...",
            "...#####...",
        ],
        "CAST" => &[
            "...#.......",
            "..###......",
            ".#####.....",
            "..###......",
            "...#.#.....",
            "......#....",
            ".......#...",
            "........#..",
            ".........#.",
            "..........#",
        ],
        "JUMP" => &[
            ".....#.....",
            "....###....",
            "...#####...",
            "..#######..",
            ".#########.",
            "....###....",
            "....###....",
            "....###....",
            "....###....",
        ],
        "SPELL" => &[
            ".....#.....",
            ".....#.....",
            "....###....",
            "....###....",
            "###########",
            ".#########.",
            "..#######..",
            ".####.####.",
            ".##.....##.",
            "#.........#",
        ],
        "POTION" => &[
            "....###....",
            "....###....",
            "....###....",
            "...#####...",
            "..#######..",
            ".#########.",
            ".#########.",
            ".#########.",
            "..#######..",
        ],
        "MAP" => &[
            "###########",
            "#.##.#.##.#",
            "#.##.#.##.#",
            "#.##.#.##.#",
            "#.##.#.##.#",
            "#.##.#.##.#",
            "###########",
        ],
        "SKIP" => &[
            "#....#.....#",
            "##...##....#",
            "###..###...#",
            "####.####..#",
            "###..###...#",
            "##...##....#",
            "#....#.....#",
        ],
        "II" => &[
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
            "###..###",
        ],
        // Spell lesson arrows.
        "UP" => &[
            ".....#.....",
            "....###....",
            "...#####...",
            "..#######..",
            ".#########.",
            "###########",
            "...#####...",
            "...#####...",
            "...#####...",
            "...#####...",
        ],
        "DOWN" => &[
            "...#####...",
            "...#####...",
            "...#####...",
            "...#####...",
            "###########",
            ".#########.",
            "..#######..",
            "...#####...",
            "....###....",
            ".....#.....",
        ],
        "LEFT" => &[
            ".....#....",
            "....##....",
            "...###....",
            "..########",
            ".#########",
            "##########",
            ".#########",
            "..########",
            "...###....",
            "....##....",
            ".....#....",
        ],
        "RIGHT" => &[
            "....#.....",
            "....##....",
            "....###...",
            "########..",
            "#########.",
            "##########",
            "#########.",
            "########..",
            "....###...",
            "....##....",
            "....#.....",
        ],
        _ => return None,
    })
}

/// Splits `text` into lines no wider than `width`. Words wider than a line stay on their own line.
fn wrap(text: &str, width: f32, measure: &mut dyn FnMut(&str) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if !line.is_empty() && measure(&candidate) > width {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

thread_local! {
    static METRICS: HostMetrics = HostMetrics::default();
    /// Last game time each manager's border slide was advanced at.
    static SLIDE_CLOCK: RefCell<HashMap<i32, f32>> = RefCell::new(HashMap::new());
}

unsafe fn player_fonts(a: CoreAccess<'_>, pawn: *mut UObject) -> RuntimeResult<[*mut UObject; 4]> {
    if !live(a, pawn) {
        return Err(RuntimeError::new("HUD owner unavailable"));
    }
    let player = unsafe { object(a, pawn, "Player")? };
    let console = unsafe { object(a, player, "Console")? };
    if !live(a, console) {
        return Err(RuntimeError::new("HUD console unavailable"));
    }
    let font = |name: &str| unsafe { object(a, console, name) };
    Ok([font("LocalBigFont")?, font("LocalMedFont")?, font("LocalSmallFont")?, font("LocalTinyFont")?])
}

unsafe fn param_object(a: CoreAccess<'_>, f: *mut UFunction, params: *const u8, size: usize, name: &str) -> Option<*mut UObject> {
    let expected = usize::from(unsafe { (*f).parms_size });
    if params.is_null() || size < expected {
        return None;
    }
    let offset = unsafe { field(a, f.cast(), name, "Core.ObjectProperty", size_of::<*mut c_void>(), expected, true) }.ok()?;
    Some(unsafe { params.add(offset).cast::<*mut UObject>().read_unaligned() })
}

/// The letterbox borders.
unsafe fn draw_border(a: CoreAccess<'_>, manager: *mut UObject, canvas: *mut UObject) -> RuntimeResult<()> {
    let (w, h) = unsafe { (int_of(a, canvas, "SizeX")? as f32, int_of(a, canvas, "SizeY")? as f32) };
    let height = unsafe { f32_of(a, manager, "fCurrBorderHeight")? };
    let level = unsafe { object(a, manager, "Level")? };
    let harry = unsafe { object(a, level, "PlayerHarryActor")? };
    let captured = live(a, harry) && unsafe { read_boolean(a, harry, "bIsCaptured") }.unwrap_or(false);
    if std::env::var_os("HP2_HUD_TRACE").is_some() {
        static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
            let both = unsafe { read_boolean(a, manager, "bBothBordersActive") }.unwrap_or(false);
            let popup = unsafe { read_boolean(a, manager, "bPopupBorderActive") }.unwrap_or(false);
            eprintln!("HP2_HUD DrawBorder height={height} captured={captured} both={both} popup={popup} manager={}", unsafe { (*manager).index });
        }
    }
    let border = unsafe { object(a, manager, "textureBorder")? };
    let target = CanvasTarget { canvas, tile_style: Some(1), fonts: [ptr::null_mut(); 4] };
    let mut rects = vec![Rect::new(0., h - height, w, height)];
    if captured {
        rects.push(Rect::new(0., 0., w, height));
    }
    for rect in rects {
        if rect.h <= 0. {
            continue;
        }
        if live(a, border) {
            unsafe { target.segment(a, border, rect, Rect::new(0., 0., 1., 1.), [255; 4], BlendMode::Inherit)? };
        } else {
            unsafe { target.fill(a, rect, [0, 0, 0, 255])? };
        }
    }
    Ok(())
}

/// Draws `text` wrapped and centred inside the band `x0..w - x0`, `top..top + height`, with a
/// drop shadow. The largest of `fonts` whose lines fit the band is used. Short blocks are centred
/// vertically (subtitles); taller ones start at the top (folio card descriptions).
unsafe fn draw_wrapped(a: CoreAccess<'_>, target: &CanvasTarget, text: &str, x0: f32, top: f32, height: f32, color: Color, fonts: &[Font]) -> RuntimeResult<()> {
    let (w, h) = unsafe { (int_of(a, target.canvas, "SizeX")? as f32, int_of(a, target.canvas, "SizeY")? as f32) };
    if text.trim().is_empty() || height <= 0. {
        return Ok(());
    }
    // Like the stock routine, lines are centred in `0..w - x0`.
    let band = (w - x0).max(1.);
    let margin = (w * 0.04).max(16.);
    let mut chosen = None;
    for &font in fonts {
        let mut error = None;
        let mut measure = |s: &str| match unsafe { target.text_size(a, s, font) } {
            Ok((tw, _)) => tw,
            Err(e) => {
                error = Some(e);
                0.
            }
        };
        let lines = wrap(text, band - 2. * margin, &mut measure);
        if let Some(e) = error {
            return Err(e);
        }
        let line_h = unsafe { target.text_size(a, "Ag", font)? }.1;
        let fits = line_h * lines.len() as f32 <= height - 2.;
        chosen = Some((font, lines, line_h));
        if fits {
            break;
        }
    }
    let Some((font, lines, line_h)) = chosen else { return Ok(()) };
    let block_h = line_h * lines.len() as f32;
    // Subtitle-sized bands are centred vertically; larger areas start at the top, as before.
    let y0 = if height <= 4. * line_h && block_h <= height { top + (height - block_h) / 2. } else { top };
    // Plain data, so the view can be rebuilt (the Ui builds once at creation and again on resize).
    let mut rows: Vec<(String, Color, f32, f32)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let y = y0 + line_h * i as f32;
        rows.push((line.clone(), SUBTITLE_SHADOW, 1.5, y + 1.5));
        rows.push((line.clone(), color, 0., y));
    }
    let width = band;
    let metrics = METRICS.with(Clone::clone);
    let view = move || {
        col().children(rows.iter().map(|(text, color, x, y)| label(text).font(font).color(*color).text_align(TextAlign::Center).at(*x, *y).width(Size::Px(width)).height(Size::Px(line_h))))
    };
    let mut ui = Ui::new(Store::new(), view, metrics.clone());
    ui.resize(w, h);
    for (text, font) in ui.text_requests() {
        if !metrics.knows(&text, font) {
            metrics.learn(&text, font, unsafe { target.text_size(a, &text, font)? });
        }
    }
    ui.relayout();
    let commands = ui.draw();
    unsafe { render_commands(target, a, &commands, &metrics) }
}

/// `HPHud.DrawCutStyleText(Canvas, strText, nXPos, nYPos, nHeight, colorText, optional fontText)`.
unsafe fn draw_cut_style_text(a: CoreAccess<'_>, hud: *mut UObject, function: *mut UFunction, params: *const u8, size: usize, canvas: *mut UObject) -> RuntimeResult<()> {
    let expected = usize::from(unsafe { (*function).parms_size });
    if params.is_null() || size < expected {
        return Err(RuntimeError::new("DrawCutStyleText frame"));
    }
    let at = |name: &str, kind: &str, width: usize| unsafe { field(a, function.cast(), name, kind, width, expected, true) };
    let text = unsafe { params.add(at("strText", "Core.StrProperty", size_of::<hp2_abi::engine::generated::TArrayRaw>())?).cast::<hp2_abi::engine::generated::TArrayRaw>().read_unaligned() };
    let text: String = if text.num > 0 && !text.data.is_null() && text.num < 8192 {
        unsafe { std::slice::from_raw_parts(text.data.cast::<u32>(), text.num as usize) }.iter().take_while(|&&c| c != 0).filter_map(|&c| char::from_u32(c)).collect()
    } else {
        String::new()
    };
    let x = unsafe { params.add(at("nXPos", "Core.IntProperty", 4)?).cast::<i32>().read_unaligned() } as f32;
    let y = unsafe { params.add(at("nYPos", "Core.IntProperty", 4)?).cast::<i32>().read_unaligned() } as f32;
    let height = unsafe { params.add(at("nHeight", "Core.IntProperty", 4)?).cast::<i32>().read_unaligned() } as f32;
    let color = unsafe { params.add(at("colorText", "Core.StructProperty", 4)?).cast::<[u8; 4]>().read_unaligned() };
    let given = unsafe { params.add(at("fontText", "Core.ObjectProperty", size_of::<*mut UObject>())?).cast::<*mut UObject>().read_unaligned() };
    let owner = unsafe { object(a, hud, "Owner")? };
    let mut target = CanvasTarget { canvas, tile_style: Some(1), fonts: unsafe { player_fonts(a, owner)? } };
    // A caller-chosen font is tried first; the stock fallbacks follow (medium, small, tiny).
    let mut fonts = vec![Font::Slot(1), Font::Slot(2), Font::Slot(3)];
    if live(a, given) {
        target.fonts[0] = given;
        fonts.insert(0, Font::Slot(0));
    }
    unsafe { draw_wrapped(a, &target, &text, x, y, height, Color(color[0], color[1], color[2], 255), &fonts) }
}

/// Typed counter composition; unsupported routes decline before callbacks or painting.
unsafe fn status_callback(a: CoreAccess<'_>, item: *mut UObject, function: *mut UFunction, params: *const u8, size: usize, canvas: *mut UObject, name: &str) -> RuntimeResult<ScriptPreCallDecision> {
    let with_icon = name == "DrawItem";
    let prepared = (|| -> RuntimeResult<Option<(i32, i32, f32, i32)>> {
        let expected = usize::from(unsafe { (*function).parms_size });
        if params.is_null() || size < expected { return Ok(None); }
        let at = |name: &str, kind: &str| unsafe { field(a, function.cast(), name, kind, 4, expected, true) };
        let x = unsafe { params.add(at("nCurrX", "Core.IntProperty")?).cast::<i32>().read_unaligned() };
        let y = unsafe { params.add(at("nCurrY", "Core.IntProperty")?).cast::<i32>().read_unaligned() };
        let scale = unsafe { params.add(at("fScaleFactor", "Core.FloatProperty")?).cast::<f32>().read_unaligned() };
        let supported = if with_icon { unsafe { status_groups::admits_item(a, item, canvas)? } }
            else { unsafe { status_groups::admits_specified_count(a, item, canvas)? } };
        if !supported { return Ok(None); }
        let count = if name == "DrawSpecifiedCount" {
            unsafe { params.add(at("nLocalCount", "Core.IntProperty")?).cast::<i32>().read_unaligned() }
        } else if with_icon { 0 } else { unsafe { int_of(a, item, "nCount")? } };
        Ok(Some((x, y, scale, count)))
    })();
    let (x, y, scale, count) = match prepared {
        Ok(Some(prepared)) => prepared,
        Ok(None) | Err(_) => return Ok(ScriptPreCallDecision::Continue),
    };
    if with_icon { unsafe { status_groups::draw_item(a, item, canvas, x, y, scale)? }; }
    else { unsafe { status_groups::draw_specified_count(a, item, canvas, x, y, scale, count)? }; }
    Ok(ScriptPreCallDecision::Consume)
}

/// Frame-rate independent replacement of the state functions `SlideIn/SlideOut.SetCurrBorderHeight`.
unsafe fn slide(a: CoreAccess<'_>, manager: *mut UObject, canvas: *mut UObject, growing: bool) -> RuntimeResult<()> {
    // The script's own maximum (retail scales it with the resolution).
    let mut max = 0_f32;
    unsafe { crate::ui_vm::invoke_virtual(a, manager, "GetMaxBorderHeight", &[("Canvas", crate::ui_vm::V::Obj(canvas))], &[], (&raw mut max).cast())? };
    if !max.is_finite() || max <= 0. {
        max = unsafe { int_of(a, canvas, "SizeY")? } as f32 / 8.;
    }
    let level = unsafe { object(a, manager, "Level")? };
    let now = unsafe { f32_of(a, level, "TimeSeconds")? };
    let index = unsafe { (*manager).index } * if growing { 1 } else { -1 };
    let dt = SLIDE_CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        let previous = clock.insert(index, now);
        clock.remove(&-index);
        previous.map_or(1. / 30., |p| (now - p).clamp(0., 0.25))
    });
    let step = max * dt / SLIDE_SECONDS;
    let current = unsafe { f32_of(a, manager, "fCurrBorderHeight")? };
    if std::env::var_os("HP2_HUD_TRACE").is_some() {
        eprintln!("HP2_HUD slide growing={growing} current={current} max={max} dt={dt} now={now} manager={}", unsafe { (*manager).index });
    }
    let next = if growing { (current + step).min(max) } else { (current - step).max(0.) };
    unsafe { set_f32(a, manager, "fCurrBorderHeight", next) }
}

/// Retail countdown placement. Keep the script's f32 order and int conversion.
fn timer_origin(size_x: i32, size_y: i32, scale: f32) -> (f32, f32) {
    let x = (size_x as f32 - 8.0 * scale - 205.0 * scale) as i32;
    let y = (size_y as f32 - 8.0 * scale - 58.0 * scale) as i32;
    (x as f32, y as f32)
}

fn timer_segment(remaining: f32, duration: f32) -> f32 {
    (remaining / duration) * 118.0
}




unsafe fn callback(a: CoreAccess<'_>, receiver: *mut UObject, function: *mut UFunction, params: *const u8, size: usize) -> RuntimeResult<ScriptPreCallDecision> {
    if receiver.is_null() || !live(a, receiver) {
        return Ok(ScriptPreCallDecision::Continue);
    }
    let name = name_of(a, function.cast());
    let Some(canvas) = (unsafe { param_object(a, function, params, size, "canvas").or_else(|| param_object(a, function, params, size, "Canvas")) }) else {
        return Ok(ScriptPreCallDecision::Continue);
    };
    if !live(a, canvas) {
        return Ok(ScriptPreCallDecision::Continue);
    }
    if matches!(name.as_str(), "DrawItem" | "DrawCount" | "DrawSpecifiedCount") {
        return unsafe { status_callback(a, receiver, function, params, size, canvas, &name) };
    }
    // Read-only admission ends before callbacks, measurements or painting.
    let admitted = (|| -> RuntimeResult<()> {
        unsafe {
            CanvasState::save(a, canvas)?;
            for field_name in ["SizeX", "SizeY"] { int_of(a, canvas, field_name)?; }
            for field_name in ["CurYL", "OrgX", "OrgY", "ClipX", "ClipY"] {
                f32_of(a, canvas, field_name)?;
            }
            match name.as_str() {
                "DrawBorder" => {
                    f32_of(a, receiver, "fCurrBorderHeight")?;
                    let level = object(a, receiver, "Level")?;
                    if !live(a, level) { return Err(RuntimeError::new("HUD level unavailable")); }
                    object(a, level, "PlayerHarryActor")?;
                    let border = object(a, receiver, "textureBorder")?;
                    if !live(a, border) { find_texture(a, "UWindow.WhiteTexture")?; }
                }
                "DrawCutStyleText" => {
                    for (field_name, kind, width) in [
                        ("strText", "Core.StrProperty", size_of::<hp2_abi::engine::generated::TArrayRaw>()),
                        ("nXPos", "Core.IntProperty", 4),
                        ("nYPos", "Core.IntProperty", 4),
                        ("nHeight", "Core.IntProperty", 4),
                        ("colorText", "Core.StructProperty", 4),
                        ("fontText", "Core.ObjectProperty", size_of::<*mut UObject>()),
                    ] { field(a, function.cast(), field_name, kind, width, size, true)?; }
                    let fonts = player_fonts(a, object(a, receiver, "Owner")?)?;
                    if fonts[1..].iter().any(|&font| !live(a, font)) {
                        return Err(RuntimeError::new("HUD fonts unavailable"));
                    }
                }
                "SetCurrBorderHeight" => {
                    f32_of(a, receiver, "fCurrBorderHeight")?;
                    let level = object(a, receiver, "Level")?;
                    if !live(a, level) { return Err(RuntimeError::new("HUD level unavailable")); }
                    f32_of(a, level, "TimeSeconds")?;
                    if a.find_object_function_by_name(receiver, a.intern_str("GetMaxBorderHeight", FindName::Find)?, false)?.is_null() {
                        return Err(RuntimeError::new("HUD border callback unavailable"));
                    }
                }
                _ => return Err(RuntimeError::new("Unsupported HUD drawing route")),
            }
        }
        Ok(())
    })();
    if let Err(error) = admitted {
        warn(a, &error);
        return Ok(ScriptPreCallDecision::Continue);
    }
    let result = (|| -> RuntimeResult<()> {
        match name.as_str() {
            "DrawBorder" | "DrawCutStyleText" => {
                let saved = unsafe { CanvasState::save(a, canvas)? };
                let drawn = if name == "DrawBorder" { unsafe { draw_border(a, receiver, canvas) } } else { unsafe { draw_cut_style_text(a, receiver, function, params, size, canvas) } };
                unsafe { saved.restore(a)? };
                if name == "DrawBorder" {
                    // The stock border leaves the canvas in normal style (it drew tiles); retail's
                    // subtitle text that follows relies on that.
                    unsafe { prop(a, canvas, "Style", "Core.ByteProperty", 1)?.write(1) };
                }
                drawn
            }
            "SetCurrBorderHeight" => {
                let state = name_of(a, unsafe { object(a, function.cast(), "Outer") }.unwrap_or(ptr::null_mut()));
                unsafe { slide(a, receiver, canvas, state == "SlideIn") }
            }
            _ => Ok(()),
        }
    })();
    result?;
    Ok(ScriptPreCallDecision::Consume)
}

unsafe fn find_function(a: CoreAccess<'_>, owner_path: &str, owner_class: &str, name: &str) -> RuntimeResult<*mut UFunction> {
    let Some(owner) = (unsafe { crate::ui_host::find_named(a, owner_class, owner_path)? }) else {
        return Ok(ptr::null_mut());
    };
    Ok(unsafe { crate::stock_graphics_menu::find_property(a, owner.cast(), name, "Core.Function")? }.cast::<UFunction>())
}

/// Take over the cutscene letterbox and subtitles for one draw.
pub(crate) unsafe fn install(a: CoreAccess<'_>) -> RuntimeResult<Option<impl Drop + '_>> {
    if !enabled() {
        return Ok(None);
    }
    let mut functions = Vec::new();
    for (owner, class, names) in [
        ("HGame.CutSceneManager", "Core.Class", &["DrawBorder"][..]),
        ("HGame.HPHud", "Core.Class", &["DrawCutStyleText"][..]),
        ("HGame.StatusItem", "Core.Class", &["DrawItem", "DrawCount", "DrawSpecifiedCount"][..]),
        ("HGame.CutSceneManager.SlideIn", "Core.State", &["SetCurrBorderHeight"][..]),
        ("HGame.CutSceneManager.SlideOut", "Core.State", &["SetCurrBorderHeight"][..]),
    ] {
        for name in names {
            let f = unsafe { find_function(a, owner, class, name)? };
            // Only functions this state or class declares itself (not an inherited empty stub).
            if !f.is_null() && unsafe { object(a, f.cast(), "Outer") }.ok().is_some_and(|o| name_of(a, o) == owner.rsplit('.').next().unwrap_or_default()) && !functions.contains(&f) {
                functions.push(f);
            }
        }
    }
    let pre = if functions.is_empty() { None } else {
        Some(unsafe { a.install_script_pre_observer("ui-hud", &functions, callback)? })
    };
    let selector = unsafe { spell_selector::install(a)? };
    let magic = unsafe { magic_strength::install(a)? };
    let timer = unsafe { countdown::install(a)? };
    let player_health = unsafe { player_health::install(a)? };
    let enemy_health = unsafe { enemy_health::install(a)? };
    let status = unsafe { status_groups::install(a)? };
    let vendor = unsafe { vendor::install(a)? };
    let pickups = unsafe { pickups::install(a)? };
    let popups = unsafe { popups::install(a)? };
    let quidditch_bar = unsafe { quidditch_bar::install(a)? };
    let quidditch_score = unsafe { quidditch_score::install(a)? };
    let challenge = unsafe { challenge_score::install(a)? };
    let lesson = unsafe { spell_lesson::install(a)? };
    let cutscene = unsafe { cutscene::install(a)? };
    let muggle = unsafe { muggle_meter::install(a)? };
    let extra = unsafe { extra_hud::install(a)? };
    let ceremony = unsafe { ceremony::install(a)? };
    let weapon = unsafe { weapon_overlay::install(a)? };
    if pre.is_none() && selector.is_none() && magic.is_none() && timer.is_none()
        && player_health.is_none() && enemy_health.is_none() && status.is_none()
        && vendor.is_none() && pickups.is_none() && popups.is_none()
        && quidditch_bar.is_none() && quidditch_score.is_none() && challenge.is_none()
        && lesson.is_none() && cutscene.is_none() && muggle.is_none() && extra.is_none()
        && ceremony.is_none() && weapon.is_none() { return Ok(None); }
    Ok(Some(HudGuards { _pre: pre, _components: (
        (selector, magic, timer), (player_health, enemy_health),
        (status, vendor, pickups, popups), (quidditch_bar, quidditch_score, challenge, lesson),
        (cutscene, muggle, extra, ceremony, weapon),
    ) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_meter_retains_signed_geometry_and_tint() {
        magic_strength::assert_view();
    }

    #[test]
    fn countdown_rebuilds_bar_and_elapsed_views_without_clamping() {
        countdown::assert_view();
    }

    #[test]
    fn spell_selector_whole_view_preserves_retail_geometry() {
        spell_selector::assert_view();
    }


    #[test]
    fn player_health_preserves_bolt_count_boundaries_and_signed_regions() {
        player_health::assert_view();
    }

    #[test]
    fn enemy_health_preserves_source_clamp_and_frame_fill_geometry() {
        enemy_health::assert_view();
    }

    #[test]
    fn status_groups_preserve_layout_visibility_and_count_composition() {
        status_groups::assert_view();
    }

    #[test]
    fn vendor_preserves_whole_bar_geometry() {
        vendor::assert_view();
    }

    #[test]
    fn popups_preserve_pages_and_warning_branches() {
        popups::assert_view();
    }

    #[test]
    fn quidditch_bar_preserves_signed_progress_and_flash_geometry() {
        quidditch_bar::assert_view();
    }

    #[test]
    fn quidditch_score_preserves_opponent_and_tally_views() {
        quidditch_score::assert_view();
    }

    #[test]
    fn challenge_score_preserves_points_and_star_views() {
        challenge_score::assert_view();
    }

    #[test]
    fn spell_lesson_preserves_integer_half_centering() {
        spell_lesson::assert_view();
    }

    #[test]
    fn cutscene_preserves_comment_and_fast_forward_view() {
        cutscene::assert_view();
    }

    #[test]
    fn accessibility_options_and_palette_contracts() {
        crate::ui_accessibility::assert_contracts();
    }

    #[test]
    fn console_preserves_source_text_and_image_geometry() {
        crate::ui_console_views::assert_view();
    }

    #[test]
    fn ceremony_preserves_integer_centered_scripted_texture_score() {
        ceremony::assert_view();
    }

    #[test]
    fn weapon_overlay_geometry_clock_edges() {
        weapon_overlay::assert_edges();
    }

    #[test]
    fn empty_caption_preserves_actual_canvas_position_and_line_height() {
        use hp2_abi::engine::generated::UCanvas;
        let root = std::env::var_os("HP2_ARTIFACT_DIR").map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join(format!("hp2-ui-{}",std::process::id())))
            .join("empty-caption");
        std::fs::create_dir_all(root.join("System")).unwrap();
        std::fs::write(root.join("System/Default.ini"),"").unwrap();
        std::fs::write(root.join("System/DefUser.ini"),"").unwrap();
        let owner = crate::EngineOwner::new(hp2_core::core_access::CoreOptions {
            data_root:root.clone(),system_ini:root.join("System/Default.ini"),user_ini:root.join("System/DefUser.ini"),
            command_line:Vec::new(),output:|_,_,_|Ok(()),log_file:Some(std::fs::File::create(root.join("runtime.log")).unwrap()),
        }).unwrap();
        let a = owner.access();
        unsafe {
            let canvas = a.construct_object(a.native_class("Engine.Canvas").unwrap(),a.transient_package(),0,0,ptr::null_mut()).unwrap().cast::<UCanvas>();
            let font = a.construct_object(a.native_class("Engine.Font").unwrap(),a.transient_package(),0,0,ptr::null_mut()).unwrap();
            (*canvas).cur_x = 100.; (*canvas).cur_y = 101.; (*canvas).cur_yl = 7.;
            let target = CanvasTarget { canvas:canvas.cast(),tile_style:None,fonts:[font;4] };
            let metrics = HostMetrics::default(); metrics.learn("",Font::Slot(0),(0.,0.));
            let mut ui = Ui::new(Store::new(),|| col().children([label("").font(Font::Slot(0)).at(20.,30.).width(Size::Px(0.)).height(Size::Px(0.))]),metrics.clone());
            ui.resize(100.,100.); ui.relayout();
            render_commands(&target,a,&ui.draw(),&metrics).unwrap();
            assert_eq!(((*canvas).cur_x,(*canvas).cur_y,(*canvas).cur_yl),(20.,30.,7.));
            assert_eq!(ptr::addr_of!((*canvas).font).read_unaligned(),font.cast());
        }
    }

    #[test]
    fn muggle_meter_preserves_signed_detection_geometry() {
        muggle_meter::assert_view();
    }

    #[test]
    fn extra_hud_preserves_hoops_and_distinct_spell_icon() {
        extra_hud::assert_view();
    }


    #[test]
    fn retail_timer_origin_truncates_after_scaled_subtractions() {
        assert_eq!(timer_origin(1280, 720, 2.0), (854.0, 588.0));
        assert_eq!(timer_origin(640, 480, 0.75), (480.0, 430.0));
    }


    #[test]
    fn timer_segment_does_not_clamp_or_hide_zero_division() {
        assert_eq!(timer_segment(30.0, 60.0), 59.0);
        assert_eq!(timer_segment(90.0, 60.0), 177.0);
        assert!(timer_segment(1.0, 0.0).is_infinite());
        assert!(timer_segment(0.0, 0.0).is_nan());
    }

    #[test]
    fn wrap_breaks_on_words_and_keeps_long_words_whole() {
        let mut width = |s: &str| s.len() as f32;
        assert_eq!(wrap("the quick brown fox", 10., &mut width), vec!["the quick", "brown fox"]);
        assert_eq!(wrap("antidisestablishment is long", 10., &mut width), vec!["antidisestablishment", "is long"]);
        assert_eq!(wrap("a\nb", 10., &mut width), vec!["a", "b"]);
        assert!(wrap("   ", 10., &mut width).is_empty());
    }
}
