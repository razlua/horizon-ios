//! The pack screen on phones ([`PackScreen::phone`]): three tabs, one for the player's own
//! packs, one for Modrinth and one for importing a pack from a link or a file on the phone; one
//! list that scrolls under a finger; and the keyboard only once a box is tapped, so it never
//! comes up over the list by itself.
//!
//! A press on the list is found at once (which row, which control) and done when the finger
//! lifts where it landed; once it moves it is a drag, which scrolls the list instead. Vertical
//! swipes and flings arrive as the mouse wheel. Everything in the list has a fixed height, so a
//! lift and the wheel need no font to find their row.
use super::*;
use crate::pack_import::State as Import;
use crate::widgets::{Kind, Narratable};

/// The screen's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Mine,
    Browse,
    Import,
}
impl Tab {
    fn index(self) -> usize {
        self as usize
    }
    fn key(self) -> &'static str {
        match self {
            Tab::Mine => "horizon.pack.phone.mine",
            Tab::Browse => "horizon.pack.phone.browse",
            Tab::Import => "horizon.pack.phone.import",
        }
    }
}

/// The box that has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Mine,
    Browse,
    Link,
}

/// What a tap on the list does, found where the finger landed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Tap {
    /// Turns the pack on or off.
    Toggle(String),
    /// Moves an active pack up (true) or down.
    Move(String, bool),
    /// Installs Modrinth hit `i`.
    Install(usize),
    /// Modrinth's next page.
    More,
    /// The search again, after it failed.
    Retry,
}

/// A finger (or the mouse) down on the list.
#[derive(Clone, Debug)]
struct Press {
    y: f64,
    last: f64,
    /// It moved: a drag, which scrolls; nothing happens when it lifts.
    dragged: bool,
    tap: Option<Tap>,
    /// The row it landed on (top, height), lit while it is down.
    row: Option<(i32, i32)>,
}

/// The phone screen's own state.
#[derive(Clone, Debug)]
pub(super) struct Phone {
    pub(super) tab: Tab,
    /// Each tab's list scroll, in GUI pixels.
    pub(super) scroll: [f64; 3],
    pub(super) field: Option<Field>,
    press: Option<Press>,
    /// The Import tab's link box.
    pub(super) link: TextField,
    /// The pack an install or import last added, and whether it was switched on.
    landed: Option<(String, bool)>,
}

impl Default for Phone {
    fn default() -> Self {
        let mut link = TextField::new(0, 0, 200, BOX_H);
        link.max_length = 2048;
        link.hint = Some(tr("horizon.pack.import.linkHint").with_style(&Style {
            color: Some(d::GRAY),
            italic: Some(true),
            ..Style::default()
        }));
        Self {
            tab: Tab::Mine,
            scroll: [0.0; 3],
            field: None,
            press: None,
            link,
            landed: None,
        }
    }
}

/// The bar across the top: the tabs, and Done.
const BAR: i32 = 28;
/// The row under it: a search box and its button (Import: the link box).
const BOX_Y: i32 = 32;
const BOX_H: i32 = 20;
/// The air at the screen's sides.
const SIDE: i32 = 6;
/// The button beside a search box, and Done.
const BUTTON_W: i32 = 56;
const DONE_W: i32 = 50;
/// Browse's filter chips.
const CHIP_Y: i32 = BOX_Y + BOX_H + 5;
const CHIP_H: i32 = 14;
/// Wider screens (an iPad) get a column of this width at most.
const MAX_W: i32 = 640;
/// A row's on/off switch, its up and down buttons, and Install.
const SWITCH_W: i32 = 26;
const SWITCH_H: i32 = 14;
const ARROW: i32 = 18;
const INSTALL: i32 = 62;
/// Rows.
const HEADER_H: i32 = 18;
const PACK_H: i32 = 40;
const NOTE_H: i32 = 16;
const PROBLEM_H: i32 = 32;
const HIT_H: i32 = 44;
const MORE_H: i32 = 28;
const STATUS_H: i32 = 64;
/// The Import tab's column.
const IMPORT_W: i32 = 380;
const PASTE_W: i32 = 50;

