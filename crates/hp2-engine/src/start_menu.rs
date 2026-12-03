//! The start menu: New Game, Continue and a save-slot picker, drawn by the engine over the
//! `Startup.unr` backdrop instead of the stock level list.
//!
//! * Input comes from `hp2_platform::overlay_input` (touch, mouse, Back/Escape) while the menu
//!   captures it, so a tap never doubles as gameplay input.
//! * Drawing happens in the console's post-render hook ([`paint`]); anything that calls script
//!   (starting a game) runs from the engine tick ([`tick`]), never mid-frame.
//! * A slot is a `Save/Slot<n>` directory (see [`crate::save_slots`]). Picking one points
//!   `SaveSlotPath` at it, so the book autosave (`SaveGame(0)`) writes to the slot chosen here and
//!   Continue loads it with the stock `LoadGame 0`.
//!
//! On by default on Android; `HP2_START_MENU=1` enables it elsewhere, `=0` restores the stock list.
//! `HP2_NO_AUTOMENU` (launching a map directly) disables it too.

use std::{cell::RefCell, ptr};

use hp2_abi::engine::generated::UObject;
use hp2_core::core_access::{CoreAccess, RuntimeError, RuntimeResult};
use hp2_platform::overlay_input;
use hp2_ui::{Font, Rect};

use crate::{
    save_slots,
    start_menu_model::{Action, Geometry, Menu, Mode, Screen, Target, buttons, focused, go, handle},
    stock_graphics_menu::{live, object},
    ui_console_views as views,
    ui_hud::{CanvasState, CanvasTarget},
    ui_host::find_texture,
    ui_vm::{self, V},
};

/// The first level of a new game (the top entry of the stock level list).
const FIRST_MAP: &str = "PrivetDr.unr";
/// Frames of `Startup.unr` shown before the menu appears (the stock menu closes itself first).
const BOOT_FRAMES: u32 = 120;
/// Menu text is drawn this much larger than the console's own text scale.
const TEXT_BOOST: f32 = 1.5;

const GOLD: [u8; 4] = [226, 186, 86, 255];
const PARCHMENT: [u8; 4] = [238, 224, 190, 255];
const DIM: [u8; 4] = [138, 130, 118, 255];
const CRIMSON: [u8; 4] = [92, 20, 30, 255];
const CRIMSON_HOT: [u8; 4] = [150, 38, 48, 255];
const NIGHT: [u8; 4] = [20, 16, 30, 255];
const NIGHT_OFF: [u8; 4] = [34, 30, 40, 255];

pub(crate) fn enabled() -> bool {
    let wanted = match std::env::var("HP2_START_MENU").as_deref() {
        Ok("0") => false,
        Ok(_) => true,
        Err(_) => cfg!(target_os = "android"),
    };
    wanted && std::env::var_os("HP2_NO_AUTOMENU").is_none()
}

thread_local! { static MENU: RefCell<Menu> = const { RefCell::new(Menu::new()) }; }

/// Called every rendered frame with the console that draws the level action.
pub(crate) fn note_console(console: *mut UObject) {
    MENU.with(|m| {
        let mut m = m.borrow_mut();
        m.console = console as usize;
        m.frames = m.frames.saturating_add(1);
    });
}

/// Engine tick: opens the menu once `Startup.unr` has been showing for a moment, applies queued
/// input and runs the chosen action.
///
/// # Safety
/// Must be called from the engine tick, outside rendering.
pub(crate) unsafe fn tick(a: CoreAccess<'_>) {
    unsafe { trace_input(a) };
    if !enabled() {
        return;
    }
    let (screen, ready) = MENU.with(|m| {
        let m = m.borrow();
        (m.screen, m.console != 0 && m.frames >= BOOT_FRAMES)
    });
    match screen {
        Screen::Done => return,
        Screen::Waiting => {
            if !ready {
                return;
            }
            let root = crate::game_init_owner::system_path(a, false).ok();
            MENU.with(|m| {
                let mut m = m.borrow_mut();
                m.slots = root.as_deref().map(save_slots::list).unwrap_or_default();
                m.root = root;
                go(&mut m, Screen::Main);
                m.refresh = false;
            });
            overlay_input::set_capture(true);
            eprintln!("HP2_START_MENU opened");
        }
        _ => {}
    }
    let events = overlay_input::drain();
    let (action, refresh, root) = MENU.with(|m| {
        let mut m = m.borrow_mut();
        for event in events {
            handle(&mut m, event);
        }
        (m.action.take(), std::mem::take(&mut m.refresh), m.root.clone())
    });
    if refresh {
        if let Some(root) = root {
            let slots = save_slots::list(&root);
            MENU.with(|m| m.borrow_mut().slots = slots);
        }
    }
    if let Some(action) = action {
        // SAFETY: tick context, outside rendering.
        let result = unsafe { run(a, action) };
        MENU.with(|m| {
            let mut m = m.borrow_mut();
            match result {
                Ok(()) => {
                    m.screen = Screen::Done;
                    overlay_input::set_capture(false);
                }
                Err(error) => {
                    eprintln!("HP2_START_MENU {action:?} failed: {error:?}");
                    m.notice = Some("Something went wrong. Please try again.".to_owned());
                    go(&mut m, Screen::Main);
                }
            }
        });
    }
}

