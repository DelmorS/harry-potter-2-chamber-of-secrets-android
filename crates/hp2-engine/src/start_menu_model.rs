//! State machine and layout of the start menu, free of any engine access so it can be unit
//! tested: screens, buttons in a 640x480 design space, and how captured input moves between them.
//! `start_menu` owns drawing and the script calls an [`Action`] needs.

use std::path::PathBuf;

use hp2_platform::overlay_input::{Event, Phase};
use hp2_ui::Rect;

use crate::save_slots::{self, SlotInfo};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    New,
    Load,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Screen {
    /// Startup is still loading; nothing is drawn or captured.
    Waiting,
    Main,
    Pick(Mode),
    /// A new game was asked for on an occupied slot.
    Confirm(u32),
    /// A game is loading; the menu is gone for good.
    Done,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Target {
    NewGame,
    Continue,
    Quit,
    Slot(u32),
    Back,
    Yes,
    No,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Start { slot: u32, fresh: bool },
    Quit,
}

/// Where the 640x480 design region sits on the canvas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Geometry {
    pub fx: f32,
    pub fy: f32,
    pub unit: f32,
    pub left: f32,
    pub top: f32,
}

impl Geometry {
    pub(crate) fn new(fx: f32, fy: f32, scale: f32) -> Self {
        let unit = if scale > 0.0 { scale } else { (fx / 640.0).min(fy / 480.0) };
        Self { fx, fy, unit, left: (fx - 640.0 * unit) / 2.0, top: (fy - 480.0 * unit) / 2.0 }
    }
    pub(crate) fn to_screen(&self, r: Rect) -> Rect {
        Rect::new(self.left + r.x * self.unit, self.top + r.y * self.unit, r.w * self.unit, r.h * self.unit)
    }
    pub(crate) fn to_design(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.left) / self.unit, (y - self.top) / self.unit)
    }
}

pub(crate) struct Menu {
    pub screen: Screen,
    pub console: usize,
    pub frames: u32,
    pub root: Option<PathBuf>,
    pub slots: Vec<SlotInfo>,
    /// The slot list must be read from disk again.
    pub refresh: bool,
    pub pressed: Option<Target>,
    pub focus: usize,
    pub action: Option<Action>,
    pub notice: Option<String>,
    pub geometry: Option<Geometry>,
}

impl Menu {
    pub(crate) const fn new() -> Self {
        Self {
            screen: Screen::Waiting,
            console: 0,
            frames: 0,
            root: None,
            slots: Vec::new(),
            refresh: false,
            pressed: None,
            focus: 0,
            action: None,
            notice: None,
            geometry: None,
        }
    }
}

pub(crate) struct Button {
    pub rect: Rect,
    pub target: Target,
    pub title: String,
    pub detail: String,
    pub enabled: bool,
    pub card: bool,
}

fn plain(rect: Rect, target: Target, title: &str, enabled: bool) -> Button {
    Button { rect, target, title: title.to_owned(), detail: String::new(), enabled, card: false }
}

fn slot_button(menu: &Menu, mode: Mode, index: usize) -> Button {
    let number = index as u32 + 1;
    let info = menu.slots.get(index).cloned().unwrap_or(SlotInfo { number, occupied: false, level: String::new(), saved_at: None });
    let title = format!("SLOT {number}");
    let detail = if info.occupied {
        let place = if info.level.is_empty() { "Saved game".to_owned() } else { save_slots::friendly_level(&info.level) };
        match info.saved_at.map(save_slots::format_time).filter(|t| !t.is_empty()) {
            Some(time) => format!("{place}  -  {time}"),
            None => place,
        }
    } else if mode == Mode::Load {
        "Empty".to_owned()
    } else {
        "Empty - a new game starts here".to_owned()
    };
    Button { rect: Rect::new(90.0, 132.0 + index as f32 * 94.0, 460.0, 78.0), target: Target::Slot(number), title, detail, enabled: mode == Mode::New || info.occupied, card: true }
}