const BAR_BG: i32 = 0xE6_10_12_1Bu32 as i32;
const LINE: i32 = 0x30_FF_FF_FFu32 as i32;
const ROW_LINE: i32 = 0x18_FF_FF_FFu32 as i32;
const LIST_BG: i32 = 0x70_00_00_00u32 as i32;
const PRESSED: i32 = 0x28_FF_FF_FFu32 as i32;
const TAB_ON: i32 = 0xFF_2A_30_42u32 as i32;
const TAB_HOVER: i32 = 0x40_2A_30_42u32 as i32;
const ACCENT: i32 = 0xFF_1B_D9_6Au32 as i32;
const SWITCH_ON: i32 = 0xFF_1E_A8_55u32 as i32;
const SWITCH_OFF: i32 = 0xFF_4A_4E_5Au32 as i32;
const KNOB: i32 = 0xFF_F2_F2_F2u32 as i32;
const CHIP: i32 = 0xFF_2A_30_42u32 as i32;
const THUMB: i32 = 0x90_FF_FF_FFu32 as i32;
const DIM_GREEN: i32 = 0xFF_3A_6B_4Fu32 as i32;
/// Text colours (a `Text`'s own).
const MUTED: u32 = 0x8A8A8A;
const WARN: u32 = 0xFFAA00;
const GOOD: u32 = 0x55FF55;

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    /// A section's heading: its key (`%s`: how many), and whether "higher wins" goes beside it.
    Header(&'static str, usize, bool),
    /// A pack, and whether it is on.
    Pack(String, bool),
    /// A grey line where a section has no rows.
    Note(&'static str),
    /// `problems[i]`.
    Problem(usize),
    /// Modrinth hit `i`.
    Hit(usize),
    /// Modrinth's next page.
    More,
    /// Searching, a failure, or nothing found, in place of the hits.
    Status,
}
impl Item {
    fn height(&self) -> i32 {
        match self {
            Item::Header(..) => HEADER_H,
            Item::Pack(..) => PACK_H,
            Item::Note(_) => NOTE_H,
            Item::Problem(_) => PROBLEM_H,
            Item::Hit(_) => HIT_H,
            Item::More => MORE_H,
            Item::Status => STATUS_H,
        }
    }
}

/// The Import tab's boxes: (x, y, w) each, 20 high.
struct ImportLayout {
    label_y: i32,
    field: (i32, i32, i32),
    paste: (i32, i32, i32),
    go: (i32, i32, i32),
    status_y: i32,
    or_y: i32,
    choose: (i32, i32, i32),
    help_y: i32,
    width: i32,
    left: i32,
}

fn muted(t: Text) -> Text {
    t.with_color(MUTED)
}

fn megabytes(bytes: u64) -> Text {
    Text::literal(format!("{:.1} MB", bytes as f64 / 1_048_576.0))
}

/// An on/off switch: a track with its knob at the right when on.
fn switch(out: &mut Vec<Draw>, x: i32, y: i32, on: bool) {
    let track = if on { SWITCH_ON } else { SWITCH_OFF };
    d::fill(out, x + 1, y, x + SWITCH_W - 1, y + SWITCH_H, track);
    d::fill(out, x, y + 1, x + SWITCH_W, y + SWITCH_H - 1, track);
    let knob = SWITCH_H - 4;
    let kx = if on { x + SWITCH_W - 2 - knob } else { x + 2 };
    d::fill(out, kx, y + 2, kx + knob, y + 2 + knob, KNOB);
}

/// A small button with an arrowhead pointing up or down.
fn arrow_button(out: &mut Vec<Draw>, x: i32, y: i32, up: bool, enabled: bool) {
    let sprite = if enabled {
        "widget/button"
    } else {
        "widget/button_disabled"
    };
    d::sprite(out, sprite, x, y, ARROW, ARROW);
    let color = if enabled {
        d::WHITE
    } else {
        0xFF_70_70_70u32 as i32
    };
    let (cx, cy) = (x + ARROW / 2, y + ARROW / 2);
    for r in 0..4 {
        let row = if up { cy - 2 + r } else { cy + 1 - r };
        d::fill(out, cx - r, row, cx + r + 1, row + 1, color);
    }
}

/// A flat button in Modrinth's green (Install), its label centred.
fn green_button(out: &mut Vec<Draw>, m: &Measure, label: &Text, x: i32, y: i32, w: i32, face: i32) {
    d::fill(out, x, y, x + w, y + 20, GREEN_EDGE);
    d::fill(out, x + 1, y + 1, x + w - 1, y + 19, face);
    let lw = m.width(label).min(w - 4);
    d::string_widget(out, m, label, x + (w - lw) / 2, y + 6, w - 4);
}

impl PackScreen {
    /// Lays the screen out for a phone (or back for vanilla's).
    pub fn set_phone(&mut self, phone: bool) {
        self.phone = phone;
        if phone {
            // The keyboard only comes up once a box is tapped.
            self.set_focus(Focus::None);
            self.place_phone_fields();
        }
    }
    /// Which tab is open (phones).
    pub fn phone_tab(&self) -> Tab {
        self.phone_ui.tab
    }
    /// The tabs there are: Browse only where browsing is allowed.
    fn phone_tabs(&self) -> Vec<Tab> {
        let mut tabs = vec![Tab::Mine];
        if self.browsing_allowed {
            tabs.push(Tab::Browse);
        }
        tabs.push(Tab::Import);
        tabs
    }
    fn tab_boxes(&self, m: &Measure) -> Vec<(Tab, i32, i32)> {
        let mut x = SIDE;
        self.phone_tabs()
            .into_iter()
            .map(|tab| {
                let w = (m.width(&tr(tab.key())) + 14).max(40);
                let at = x;
                x += w + 2;
                (tab, at, w)
            })
            .collect()
    }
    fn done_box(&self) -> (i32, i32) {
        (self.width - SIDE - DONE_W, 4)
    }
    /// The content column: (x, width).
    fn column(&self) -> (i32, i32) {
        let w = (self.width - 2 * SIDE).clamp(60, MAX_W);
        ((self.width - w) / 2, w)
    }
    /// The search row: the box's x and width, and its button's x.
    fn search_row(&self) -> (i32, i32, i32) {
        let (x, w) = self.column();
        (x, w - BUTTON_W - 4, x + w - BUTTON_W)
    }
    /// Browse's filter chips: (x, width) each, in one row; squeezed when they don't fit.
    fn chip_boxes(&self, m: &Measure) -> Vec<(i32, i32)> {
        let (x0, w) = self.column();
        let widths: Vec<i32> = crate::pack_browser::FILTERS
            .iter()
            .map(|(key, _, _)| m.width(&tr(key)) + 12)
            .collect();
        let gaps = 4 * (widths.len() as i32 - 1);
        let total: i32 = widths.iter().sum::<i32>() + gaps;
        let room = (w - gaps).max(1);
        let sum: i32 = widths.iter().sum();
        let mut x = x0;
        widths
            .into_iter()
            .map(|cw| {
                let cw = if total > w {
                    (cw * room / sum.max(1)).max(16)
                } else {
                    cw
                };
                let at = x;
                x += cw + 4;
                (at, cw)
            })
            .collect()
    }
    /// The list's area: (x, y, w, h).
    fn list_area(&self) -> (i32, i32, i32, i32) {
        let (x, w) = self.column();
        let top = match self.phone_ui.tab {
            Tab::Browse => CHIP_Y + CHIP_H + 5,
            _ => BOX_Y + BOX_H + 5,
        };
        let bottom = (self.height - 4).max(top + 40);
        (x, top, w, bottom - top)
    }
    fn import_layout(&self) -> ImportLayout {
        let width = (self.width - 2 * SIDE).clamp(120, IMPORT_W);
        let left = (self.width - width) / 2;
        let label_y = BAR + 8;
        let field_y = label_y + 11;
        let go_y = field_y + 24;
        let status_y = go_y + 26;
        let or_y = status_y + 30;
        let choose_y = or_y + 12;
        ImportLayout {
            label_y,
            field: (left, field_y, width - PASTE_W - 4),
            paste: (left + width - PASTE_W, field_y, PASTE_W),
            go: (left, go_y, width),
            status_y,
            or_y,
            choose: (left, choose_y, width),
            help_y: choose_y + 26,
            width,
            left,
        }
    }
    /// Puts the boxes where the phone layout draws them, so their text scrolls in the width
    /// they have.
    pub(super) fn place_phone_fields(&mut self) {
        let (fx, fw, _) = self.search_row();
        for field in [&mut self.search, &mut self.browser_search] {
            field.x = fx;
            field.y = BOX_Y;
            field.width = fw;
            field.height = BOX_H;
        }
        let (lx, ly, lw) = self.import_layout().field;
        let link = &mut self.phone_ui.link;
        link.x = lx;
        link.y = ly;
        link.width = lw;
        link.height = BOX_H;
    }

    /// The open tab's rows.
    fn items(&self) -> Vec<Item> {
        let mut out = Vec::new();
        match self.phone_ui.tab {
            Tab::Mine => {
                let active = self.shown(1);
                let others = self.shown(0);
                out.push(Item::Header("horizon.pack.phone.active", active.len(), true));
                if active.is_empty() {
                    out.push(Item::Note("horizon.pack.phone.noneActive"));
                }
                out.extend(active.into_iter().map(|id| Item::Pack(id, true)));
                out.push(Item::Header(
                    "horizon.pack.phone.available",
                    others.len(),
                    false,
                ));
                if others.is_empty() {
                    out.push(Item::Note(if self.search.value.trim().is_empty() {
                        "horizon.pack.phone.noneAvailable"
                    } else {
                        "horizon.pack.phone.noMatch"
                    }));
                }
                out.extend(others.into_iter().map(|id| Item::Pack(id, false)));
                let query = self.search.value.trim().to_lowercase();
                let problems: Vec<usize> = (0..self.problems.len())
                    .filter(|i| self.problems[*i].name.to_lowercase().contains(&query))
                    .collect();
                if !problems.is_empty() {
                    out.push(Item::Header(
                        "horizon.pack.phone.notLoaded",
                        problems.len(),
                        false,
                    ));
                    out.extend(problems.into_iter().map(Item::Problem));
                }
            }
            Tab::Browse => match &self.browser {
                Some(b) if !b.hits.is_empty() => {
                    out.extend((0..b.hits.len()).map(Item::Hit));
                    if b.has_more() || b.loading_more {
                        out.push(Item::More);
                    }
                }
                _ => out.push(Item::Status),
            },
            Tab::Import => {}
        }
        out
    }
    fn max_scroll(&self) -> f64 {
        let content: i32 = self.items().iter().map(Item::height).sum::<i32>() + 4;
        let (_, _, _, h) = self.list_area();
        f64::from((content - h).max(0))
    }
    fn scroll_now(&self) -> f64 {
        self.phone_ui.scroll[self.phone_ui.tab.index()].clamp(0.0, self.max_scroll())
    }
    fn scroll_by(&mut self, delta: f64) {
        let max = self.max_scroll();
        let tab = self.phone_ui.tab;
        let at = &mut self.phone_ui.scroll[tab.index()];
        *at = (at.clamp(0.0, max) + delta).clamp(0.0, max);
        // Near the end of Modrinth's list: its next page.
        if tab == Tab::Browse
            && *at >= max - f64::from(HIT_H * 2)
            && let Some(b) = &mut self.browser
        {
            b.load_more();
        }
    }
    /// Each row with its top, as the list lays them out now.
    fn rows(&self) -> Vec<(Item, i32)> {
        let (_, ly, _, _) = self.list_area();
        let mut top = ly + 2 - self.scroll_now() as i32;
        self.items()
            .into_iter()
            .map(|item| {
                let at = top;
                top += item.height();
                (item, at)
            })
            .collect()
    }
    /// A pack row's controls: the switch's (x, y), the up and down buttons' x, and their y.
    fn pack_controls(x: i32, top: i32, w: i32) -> ((i32, i32), i32, i32, i32) {
        let sx = x + w - 8 - SWITCH_W;
        let down = sx - 8 - ARROW;
        let up = down - 2 - ARROW;
        ((sx, top + (PACK_H - SWITCH_H) / 2), up, down, top + (PACK_H - ARROW) / 2)
    }
    fn install_box(x: i32, top: i32, w: i32) -> (i32, i32) {
        (x + w - 8 - INSTALL, top + (HIT_H - 20) / 2)
    }
    /// Whether pack `id` (on when `active`) can be moved up and down, and switched off.
    fn pack_moves(&self, id: &str, active: bool) -> (bool, bool, bool) {
        if !active {
            return (false, false, true);
        }
        // Vanilla's `showHoverOverlay`: a pack both fixed and required (the default one, a
        // server's) has no controls at all.
        if !self.overlay(id) {
            return (false, false, false);
        }
        match self.model_index(1, id) {
            Some(i) => (
                self.model.can_move_up(true, i),
                self.model.can_move_down(true, i),
                self.model.can_unselect(true, i),
            ),
            None => (false, false, false),
        }
    }
    /// What a press at (`x`, `y`) on the list would do when it lifts.
    fn tap_at(&self, x: i32, y: i32) -> (Option<Tap>, Option<(i32, i32)>) {
        let (lx, ly, lw, lh) = self.list_area();
        if y < ly || y >= ly + lh {
            return (None, None);
        }
        for (item, top) in self.rows() {
            let h = item.height();
            if y < top || y >= top + h {
                continue;
            }
            let row = Some((top, h));
            let tap = match item {
                Item::Pack(id, active) => {
                    let (up, down, off) = self.pack_moves(&id, active);
                    let (_, ux, dx, _) = Self::pack_controls(lx, top, lw);
                    if (up || down) && x >= ux - 2 && x < ux + ARROW + 1 {
                        up.then(|| Tap::Move(id, true))
                    } else if (up || down) && x >= dx - 1 && x < dx + ARROW + 4 {
                        down.then(|| Tap::Move(id, false))
                    } else if off {
                        Some(Tap::Toggle(id))
                    } else {
                        None
                    }
                }
                Item::Hit(i) => {
                    let (bx, by) = Self::install_box(lx, top, lw);
                    d::inside((x, y), bx - 4, by - 6, INSTALL + 8, 32).then_some(Tap::Install(i))
                }
                Item::More => Some(Tap::More),
                Item::Status => self
                    .browser
                    .as_ref()
                    .is_some_and(|b| b.status.is_some())
                    .then_some(Tap::Retry),
                _ => None,
            };
            return (tap, row);
        }
        (None, None)
    }

    fn open_tab(&mut self, tab: Tab) {
        self.phone_ui.tab = tab;
        self.phone_ui.press = None;
        if tab == Tab::Browse && self.browser.is_none() {
            // Modrinth's own browse (its most relevant packs) until something is searched.
            let mut browser = crate::pack_browser::Browser::new();
            browser.query = self.browser_search.value.clone();
            browser.search();
            self.browser = Some(browser);
        }
    }
    fn focus(&mut self, m: &Measure, field: Field, x: f64) {
        self.phone_ui.field = Some(field);
        let f = match field {
            Field::Mine => &mut self.search,
            Field::Browse => &mut self.browser_search,
            Field::Link => &mut self.phone_ui.link,
        };
        f.click(m, x, false);
    }
    /// The box with the keyboard.
    fn phone_field(&mut self) -> Option<&mut TextField> {
        match self.phone_ui.field? {
            Field::Mine => Some(&mut self.search),
            Field::Browse => Some(&mut self.browser_search),
            Field::Link => Some(&mut self.phone_ui.link),
        }
    }
    fn import_action(&self) -> Action {
        if self.importer.busy() {
            Action::None
        } else {
            Action::ImportLink(self.phone_ui.link.value.trim().to_owned())
        }
    }

    pub(super) fn phone_button_at(&self, m: &Measure, x: f64, y: f64) -> bool {
        let p = (x as i32, y as i32);
        let (dx, dy) = self.done_box();
        if d::inside(p, dx, dy, DONE_W, 20)
            || self
                .tab_boxes(m)
                .iter()
                .any(|(_, tx, tw)| d::inside(p, *tx, 4, *tw, 20))
        {
            return true;
        }
        let (_, _, bx) = self.search_row();
        match self.phone_ui.tab {
            Tab::Mine => d::inside(p, bx, BOX_Y, BUTTON_W, BOX_H),
            Tab::Browse => {
                d::inside(p, bx, BOX_Y, BUTTON_W, BOX_H)
                    || self
                        .chip_boxes(m)
                        .iter()
                        .any(|(cx, cw)| d::inside(p, *cx, CHIP_Y - 3, *cw, CHIP_H + 6))
            }
            Tab::Import => {
                let l = self.import_layout();
                [l.paste, l.go, l.choose]
                    .iter()
                    .any(|(bx, by, bw)| d::inside(p, *bx, *by, *bw, 20))
            }
        }
    }

    pub(super) fn phone_click(&mut self, m: &Measure, x: f64, y: f64) -> Action {
        let p = (x as i32, y as i32);
        // A tap anywhere but a box puts the keyboard away.
        self.phone_ui.field = None;
        self.phone_ui.press = None;
        for (tab, tx, tw) in self.tab_boxes(m) {
            if d::inside(p, tx, 4, tw, 20) {
                self.open_tab(tab);
                return Action::None;
            }
        }
        let (dx, dy) = self.done_box();
        if d::inside(p, dx, dy, DONE_W, 20) {
            return Action::Done;
        }
        let (fx, fw, bx) = self.search_row();
        match self.phone_ui.tab {
            Tab::Mine => {
                if d::inside(p, fx, BOX_Y, fw, BOX_H) {
                    self.focus(m, Field::Mine, x);
                    return Action::None;
                }
                if d::inside(p, bx, BOX_Y, BUTTON_W, BOX_H) {
                    return Action::OpenFolder;
                }
            }
            Tab::Browse => {
                if d::inside(p, fx, BOX_Y, fw, BOX_H) {
                    self.focus(m, Field::Browse, x);
                    return Action::None;
                }
                if d::inside(p, bx, BOX_Y, BUTTON_W, BOX_H) {
                    self.browser_submit();
                    return Action::None;
                }
                for (i, (cx, cw)) in self.chip_boxes(m).into_iter().enumerate() {
                    if d::inside(p, cx, CHIP_Y - 3, cw, CHIP_H + 6) {
                        if let Some(b) = &mut self.browser
                            && !b.filters.insert(i)
                        {
                            b.filters.remove(&i);
                        }
                        // A filter is only meaningful once it is searched on.
                        self.browser_submit();
                        return Action::None;
                    }
                }
            }
            Tab::Import => {
                let l = self.import_layout();
                let hit = |(bx, by, bw): (i32, i32, i32)| d::inside(p, bx, by, bw, 20);
                if hit(l.field) {
                    self.focus(m, Field::Link, x);
                } else if hit(l.paste) {
                    return Action::Paste;
                } else if hit(l.go) {
                    return self.import_action();
                } else if hit(l.choose) {
                    return if self.pick_files {
                        Action::PickFiles
                    } else {
                        Action::OpenFolder
                    };
                }
                return Action::None;
            }
        }
        let (tap, row) = self.tap_at(p.0, p.1);
        let (lx, ly, lw, lh) = self.list_area();
        if d::inside(p, lx, ly, lw, lh) {
            self.phone_ui.press = Some(Press {
                y,
                last: y,
                dragged: false,
                tap,
                row,
            });
        }
        Action::None
    }
    pub(super) fn phone_drag(&mut self, y: f64) {
        let Some(press) = &mut self.phone_ui.press else {
            return;
        };
        if !press.dragged && (y - press.y).abs() <= 4.0 {
            return;
        }
        press.dragged = true;
        let delta = y - press.last;
        press.last = y;
        self.scroll_by(-delta);
    }
    pub(super) fn phone_release(&mut self) -> Action {
        let Some(press) = self.phone_ui.press.take() else {
            return Action::None;
        };
        if press.dragged {
            return Action::None;
        }
        match press.tap {
            Some(Tap::Toggle(id)) => self.toggle_pack(&id),
            Some(Tap::Move(id, up)) => {
                if let Some(i) = self.model_index(1, &id)
                    && self.model.move_by(true, i, up)
                {
                    self.changed = true;
                    self.populate(None);
                }
            }
            Some(Tap::Install(i)) => return Action::BrowsePick(i),
            Some(Tap::More) => {
                if let Some(b) = &mut self.browser {
                    b.load_more();
                }
            }
            Some(Tap::Retry) => self.browser_submit(),
            None => {}
        }
        Action::None
    }
    pub(super) fn phone_scroll(&mut self, amount: f64) {
        self.scroll_by(-amount * 18.0);
    }
    /// Return on the keyboard: Browse searches, Import imports; the keyboard goes away.
    pub(super) fn phone_enter(&mut self) -> Action {
        match self.phone_ui.field.take() {
            Some(Field::Browse) => {
                self.browser_submit();
                Action::None
            }
            Some(Field::Link) => self.import_action(),
            _ => Action::None,
        }
    }
    pub(super) fn phone_type(&mut self, m: &Measure, s: &str) {
        let mine = self.phone_ui.field == Some(Field::Mine);
        if let Some(f) = self.phone_field()
            && f.insert_text(m, s)
            && mine
        {
            self.phone_ui.scroll[Tab::Mine.index()] = 0.0;
        }
    }
    pub(super) fn phone_erase(&mut self, m: &Measure, count: isize) {
        let mine = self.phone_ui.field == Some(Field::Mine);
        if let Some(f) = self.phone_field()
            && f.delete_chars(m, -count)
            && mine
        {
            self.phone_ui.scroll[Tab::Mine.index()] = 0.0;
        }
    }
    pub(super) fn phone_shortcut(
        &mut self,
        m: &Measure,
        shortcut: crate::clipboard::EditShortcut,
        clipboard: &mut dyn crate::clipboard::Clipboard,
    ) -> bool {
        match self.phone_field() {
            Some(f) => {
                f.shortcut(m, shortcut, clipboard);
                true
            }
            None => false,
        }
    }
    /// Text from the clipboard into the link box: the first web address in it, else all of it.
    pub fn paste_link(&mut self, m: &Measure, text: &str) {
        let link = crate::pack_import::find_url(text).unwrap_or_else(|| text.trim().to_owned());
        self.phone_ui.link.set_value(m, &link);
    }
    /// Switches pack `id` on or off; an incompatible one asks first.
    fn toggle_pack(&mut self, id: &str) {
        if let Some(i) = self.model_index(1, id) {
            if self.model.activate(true, i, false) {
                self.changed = true;
                self.populate(None);
            }
        } else if let Some(i) = self.model_index(0, id) {
            if self
                .info(id)
                .is_some_and(|p| p.compat != Compat::Compatible)
            {
                self.open_confirm(id);
                return;
            }
            self.model.activate(false, i, true);
            self.changed = true;
            self.populate(None);
        }
    }
    /// A pack landed in the packs folder as `file` (an install or an import), after
    /// [`Self::refresh_packs`] listed it: it is switched on when it works with this version.
    /// Whether it was.
    pub fn pack_landed(&mut self, file: &str) -> bool {
        let id = format!("file/{file}");
        let on = match self.model_index(0, &id) {
            Some(i) if self.info(&id).is_some_and(|p| p.compat == Compat::Compatible) => {
                self.model.activate(false, i, true);
                self.changed = true;
                self.populate(None);
                true
            }
            _ => self.model_index(1, &id).is_some(),
        };
        self.phone_ui.landed = Some((file.to_owned(), on));
        on
    }

    pub(super) fn phone_draw(
        &self,
        out: &mut Vec<Draw>,
        m: &Measure,
        mouse: (i32, i32),
        blink_ms: u64,
        now_ms: i64,
    ) {
        d::fill(out, 0, 0, self.width, BAR, BAR_BG);
        d::fill(out, 0, BAR, self.width, BAR + 1, LINE);
        for (tab, x, w) in self.tab_boxes(m) {
            let on = tab == self.phone_ui.tab;
            let label = tr(tab.key());
            let rect = [x as f32, 4.0, w as f32, 20.0];
            crate::widgets::target_as(rect, Kind::Tab(on));
            crate::widgets::narratable(|| Narratable::button(label.plain(), rect, true));
            if on {
                d::fill(out, x, 4, x + w, 24, TAB_ON);
                d::fill(out, x + 3, 22, x + w - 3, 24, ACCENT);
            } else if d::inside(mouse, x, 4, w, 20) {
                d::fill(out, x, 4, x + w, 24, TAB_HOVER);
            }
            let lw = m.width(&label);
            let label = if on { label } else { muted(label) };
            d::text(out, label, x + (w - lw) / 2, 10, d::WHITE, true);
        }
        let (dx, dy) = self.done_box();
        let hover = d::inside(mouse, dx, dy, DONE_W, 20);
        crate::widgets::widget_cursor(hover, true);
        d::button(out, m, &tr("gui.done"), dx, dy, DONE_W, 20, true, hover, now_ms);
        match self.phone_ui.tab {
            Tab::Mine | Tab::Browse => self.draw_search_row(out, m, mouse, blink_ms, now_ms),
            Tab::Import => {
                self.draw_import(out, m, mouse, blink_ms, now_ms);
                return;
            }
        }
        self.draw_rows(out, m, mouse, now_ms);
    }

    fn draw_search_row(
        &self,
        out: &mut Vec<Draw>,
        m: &Measure,
        mouse: (i32, i32),
        blink_ms: u64,
        now_ms: i64,
    ) {
        let (_, _, bx) = self.search_row();
        let browse = self.phone_ui.tab == Tab::Browse;
        let (field, which, button) = if browse {
            (&self.browser_search, Field::Browse, "horizon.pack.search")
        } else {
            (&self.search, Field::Mine, "horizon.pack.phone.folder")
        };
        let mut field = field.clone();
        field.focused = self.phone_ui.field == Some(which);
        field.draw(out, m, if field.focused { blink_ms } else { 0 }, None);
        let hover = d::inside(mouse, bx, BOX_Y, BUTTON_W, BOX_H);
        crate::widgets::widget_cursor(hover, true);
        let searching = self.browser.as_ref().is_some_and(|b| b.searching);
        d::button(
            out,
            m,
            &tr(button),
            bx,
            BOX_Y,
            BUTTON_W,
            BOX_H,
            !(browse && searching),
            hover,
            now_ms,
        );
        if !browse {
            return;
        }
        let filters = self.browser.as_ref().map(|b| &b.filters);
        for (i, (cx, cw)) in self.chip_boxes(m).into_iter().enumerate() {
            let on = filters.is_some_and(|f| f.contains(&i));
            let rect = [cx as f32, CHIP_Y as f32, cw as f32, CHIP_H as f32];
            crate::widgets::target_as(rect, Kind::Button);
            let label = tr(crate::pack_browser::FILTERS[i].0);
            crate::widgets::narratable(|| Narratable::button(label.plain(), rect, true));
            d::fill(out, cx, CHIP_Y, cx + cw, CHIP_Y + CHIP_H, if on { SWITCH_ON } else { CHIP });
            if !on && d::inside(mouse, cx, CHIP_Y, cw, CHIP_H) {
                d::fill(out, cx, CHIP_Y, cx + cw, CHIP_Y + CHIP_H, TAB_HOVER);
            }
            let lw = m.width(&label).min(cw - 4);
            let label = if on { label } else { muted(label) };
            d::string_widget(out, m, &label, cx + (cw - lw) / 2, CHIP_Y + 3, cw - 4);
        }
    }

    fn draw_rows(&self, out: &mut Vec<Draw>, m: &Measure, mouse: (i32, i32), now_ms: i64) {
        let (lx, ly, lw, lh) = self.list_area();
        d::fill(out, lx, ly, lx + lw, ly + lh, LIST_BG);
        out.push(Draw::Scissor {
            x0: lx.clamp(0, self.width),
            y0: ly.clamp(0, self.height),
            x1: (lx + lw).clamp(0, self.width),
            y1: (ly + lh).clamp(0, self.height),
        });
        if let Some(Press {
            dragged: false,
            row: Some((top, h)),
            ..
        }) = &self.phone_ui.press
        {
            d::fill(out, lx, *top, lx + lw, top + h, PRESSED);
        }
        for (item, top) in self.rows() {
            let h = item.height();
            if top + h < ly || top > ly + lh {
                continue;
            }
            crate::widgets::target_as(
                [lx as f32, top.max(ly) as f32, lw as f32, h.min(ly + lh - top) as f32],
                Kind::Row,
            );
            self.draw_item(out, m, &item, lx, top, lw, mouse, now_ms);
        }
        out.push(Draw::NoScissor);
        let max = self.max_scroll();
        if max > 0.0 {
            let content = f64::from(lh) + max;
            let bar = ((f64::from(lh) * f64::from(lh) / content) as i32).clamp(16, lh);
            let y = ly + (f64::from(lh - bar) * self.scroll_now() / max) as i32;
            d::fill(out, lx + lw - 3, y, lx + lw - 1, y + bar, THUMB);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_item(
        &self,
        out: &mut Vec<Draw>,
        m: &Measure,
        item: &Item,
        x: i32,
        top: i32,
        w: i32,
        mouse: (i32, i32),
        now_ms: i64,
    ) {
        match item {
            Item::Header(key, n, order) => {
                let t = Text::translate(key, &[Text::literal(n.to_string())]).with_style(&Style {
                    bold: Some(true),
                    ..Style::default()
                });
                d::text(out, t, x + 8, top + 6, d::WHITE, true);
                if *order {
                    let hint = muted(tr("horizon.pack.phone.order"));
                    let hw = m.width(&hint);
                    d::text(out, hint, x + w - 8 - hw, top + 6, d::WHITE, true);
                }
                d::fill(out, x + 6, top + HEADER_H - 2, x + w - 6, top + HEADER_H - 1, LINE);
            }
            Item::Note(key) => {
                d::string_widget(out, m, &muted(tr(key)), x + 8, top + 4, w - 16);
            }
            Item::Pack(id, active) => self.draw_pack(out, m, id, *active, x, top, w),
            Item::Problem(i) => {
                let Some(problem) = self.problems.get(*i) else {
                    return;
                };
                d::blit(
                    out,
                    "textures/misc/unknown_pack.png",
                    x + 8,
                    top + 4,
                    (0.0, 0.0),
                    24,
                    24,
                    [24, 24],
                );
                let (tx, tw) = (x + 42, w - 50);
                d::string_widget(out, m, &Text::literal(problem.name.clone()), tx, top + 3, tw);
                let detail = match &problem.kind {
                    crate::packs::ProblemKind::Nested(folder) => folder.clone(),
                    _ => String::new(),
                };
                let why = Text::translate(problem.kind.key(), &[Text::literal(detail)])
                    .with_color(WARN);
                let lines = d::label_lines(m, &why, tw, 2, &Style::color(WARN));
                d::label(out, &lines, tx, top + 13, tw, false);
                d::fill(out, x + 6, top + PROBLEM_H - 1, x + w - 6, top + PROBLEM_H, ROW_LINE);
            }
            Item::Hit(i) => self.draw_hit(out, m, *i, x, top, w, mouse),
            Item::More => {
                let loading = self.browser.as_ref().is_some_and(|b| b.loading_more);
                if loading {
                    let t = muted(tr("horizon.pack.phone.loading"));
                    let tw = m.width(&t);
                    d::text(out, t, x + (w - tw) / 2, top + 10, d::WHITE, true);
                } else {
                    let (bx, bw) = (x + (w - 110) / 2, 110);
                    let hover = d::inside(mouse, bx, top + 4, bw, 20);
                    d::button(
                        out,
                        m,
                        &tr("horizon.pack.phone.loadMore"),
                        bx,
                        top + 4,
                        bw,
                        20,
                        true,
                        hover,
                        now_ms,
                    );
                }
            }
            Item::Status => {
                let Some(b) = &self.browser else { return };
                let (message, retry) = if b.searching {
                    (tr("horizon.pack.addWorking"), false)
                } else if let Some(status) = &b.status {
                    (
                        Text::translate("horizon.pack.addFailed", &[Text::literal(status.clone())]),
                        true,
                    )
                } else {
                    (tr("horizon.pack.addNone"), false)
                };
                let lines = d::label_lines(m, &muted(message), w - 24, 3, &Style::color(MUTED));
                d::label(out, &lines, x + 12, top + 8, w - 24, true);
                if retry {
                    let (bx, bw) = (x + (w - 90) / 2, 90);
                    let hover = d::inside(mouse, bx, top + 38, bw, 20);
                    d::button(
                        out,
                        m,
                        &tr("horizon.pack.phone.retry"),
                        bx,
                        top + 38,
                        bw,
                        20,
                        true,
                        hover,
                        now_ms,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pack(
        &self,
        out: &mut Vec<Draw>,
        m: &Measure,
        id: &str,
        active: bool,
        x: i32,
        top: i32,
        w: i32,
    ) {
        let Some(p) = self.info(id) else { return };
        d::fill(out, x + 6, top + PACK_H - 1, x + w - 6, top + PACK_H, ROW_LINE);
        let icon = if p.icon.is_some() {
            icon_texture(id)
        } else {
            "textures/misc/unknown_pack.png".into()
        };
        d::blit(out, &icon, x + 4, top + 4, (0.0, 0.0), 32, 32, [32, 32]);
        let ((sx, sy), ux, dx, ay) = Self::pack_controls(x, top, w);
        let (up, down, off) = self.pack_moves(id, active);
        let mut right = sx - 6;
        if active && !off {
            let t = muted(tr("horizon.pack.phone.always"));
            let tw = m.width(&t);
            d::text(out, t, x + w - 8 - tw, top + 16, d::WHITE, true);
            right = x + w - 8 - tw - 6;
        } else {
            switch(out, sx, sy, active);
        }
        if up || down {
            arrow_button(out, ux, ay, true, up);
            arrow_button(out, dx, ay, false, down);
            right = ux - 6;
        }
        let tx = x + 42;
        let tw = (right - tx).max(20);
        d::string_widget(out, m, &p.title, tx, top + 5, tw);
        let (description, style) = p.extended_description();
        let mut y = top + 16;
        let mut rows = 2;
        if p.compat != Compat::Compatible {
            let note = tr(&format!("pack.incompatible.{}", p.compat.key())).with_color(WARN);
            d::string_widget(out, m, &note, tx, y, tw);
            y += 10;
            rows = 1;
        }
        let lines = d::label_lines(m, &description, tw, rows, &style);
        d::label(out, &lines, tx, y, tw, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_hit(
        &self,
        out: &mut Vec<Draw>,
        m: &Measure,
        i: usize,
        x: i32,
        top: i32,
        w: i32,
        mouse: (i32, i32),
    ) {
        let Some(b) = &self.browser else { return };
        let Some(hit) = b.hits.get(i) else { return };
        d::fill(out, x + 6, top + HIT_H - 1, x + w - 6, top + HIT_H, ROW_LINE);
        let texture = icon_texture(&hit.id);
        if self.icons.contains_key(&texture) {
            out.push(Draw::Blit {
                texture,
                x: x + 4,
                y: top + 6,
                w: 32,
                h: 32,
                u: 0.0,
                v: 0.0,
                src: [PACK_ICON_SIZE as i32, PACK_ICON_SIZE as i32],
                tex: [PACK_ICON_SIZE as i32, PACK_ICON_SIZE as i32],
                color: d::WHITE,
            });
        } else {
            d::blit(
                out,
                "textures/misc/unknown_pack.png",
                x + 4,
                top + 6,
                (0.0, 0.0),
                32,
                32,
                [32, 32],
            );
        }
        let (bx, by) = Self::install_box(x, top, w);
        let done = b.installed.contains_key(&hit.id);
        let running = b.installing.as_deref() == Some(hit.id.as_str());
        let failed = b
            .install_failed
            .as_ref()
            .filter(|(project, _)| *project == hit.id)
            .map(|(_, reason)| reason);
        let label = if done {
            tr("horizon.pack.installed")
        } else if running {
            tr("horizon.pack.installing")
        } else if failed.is_some() {
            tr("horizon.pack.phone.retry")
        } else {
            tr("horizon.pack.install")
        };
        let face = if done {
            INSTALLED_GREEN
        } else if b.installing.is_some() {
            DIM_GREEN
        } else if d::inside(mouse, bx, by, INSTALL, 20) {
            GREEN_HOVER
        } else {
            GREEN
        };
        green_button(out, m, &label, bx, by, INSTALL, face);
        let tx = x + 42;
        let tw = (bx - 6 - tx).max(20);
        let title = Text::literal(hit.title.clone()).with_style(&Style {
            bold: Some(true),
            ..Style::default()
        });
        d::string_widget(out, m, &title, tx, top + 5, tw);
        let title_w = m.width(&title);
        if !hit.author.is_empty() {
            let by_author = muted(Text::translate(
                "horizon.pack.phone.by",
                &[Text::literal(hit.author.clone())],
            ));
            if title_w + 6 + m.width(&by_author) <= tw {
                d::text(out, by_author, tx + title_w + 6, top + 5, d::WHITE, true);
            }
        }
        let (body, color) = match failed {
            Some(reason) => (
                Text::translate("horizon.pack.addFailed", &[Text::literal(reason.clone())]),
                WARN,
            ),
            None => (Text::literal(hit.description.clone()), MUTED),
        };
        let lines = d::label_lines(m, &body.with_color(color), tw, 2, &Style::color(color));
        d::label(out, &lines, tx, top + 16, tw, false);
    }

    fn draw_import(
        &self,
        out: &mut Vec<Draw>,
        m: &Measure,
        mouse: (i32, i32),
        blink_ms: u64,
        now_ms: i64,
    ) {
        let l = self.import_layout();
        d::string_widget(
            out,
            m,
            &muted(tr("horizon.pack.import.linkLabel")),
            l.left,
            l.label_y,
            l.width,
        );
        let mut field = self.phone_ui.link.clone();
        field.focused = self.phone_ui.field == Some(Field::Link);
        field.draw(out, m, if field.focused { blink_ms } else { 0 }, None);
        let busy = self.importer.busy();
        let button = |out: &mut Vec<Draw>, key: &str, (bx, by, bw): (i32, i32, i32), active| {
            let hover = d::inside(mouse, bx, by, bw, 20);
            crate::widgets::widget_cursor(hover, active);
            d::button(out, m, &tr(key), bx, by, bw, 20, active, hover, now_ms);
        };
        button(out, "horizon.pack.import.paste", l.paste, true);
        button(out, "horizon.pack.import.go", l.go, !busy);
        let status = match &self.importer.state {
            Import::Idle => None,
            Import::Working { got, total } => Some((
                match total {
                    Some(total) => Text::translate(
                        "horizon.pack.import.workingOf",
                        &[megabytes(*got), megabytes(*total)],
                    ),
                    None => Text::translate("horizon.pack.import.working", &[megabytes(*got)]),
                },
                MUTED,
            )),
            Import::Added(file) => {
                let on = self
                    .phone_ui
                    .landed
                    .as_ref()
                    .filter(|(landed, _)| landed == file)
                    .map(|(_, on)| *on);
                let key = match on {
                    Some(true) => "horizon.pack.import.addedOn",
                    Some(false) => "horizon.pack.import.addedOff",
                    None => "horizon.pack.import.added",
                };
                Some((Text::translate(key, &[Text::literal(file.clone())]), GOOD))
            }
            Import::Failed(f) => Some((
                Text::translate(f.key, &[Text::literal(f.detail.clone())]),
                WARN,
            )),
        };
        if let Some((text, color)) = status {
            let lines = d::label_lines(m, &text.with_color(color), l.width, 3, &Style::color(color));
            d::label(out, &lines, l.left, l.status_y, l.width, false);
        }
        let or = muted(tr("horizon.pack.import.or"));
        let ow = m.width(&or);
        let mid = l.left + l.width / 2;
        d::fill(out, l.left, l.or_y + 4, mid - ow / 2 - 6, l.or_y + 5, LINE);
        d::fill(out, mid + ow / 2 + 6, l.or_y + 4, l.left + l.width, l.or_y + 5, LINE);
        d::text(out, or, mid - ow / 2, l.or_y, d::WHITE, true);
        let choose = if self.pick_files {
            "horizon.pack.import.choose"
        } else {
            "horizon.pack.import.openFolder"
        };
        button(out, choose, l.choose, true);
        let help = muted(tr("horizon.pack.import.help"));
        let rows = ((self.height - l.help_y - 4) / 9).clamp(1, 6) as usize;
        let lines = d::label_lines(m, &help, l.width, rows, &Style::color(MUTED));
        d::label(out, &lines, l.left, l.help_y, l.width, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack_browser::{Browser, Hit};

    fn atlas() -> HudAtlas {
        HudAtlas::build(std::path::Path::new("/nonexistent/horizon-test-assets")).unwrap()
    }

    fn pack(id: &str, compat: Compat) -> PackInfo {
        PackInfo {
            id: id.into(),
            title: Text::literal(id),
            description: Text::literal("A pack"),
            description_style: Style::default(),
            source: Source::Default,
            compat,
            icon: None,
            required: false,
            position: Position::Top,
            fixed: false,
        }
    }

    fn vanilla() -> PackInfo {
        PackInfo {
            required: true,
            fixed: true,
            position: Position::Bottom,
            ..pack("vanilla", Compat::Compatible)
        }
    }

    /// A phone-sized screen with `n` packs of the player's own (none on), and the default.
    fn screen(m: &Measure, w: i32, h: i32, n: usize) -> PackScreen {
        let mut packs: Vec<PackInfo> = (0..n)
            .map(|i| pack(&format!("file/Pack {i:02}.zip"), Compat::Compatible))
            .collect();
        packs.push(vanilla());
        let mut s = PackScreen::new(m, tr("resourcePack.title"), w, h, false, packs, &["vanilla".into()]);
        s.browsing_allowed = true;
        s.set_phone(true);
        s
    }

    fn hit(i: usize) -> Hit {
        Hit {
            id: format!("p{i}"),
            title: format!("Pack {i}"),
            author: "someone".into(),
            description: "Nice".into(),
            downloads: 0,
            icon_url: String::new(),
        }
    }

    /// The row of pack `id`: its top.
    fn row_of(s: &PackScreen, id: &str) -> Option<i32> {
        s.rows().into_iter().find_map(|(item, top)| match item {
            Item::Pack(p, _) if p == id => Some(top),
            _ => None,
        })
    }

    fn tap(s: &mut PackScreen, m: &Measure, x: i32, y: i32) -> Action {
        let a = s.click(m, f64::from(x), f64::from(y));
        if a != Action::None {
            return a;
        }
        s.release()
    }

    #[test]
    fn opening_it_brings_no_keyboard() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let s = screen(&m, 639, 295, 3);
        assert!(!s.search_focused(), "the keyboard would cover the list");
        // A tap on the search box brings it, a tap elsewhere puts it away.
        let mut s = s;
        let (fx, _, _) = s.search_row();
        tap(&mut s, &m, fx + 10, BOX_Y + 5);
        assert!(s.search_focused());
        let (lx, ly, _, _) = s.list_area();
        tap(&mut s, &m, lx + 5, ly + 5);
        assert!(!s.search_focused());
    }

    #[test]
    fn every_pack_can_be_scrolled_to_on_a_small_phone() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        for (w, h) in [(639, 295), (444, 250), (420, 230)] {
            let mut s = screen(&m, w, h, 30);
            let (_, ly, _, lh) = s.list_area();
            // The bar, the search row and the list fit the screen.
            assert!(ly + lh <= h && lh >= 100, "{w}x{h}: list {ly}+{lh}");
            // Swipes reach the last pack, and the list never scrolls past its end.
            for _ in 0..200 {
                s.scroll(10.0, f64::from(ly + 10), -3.0);
            }
            let last = row_of(&s, "file/Pack 29.zip").unwrap();
            assert!(last >= ly && last + PACK_H <= ly + lh + 2, "{w}x{h}: last row at {last}");
            s.scroll(10.0, f64::from(ly + 10), 1000.0);
            assert_eq!(s.scroll_now(), 0.0);
            // Every row is drawn without a panic, and its controls stay inside the screen.
            let draws = s.draw(&m, (0, 0), 0, 0);
            assert!(!draws.is_empty());
            let ((sx, _), ux, _, _) = PackScreen::pack_controls(s.list_area().0, 0, s.list_area().2);
            assert!(sx + SWITCH_W <= w && ux > 60, "{w}x{h}");
        }
    }

    #[test]
    fn a_tap_switches_a_pack_on_and_a_drag_only_scrolls() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let mut s = screen(&m, 639, 295, 12);
        let (lx, ly, lw, _) = s.list_area();
        let top = row_of(&s, "file/Pack 00.zip").unwrap();
        // A drag that starts on a pack scrolls and leaves it off.
        s.click(&m, f64::from(lx + 100), f64::from(top + 10));
        s.drag(f64::from(top + 10 - 30));
        s.drag(f64::from(top + 10 - 60));
        assert_eq!(s.release(), Action::None);
        assert!(s.scroll_now() > 0.0);
        assert!(s.model.selected.iter().all(|p| p.id != "file/Pack 00.zip"));
        // A tap on it switches it on: it moves to the active section, at the top.
        s.scroll(0.0, f64::from(ly), 100.0);
        let top = row_of(&s, "file/Pack 00.zip").unwrap();
        tap(&mut s, &m, lx + 100, top + 10);
        assert_eq!(s.model.selected.first().map(|p| p.id.as_str()), Some("file/Pack 00.zip"));
        assert!(s.changed);
        // A second one goes above it; Down moves it back below.
        let top = row_of(&s, "file/Pack 01.zip").unwrap();
        tap(&mut s, &m, lx + 100, top + 10);
        let ids = |s: &PackScreen| s.model.selected.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s)[..2], ["file/Pack 01.zip", "file/Pack 00.zip"]);
        let top = row_of(&s, "file/Pack 01.zip").unwrap();
        let (_, _, dx, ay) = PackScreen::pack_controls(lx, top, lw);
        tap(&mut s, &m, dx + 5, ay + 5);
        assert_eq!(ids(&s)[..2], ["file/Pack 00.zip", "file/Pack 01.zip"]);
        // The default pack can't be switched off or moved: it has no controls, and a tap
        // anywhere on it does nothing.
        let top = row_of(&s, "vanilla").unwrap();
        assert_eq!(s.pack_moves("vanilla", true), (false, false, false));
        let (_, ux, dx, ay) = PackScreen::pack_controls(lx, top, lw);
        for x in [lx + 100, ux + 5, dx + 5] {
            tap(&mut s, &m, x, ay + 5);
        }
        assert_eq!(ids(&s).last().map(String::as_str), Some("vanilla"));
        // Off again with a tap.
        let top = row_of(&s, "file/Pack 00.zip").unwrap();
        tap(&mut s, &m, lx + 100, top + 10);
        assert!(!ids(&s).contains(&"file/Pack 00.zip".to_owned()));
    }

    #[test]
    fn an_incompatible_pack_asks_first() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let packs = vec![pack("file/Old.zip", Compat::TooOld), vanilla()];
        let mut s = PackScreen::new(&m, tr("resourcePack.title"), 639, 295, false, packs, &[]);
        s.set_phone(true);
        let (lx, _, _, _) = s.list_area();
        let top = row_of(&s, "file/Old.zip").unwrap();
        tap(&mut s, &m, lx + 100, top + 10);
        assert!(s.confirming(), "the vanilla question first");
        assert!(s.model.selected.iter().all(|p| p.id != "file/Old.zip"));
    }

    #[test]
    fn browse_lists_every_hit_and_asks_for_more_at_the_end() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let mut s = screen(&m, 444, 250, 0);
        let tabs = s.tab_boxes(&m);
        let (_, bx, _) = tabs.iter().find(|(t, _, _)| *t == Tab::Browse).copied().unwrap();
        tap(&mut s, &m, bx + 5, 10);
        assert_eq!(s.phone_tab(), Tab::Browse);
        let mut b = Browser::new();
        b.set_page_for_tests((0..20).map(hit).collect(), 45);
        s.browser = Some(b);
        // All twenty can be reached, not just the first few that fit.
        let (_, ly, _, lh) = s.list_area();
        for _ in 0..200 {
            s.scroll(10.0, f64::from(ly + 10), -3.0);
        }
        let rows = s.rows();
        let last = rows.iter().find(|(item, _)| *item == Item::Hit(19)).unwrap().1;
        assert!(last + HIT_H <= ly + lh + MORE_H + 2, "hit 19 at {last}");
        assert!(rows.iter().any(|(item, _)| *item == Item::More));
        // Scrolling to the end asked for the next page.
        assert!(s.browser.as_ref().unwrap().loading_more);
        // Install on a hit's row asks the game to download it.
        s.browser.as_mut().unwrap().loading_more = false;
        let (lx, _, lw, _) = s.list_area();
        let top = s.rows().iter().find(|(item, _)| *item == Item::Hit(19)).unwrap().1;
        let (ix, iy) = PackScreen::install_box(lx, top, lw);
        assert_eq!(tap(&mut s, &m, ix + 5, iy + 5), Action::BrowsePick(19));
    }

    #[test]
    fn return_searches_what_was_typed() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let mut s = screen(&m, 639, 295, 0);
        s.open_tab(Tab::Browse);
        let (fx, _, _) = s.search_row();
        tap(&mut s, &m, fx + 10, BOX_Y + 5);
        assert!(s.search_focused());
        s.type_text(&m, "faithful");
        assert_eq!(s.enter(&m), Action::None);
        assert_eq!(s.browser.as_ref().map(|b| b.query.as_str()), Some("faithful"));
        assert!(s.browser.as_ref().unwrap().searching);
        assert!(!s.search_focused(), "the keyboard goes away");
    }

    #[test]
    fn import_takes_a_pasted_link_and_offers_the_file_picker() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let mut s = screen(&m, 639, 295, 0);
        s.pick_files = true;
        s.open_tab(Tab::Import);
        let l = s.import_layout();
        assert_eq!(tap(&mut s, &m, l.paste.0 + 5, l.paste.1 + 5), Action::Paste);
        s.paste_link(&m, "here: https://files.catbox.moe/ab12cd.zip thanks");
        assert_eq!(s.phone_ui.link.value, "https://files.catbox.moe/ab12cd.zip");
        assert_eq!(
            tap(&mut s, &m, l.go.0 + 5, l.go.1 + 5),
            Action::ImportLink("https://files.catbox.moe/ab12cd.zip".into())
        );
        assert_eq!(tap(&mut s, &m, l.choose.0 + 5, l.choose.1 + 5), Action::PickFiles);
        // Return in the link box imports too.
        tap(&mut s, &m, l.field.0 + 5, l.field.1 + 5);
        assert!(s.search_focused());
        assert_eq!(
            s.enter(&m),
            Action::ImportLink("https://files.catbox.moe/ab12cd.zip".into())
        );
        // Without the picker, the button opens the packs folder.
        s.pick_files = false;
        assert_eq!(tap(&mut s, &m, l.choose.0 + 5, l.choose.1 + 5), Action::OpenFolder);
        // The tab draws everything inside the screen at the smallest size.
        let s = screen(&m, 420, 230, 0);
        let l = s.import_layout();
        assert!(l.help_y + 9 < 230 && l.left >= SIDE);
    }

    #[test]
    fn a_pack_that_lands_is_switched_on_and_listed_without_closing_anything() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let mut s = screen(&m, 639, 295, 2);
        s.open_tab(Tab::Browse);
        s.browser.as_mut().unwrap().query = "kept".into();
        let mut packs: Vec<PackInfo> = (0..2)
            .map(|i| pack(&format!("file/Pack {i:02}.zip"), Compat::Compatible))
            .collect();
        packs.push(pack("file/New.zip", Compat::Compatible));
        packs.push(pack("file/Old.zip", Compat::TooOld));
        packs.push(vanilla());
        s.refresh_packs(packs, Vec::new());
        assert!(s.pack_landed("New.zip"));
        assert_eq!(s.model.selected.first().map(|p| p.id.as_str()), Some("file/New.zip"));
        // One made for another version lands off, for the player to decide.
        assert!(!s.pack_landed("Old.zip"));
        assert!(s.model.selected.iter().all(|p| p.id != "file/Old.zip"));
        // The browser and its search are still there.
        assert_eq!(s.phone_tab(), Tab::Browse);
        assert_eq!(s.browser.as_ref().map(|b| b.query.as_str()), Some("kept"));
    }

    #[test]
    fn files_that_are_not_packs_are_listed_with_why() {
        let atlas = atlas();
        let m = Measure(&atlas.font);
        let mut s = screen(&m, 639, 295, 1);
        s.problems = vec![crate::packs::Problem {
            name: "Pack.mcpack".into(),
            kind: crate::packs::ProblemKind::Bedrock,
        }];
        let items = s.items();
        assert!(items.contains(&Item::Header("horizon.pack.phone.notLoaded", 1, false)));
        assert!(items.contains(&Item::Problem(0)));
        let draws = s.draw(&m, (0, 0), 0, 0);
        assert!(draws.iter().any(|d| matches!(d, Draw::Text { text, .. } if text.plain() == "Pack.mcpack")));
    }
}