unsafe fn run(a: CoreAccess<'_>, action: Action) -> RuntimeResult<()> {
    let console = MENU.with(|m| m.borrow().console) as *mut UObject;
    if !live(a, console) {
        return Err(RuntimeError::new("Start menu console is gone"));
    }
    match action {
        Action::Start { slot, fresh } => unsafe {
            select_slot(a, slot, fresh)?;
            eprintln!("HP2_START_MENU slot {slot} {}", if fresh { "new game" } else { "load" });
            if fresh {
                // What the stock level list does for a tap: `FEBook.Tick` calls `ChangeLevel(url, false)`.
                ui_vm::invoke(a, console, "ChangeLevel", &[("lev", V::S(FIRST_MAP)), ("flag", V::Bool(false))], &[], ptr::null_mut())?;
            } else {
                console_command(a, console, "LoadGame 0")?;
            }
            Ok(())
        },
        Action::Quit => unsafe { console_command(a, console, "Exit") },
    }
}

/// Makes `number` the slot every save and load of this process uses by pointing
/// `System.SaveSlotPath` at its directory (see `save_slots`). With `fresh` the slot is emptied.
fn select_slot(a: CoreAccess<'_>, number: u32, fresh: bool) -> RuntimeResult<()> {
    // A background save of the previous slot must be on disk before its directory is left.
    crate::game_save_owner::finish_pending_save(a)?;
    let root = crate::game_init_owner::system_path(a, false)?;
    let dir = save_slots::prepare(&root, number, fresh).map_err(|e| RuntimeError::new("Cannot prepare the save slot").with_context(&e.to_string()))?;
    let units: Vec<u32> = dir.to_string_lossy().chars().map(u32::from).chain([0]).collect();
    let system = a.system()?;
    // SAFETY: `system` is the live Core.System record; the FString is replaced through the engine allocator.
    unsafe { a.assign_fstring(ptr::addr_of_mut!((*system).save_slot_path), &units) }
}

unsafe fn console_command(a: CoreAccess<'_>, console: *mut UObject, command: &str) -> RuntimeResult<()> {
    unsafe {
        let player = views::player(a, console)?;
        let function = views::resolved(a, player, "ConsoleCommand")?;
        views::returned_string(a, player, function, &[("Command", V::S(command))])?;
    }
    Ok(())
}

/// Whether [`paint`] has anything to draw (decides if the overlay pass runs at all).
pub(crate) fn visible() -> bool {
    enabled() && MENU.with(|m| matches!(m.borrow().screen, Screen::Main | Screen::Pick(_) | Screen::Confirm(_)))
}

struct Pen<'p> {
    a: CoreAccess<'p>,
    target: &'p CanvasTarget,
    white: *mut UObject,
}