pub(crate) fn buttons(menu: &Menu) -> Vec<Button> {
    match menu.screen {
        Screen::Main => vec![
            plain(Rect::new(170.0, 200.0, 300.0, 48.0), Target::NewGame, "NEW GAME", true),
            plain(Rect::new(170.0, 262.0, 300.0, 48.0), Target::Continue, "CONTINUE", menu.slots.iter().any(|s| s.occupied)),
            plain(Rect::new(170.0, 324.0, 300.0, 48.0), Target::Quit, "QUIT", true),
        ],
        Screen::Pick(mode) => {
            let mut all: Vec<Button> = (0..save_slots::SLOT_COUNT as usize).map(|i| slot_button(menu, mode, i)).collect();
            all.push(plain(Rect::new(220.0, 424.0, 200.0, 44.0), Target::Back, "BACK", true));
            all
        }
        Screen::Confirm(_) => vec![
            plain(Rect::new(110.0, 290.0, 190.0, 48.0), Target::Yes, "ERASE", true),
            plain(Rect::new(340.0, 290.0, 190.0, 48.0), Target::No, "CANCEL", true),
        ],
        Screen::Waiting | Screen::Done => Vec::new(),
    }
}

fn hit(menu: &Menu, x: f32, y: f32) -> Option<Target> {
    buttons(menu).into_iter().rev().find(|b| b.enabled && x >= b.rect.x && x < b.rect.x + b.rect.w && y >= b.rect.y && y < b.rect.y + b.rect.h).map(|b| b.target)
}

pub(crate) fn go(menu: &mut Menu, screen: Screen) {
    menu.screen = screen;
    menu.pressed = None;
    menu.focus = 0;
    menu.refresh = true;
}

fn activate(menu: &mut Menu, target: Target) {
    match (menu.screen, target) {
        (Screen::Main, Target::NewGame) => go(menu, Screen::Pick(Mode::New)),
        (Screen::Main, Target::Continue) => go(menu, Screen::Pick(Mode::Load)),
        (Screen::Main, Target::Quit) => menu.action = Some(Action::Quit),
        (Screen::Pick(_), Target::Back) => go(menu, Screen::Main),
        (Screen::Pick(Mode::New), Target::Slot(n)) => {
            if menu.slots.get(n as usize - 1).is_some_and(|s| s.occupied) {
                go(menu, Screen::Confirm(n));
            } else {
                menu.action = Some(Action::Start { slot: n, fresh: true });
            }
        }
        (Screen::Pick(Mode::Load), Target::Slot(n)) => menu.action = Some(Action::Start { slot: n, fresh: false }),
        (Screen::Confirm(n), Target::Yes) => menu.action = Some(Action::Start { slot: n, fresh: true }),
        (Screen::Confirm(_), Target::No) => go(menu, Screen::Pick(Mode::New)),
        _ => {}
    }
}

fn back(menu: &mut Menu) {
    match menu.screen {
        Screen::Pick(_) => go(menu, Screen::Main),
        Screen::Confirm(_) => go(menu, Screen::Pick(Mode::New)),
        _ => {}
    }
}

fn enabled_targets(menu: &Menu) -> Vec<Target> {
    buttons(menu).into_iter().filter(|b| b.enabled).map(|b| b.target).collect()
}

/// The button the keyboard focus rests on, if any.
pub(crate) fn focused(menu: &Menu) -> Option<Target> {
    let enabled = enabled_targets(menu);
    enabled.get(menu.focus.min(enabled.len().saturating_sub(1))).copied()
}

fn move_focus(menu: &mut Menu, step: isize) {
    let count = enabled_targets(menu).len();
    if count > 0 {
        menu.focus = (menu.focus as isize + step).rem_euclid(count as isize) as usize;
    }
}