impl Pen<'_> {
    unsafe fn rect(&self, rect: Rect, color: [u8; 4], style: u8) -> RuntimeResult<()> {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return Ok(());
        }
        unsafe {
            self.target.set_color(self.a, color)?;
            self.target.set_style(self.a, style)?;
            self.target.tile(self.a, self.white, rect, Rect::new(0.0, 0.0, 1.0, 1.0))
        }
    }

    /// A gold-edged panel.
    unsafe fn panel(&self, rect: Rect, edge: f32, fill: [u8; 4], border: [u8; 4]) -> RuntimeResult<()> {
        unsafe {
            self.rect(rect, border, 1)?;
            self.rect(Rect::new(rect.x + edge, rect.y + edge, rect.w - edge * 2.0, rect.h - edge * 2.0), fill, 1)
        }
    }

    unsafe fn text(&self, x: f32, y: f32, text: &str, font: Font, color: [u8; 4]) -> RuntimeResult<()> {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            self.target.set_font(self.a, font)?;
            self.target.set_color(self.a, color)?;
            self.target.set_style(self.a, 2)?;
            self.target.set_pos(self.a, x, y)?;
            crate::canvas_owner::draw_text(self.a, self.target.canvas.cast(), &units, false, 0)
        }
    }

    /// Text centred on `centre_x` with its vertical middle at `middle_y`; drop shadow for legibility.
    unsafe fn centred(&self, centre_x: f32, middle_y: f32, text: &str, font: Font, color: [u8; 4], shadow: f32) -> RuntimeResult<()> {
        unsafe {
            let (w, h) = self.target.text_size(self.a, text, font)?;
            let (x, y) = (centre_x - w / 2.0, middle_y - h / 2.0);
            if shadow > 0.0 {
                self.text(x + shadow, y + shadow, text, font, [0, 0, 0, 255])?;
            }
            self.text(x, y, text, font, color)
        }
    }
}

/// Draws the menu over the finished frame. `fx`/`fy` are the canvas size and `scale` the console's
/// UI scale (pixels per 640x480 design unit).
///
/// # Safety
/// `console` and `canvas` must be live; the canvas origin/clip must already cover the whole frame.
pub(crate) unsafe fn paint(a: CoreAccess<'_>, console: *mut UObject, canvas: *mut UObject, fx: f32, fy: f32, scale: f32) -> RuntimeResult<()> {
    // The console fonts are sized for 640x480 text on a small canvas; menu text reads larger on a phone.
    crate::canvas_text::with_console_text_scale(scale * TEXT_BOOST, || unsafe { paint_scaled(a, console, canvas, fx, fy, scale) })
}

unsafe fn paint_scaled(a: CoreAccess<'_>, console: *mut UObject, canvas: *mut UObject, fx: f32, fy: f32, scale: f32) -> RuntimeResult<()> {
    if !live(a, console) || !live(a, canvas) {
        return Ok(());
    }
    let geometry = Geometry::new(fx, fy, scale);
    let (menu_screen, list, notice, pressed, focused_target) = MENU.with(|m| {
        let mut m = m.borrow_mut();
        m.geometry = Some(geometry);
        (m.screen, buttons(&m), m.notice.clone(), m.pressed, focused(&m))
    });
    if !matches!(menu_screen, Screen::Main | Screen::Pick(_) | Screen::Confirm(_)) {
        return Ok(());
    }
    let slot_text = MENU.with(|m| match m.borrow().screen {
        Screen::Confirm(n) => Some(n),
        _ => None,
    });
    unsafe {
        let font = |name: &str| object(a, console, name);
        let fonts = [font("LocalBigFont")?, font("LocalMedFont")?, font("LocalSmallFont")?, font("LocalTinyFont")?];
        let target = CanvasTarget { canvas, tile_style: None, fonts };
        let saved = CanvasState::save(a, canvas)?;
        let result = (|| -> RuntimeResult<()> {
            let pen = Pen { a, target: &target, white: find_texture(a, "UWindow.WhiteTexture")? };
            let u = geometry.unit;
            let design = |r: Rect| geometry.to_screen(r);
            // Opaque night gradient: the modulated render style does not darken the backdrop on mobile GPUs.
            const BANDS: i32 = 36;
            for band in 0..BANDS {
                let t = band as f32 / (BANDS - 1) as f32;
                let mix = |from: u8, to: u8| (f32::from(from) + (f32::from(to) - f32::from(from)) * t) as u8;
                let y = fy * band as f32 / BANDS as f32;
                pen.rect(Rect::new(0.0, y, fx, fy / BANDS as f32 + 1.0), [mix(8, 58), mix(8, 14), mix(26, 36), 255], 1)?;
            }
            pen.panel(design(Rect::new(30.0, 16.0, 580.0, 448.0)), (1.5 * u).max(1.0), [14, 11, 26, 255], [150, 124, 62, 255])?;

            let centre = geometry.left + 320.0 * u;
            let (title, subtitle) = match menu_screen {
                Screen::Main => ("HARRY POTTER", "AND THE CHAMBER OF SECRETS".to_owned()),
                Screen::Pick(Mode::New) => ("NEW GAME", "Choose a slot. The game saves here whenever you find a book.".to_owned()),
                Screen::Pick(Mode::Load) => ("CONTINUE", "Choose the slot to load.".to_owned()),
                _ => ("START OVER?", format!("Slot {} already holds a saved game.", slot_text.unwrap_or(0))),
            };
            pen.centred(centre, geometry.top + 62.0 * u, title, Font::Slot(0), GOLD, (u * 1.5).max(1.0))?;
            pen.centred(centre, geometry.top + 104.0 * u, &subtitle, Font::Slot(1), PARCHMENT, 1.0)?;
            if matches!(menu_screen, Screen::Confirm(_)) {
                pen.centred(centre, geometry.top + 190.0 * u, "A new game erases it for good.", Font::Slot(1), PARCHMENT, 1.0)?;
                pen.centred(centre, geometry.top + 226.0 * u, "Your other slots are not touched.", Font::Slot(2), DIM, 1.0)?;
            }

            for button in &list {
                let r = design(button.rect);
                let down = pressed == Some(button.target);
                // Keyboard/gamepad focus; touch-only Android play shows no focus.
                let show_focus = !cfg!(target_os = "android") || hp2_platform::game_controller::in_use();
                let lit = down || (focused_target == Some(button.target) && show_focus);
                let fill = if !button.enabled { NIGHT_OFF } else if lit { CRIMSON_HOT } else if button.card { NIGHT } else { CRIMSON };
                let border = if button.enabled { GOLD } else { DIM };
                pen.panel(r, (2.0 * u).max(1.0), fill, border)?;
                let ink = if button.enabled { PARCHMENT } else { DIM };
                if button.card {
                    pen.text(r.x + 18.0 * u, r.y + 10.0 * u, &button.title, Font::Slot(1), if button.enabled { GOLD } else { DIM })?;
                    pen.text(r.x + 18.0 * u, r.y + 40.0 * u, &button.detail, Font::Slot(2), ink)?;
                } else {
                    pen.centred(r.x + r.w / 2.0, r.y + r.h / 2.0, &button.title, Font::Slot(1), ink, 1.0)?;
                }
            }
            if let Some(notice) = notice {
                pen.centred(centre, geometry.top + 400.0 * u, &notice, Font::Slot(2), [255, 150, 130, 255], 1.0)?;
            }
            Ok(())
        })();
        saved.restore(a)?;
        result
    }
}

/// `HP2_INPUT_TRACE=1`: once per ~2 s, the look settings the live player runs with against the ones on disk.
unsafe fn trace_input(a: CoreAccess<'_>) {
    static FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if std::env::var_os("HP2_INPUT_TRACE").is_none() {
        return;
    }
    let moving = {
        let console = MENU.with(|m| m.borrow().console) as *mut UObject;
        unsafe { views::player(a, console).and_then(|p| Ok((views::float(a, p, "SmoothMouseX")?, views::float(a, p, "SmoothMouseY")?))) }.is_ok_and(|(x, y)| x != 0.0 || y != 0.0)
    };
    if !moving && FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 != 0 {
        return;
    }
    let console = MENU.with(|m| m.borrow().console) as *mut UObject;
    let result = unsafe {
        (|| -> RuntimeResult<String> {
            let player = views::player(a, console)?;
            let live_value = |name: &str| -> RuntimeResult<f32> { views::float(a, player, name) };
            let units = |t: &str| t.chars().map(u32::from).collect::<Vec<_>>();
            let disk = a.config_get_units(&units("Engine.PlayerPawn"), &units("MouseSensitivity")).ok().flatten()
                .map(|v| v.iter().take_while(|&&c| c != 0).filter_map(|&c| char::from_u32(c)).collect::<String>());
            Ok(format!(
                "live MouseSensitivity={} SmoothMouseX={} SmoothMouseY={} aMouseY={} aLookUp={} aBaseY={} aForward={} disk={disk:?}",
                live_value("MouseSensitivity")?, live_value("SmoothMouseX")?, live_value("SmoothMouseY")?,
                live_value("aMouseY")?, live_value("aLookUp")?, live_value("aBaseY")?, live_value("aForward")?,
            ))
        })()
    };
    match result {
        Ok(line) => eprintln!("HP2_INPUT {line}"),
        Err(error) => eprintln!("HP2_INPUT trace failed: {error:?}"),
    }
}