pub(crate) fn handle(menu: &mut Menu, event: Event) {
    // A choice that starts a game is final; ignore further input until the tick has run it.
    if menu.action.is_some() {
        return;
    }
    match event {
        Event::Pointer { x, y, phase } => {
            let Some(g) = menu.geometry else { return };
            let (dx, dy) = g.to_design(x * g.fx, y * g.fy);
            let over = hit(menu, dx, dy);
            match phase {
                Phase::Down => {
                    menu.pressed = over;
                    menu.notice = None;
                }
                Phase::Move => {}
                Phase::Up => {
                    // A press only counts when it is released on the same button.
                    if let (Some(pressed), Some(over)) = (menu.pressed.take(), over) {
                        if pressed == over {
                            activate(menu, over);
                        }
                    }
                }
            }
        }
        Event::Back => back(menu),
        Event::Previous => move_focus(menu, -1),
        Event::Next => move_focus(menu, 1),
        Event::Confirm => {
            if let Some(target) = focused(menu) {
                activate(menu, target);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu_with(slots: &[bool]) -> Menu {
        let mut m = Menu::new();
        m.slots = slots.iter().enumerate().map(|(i, &o)| SlotInfo { number: i as u32 + 1, occupied: o, level: String::new(), saved_at: None }).collect();
        m.geometry = Some(Geometry::new(640.0, 480.0, 1.0));
        go(&mut m, Screen::Main);
        m
    }

    fn at(m: &Menu, design_x: f32, design_y: f32) -> (f32, f32) {
        let g = m.geometry.unwrap();
        ((g.left + design_x * g.unit) / g.fx, (g.top + design_y * g.unit) / g.fy)
    }

    fn tap(m: &mut Menu, design_x: f32, design_y: f32) {
        let (x, y) = at(m, design_x, design_y);
        handle(m, Event::Pointer { x, y, phase: Phase::Down });
        handle(m, Event::Pointer { x, y, phase: Phase::Up });
    }

    #[test]
    fn continue_is_disabled_without_saves() {
        let mut m = menu_with(&[false, false, false]);
        tap(&mut m, 320.0, 286.0);
        assert_eq!(m.screen, Screen::Main);
        assert!(m.action.is_none());
    }

    #[test]
    fn continue_opens_the_picker_when_a_save_exists() {
        let mut m = menu_with(&[false, true, false]);
        tap(&mut m, 320.0, 286.0);
        assert_eq!(m.screen, Screen::Pick(Mode::Load));
    }

    #[test]
    fn new_game_on_an_empty_slot_starts_at_once() {
        let mut m = menu_with(&[false, true, false]);
        tap(&mut m, 320.0, 224.0);
        assert_eq!(m.screen, Screen::Pick(Mode::New));
        tap(&mut m, 320.0, 170.0);
        assert_eq!(m.action, Some(Action::Start { slot: 1, fresh: true }));
    }

    #[test]
    fn new_game_on_an_occupied_slot_asks_first() {
        let mut m = menu_with(&[false, true, false]);
        go(&mut m, Screen::Pick(Mode::New));
        tap(&mut m, 320.0, 264.0);
        assert_eq!(m.screen, Screen::Confirm(2));
        assert!(m.action.is_none());
        tap(&mut m, 400.0, 314.0);
        assert_eq!(m.screen, Screen::Pick(Mode::New));
        tap(&mut m, 320.0, 264.0);
        tap(&mut m, 200.0, 314.0);
        assert_eq!(m.action, Some(Action::Start { slot: 2, fresh: true }));
    }

    #[test]
    fn continue_only_loads_occupied_slots() {
        let mut m = menu_with(&[false, true, false]);
        go(&mut m, Screen::Pick(Mode::Load));
        tap(&mut m, 320.0, 170.0);
        assert!(m.action.is_none(), "an empty slot must not load");
        tap(&mut m, 320.0, 264.0);
        assert_eq!(m.action, Some(Action::Start { slot: 2, fresh: false }));
    }

    #[test]
    fn release_outside_the_pressed_button_does_nothing() {
        let mut m = menu_with(&[true, false, false]);
        let (x, y) = at(&m, 320.0, 224.0);
        handle(&mut m, Event::Pointer { x, y, phase: Phase::Down });
        let (x, y) = at(&m, 10.0, 10.0);
        handle(&mut m, Event::Pointer { x, y, phase: Phase::Up });
        assert_eq!(m.screen, Screen::Main);
    }

    #[test]
    fn input_is_ignored_once_a_game_start_is_queued() {
        let mut m = menu_with(&[false, false, false]);
        go(&mut m, Screen::Pick(Mode::New));
        tap(&mut m, 320.0, 170.0);
        tap(&mut m, 320.0, 450.0);
        assert_eq!(m.screen, Screen::Pick(Mode::New));
        assert_eq!(m.action, Some(Action::Start { slot: 1, fresh: true }));
    }

    #[test]
    fn back_walks_up_the_screens() {
        let mut m = menu_with(&[true, false, false]);
        go(&mut m, Screen::Confirm(1));
        handle(&mut m, Event::Back);
        assert_eq!(m.screen, Screen::Pick(Mode::New));
        handle(&mut m, Event::Back);
        assert_eq!(m.screen, Screen::Main);
    }

    #[test]
    fn keyboard_focus_skips_disabled_buttons_and_confirms() {
        let mut m = menu_with(&[false, false, false]);
        // CONTINUE is disabled: focus cycles NEW GAME -> QUIT.
        handle(&mut m, Event::Next);
        assert_eq!(focused(&m), Some(Target::Quit));
        handle(&mut m, Event::Previous);
        handle(&mut m, Event::Confirm);
        assert_eq!(m.screen, Screen::Pick(Mode::New));
    }
}
