//! Touch controls (Horizon's own; the iOS build, docs/ios.md): fingers on the glass become the
//! inputs the game already takes.
//!
//! - **In a screen** (title, menus, inventories) a finger is the mouse. A tap is a left click
//!   where it lands. A quick vertical swipe scrolls. A sideways drag, or a drag after holding
//!   still for a moment, is a left button drag (sliders, scroll bars). A second finger tapped
//!   while the first rests is a right click at the first finger.
//! - **In the world** the left of the screen is a floating move stick (or, with Extra Settings'
//!   Movement on D-pad, Bedrock's fixed D-pad), the buttons are the controller's (pad.rs merges
//!   them as one more pad), and a finger anywhere else turns the view like a grabbed mouse. A
//!   finger on a button turns the view too, so mining follows the thumb (with Button Lock, only
//!   on Hit and Use). With Gyro Aim, turning the phone turns the view as well.
//! - **Controls: Bedrock** (Extra Settings) puts the buttons where Bedrock Edition has them and
//!   plays as it does: no Hit or Use; a tap on the world uses or places (or hits a mob), and a
//!   finger held still breaks (or uses a mob, eats, draws a bow), aimed at the finger in the
//!   player's own worlds and at the crosshair on servers (`touch_aims`). The hotbar's slots are
//!   tapped, one held drops its stack, and Sneak locks with a double tap.
//!
//! The logic here is plain data in and out (`Controls::touch` returns what the game should do),
//! so it is tested without a window.

use super::event_loop::EventLoopCtl;
use super::{Game, Screen, input_trace};
use horizon_client::gamepad::{Button, PadState};
use horizon_client::hud::{HudBatch, rgba};
use std::time::{Duration, Instant};
use winit::event::{
    DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
};
use winit::window::{Window, WindowId};

/// A press held this long without moving becomes a drag instead of a scroll.
const HOLD: Duration = Duration::from_millis(220);
/// Finger travel per degree-ish of turn, against a mouse's counts.
const LOOK_SCALE: f64 = 0.55;
/// The move stick past this many radii holds sprint.
const SPRINT_AT: f32 = 1.6;
/// Virtual Mouse: the cursor goes this much farther than the finger, as on a trackpad.
const POINTER_SPEED: f64 = 1.6;
/// Virtual Mouse: a finger held still this long, then moved, drags with the button down.
const POINTER_HOLD: Duration = Duration::from_millis(400);
/// Auto Sprint: the stick pushed this far (its edge), mostly forward, sprints.
const AUTO_SPRINT_AT: f32 = 0.95;
/// D-pad: forward tapped again this soon after it was let go sprints (Bedrock's double tap).
const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// Gyro Aim: grabbed-mouse counts per radian the phone turns, at its Low speed. The game turns
/// 0.15 degrees a count at the default mouse sensitivity, so the view follows the phone one to one.
const GYRO_COUNTS: f64 = 180.0 / std::f64::consts::PI / 0.15;
/// Controls: Bedrock: a finger held still this long on the world starts its hold (break, eat,
/// use a mob); one let go sooner, unmoved, was a tap.
const WORLD_HOLD: Duration = Duration::from_millis(280);
/// Controls: Bedrock: a lifted finger's point still aims this long, for its tap's tick.
const AIM_LINGER: Duration = Duration::from_millis(250);
/// Controls: Bedrock: a hotbar slot held this long drops its whole stack.
const DROP_HOLD: Duration = Duration::from_millis(1000);
/// Controls: Bedrock: the number key of each hotbar slot.
const HOTBAR_KEYS: [&[&str]; 9] = [
    &["1"],
    &["2"],
    &["3"],
    &["4"],
    &["5"],
    &["6"],
    &["7"],
    &["8"],
    &["9"],
];
/// Drops the selected stack whole (Ctrl+Q).
const DROP_STACK: &[&str] = &["ctrl", "q"];
/// The sneak key, which Bedrock's Sneak holds down.
const SNEAK_KEY: &[&str] = &["shift"];

/// What a button on the glass does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Key {
    Pad(Button),
    /// 0 is the left trigger (use), 1 the right (attack).
    Trigger(usize),
    /// Keyboard keys (`horizon-ctl key`'s names), held in order while the finger stays: F1, F3,
    /// or a debug combination such as F3 then G.
    Keys(&'static [&'static str]),
    /// Bedrock's Sneak: the sneak key while held; a double tap locks it down, another unlocks.
    Sneak,
}

/// One action a touch button can have.
pub(super) struct Action {
    /// Its name in `touch-controls.json`.
    pub id: &'static str,
    /// On the button.
    pub label: &'static str,
    /// In Edit HUD's Add list.
    pub name: &'static str,
    pub key: Key,
}

const fn action(id: &'static str, label: &'static str, name: &'static str, key: Key) -> Action {
    Action {
        id,
        label,
        name,
        key,
    }
}

/// Every action, in Edit HUD's order. The controller's buttons go through the virtual pad (their
/// bindings: docs/controllers.md); the others press keyboard keys.
pub(super) const ACTIONS: &[Action] = &[
    action("jump", "Jump", "Jump", Key::Pad(Button::South)),
    action("sneak", "Sneak", "Sneak", Key::Pad(Button::RightStick)),
    action("sneak_bedrock", "Sneak", "Sneak (Bedrock)", Key::Sneak),
    action("use", "Use", "Use / place", Key::Trigger(0)),
    action("hit", "Hit", "Attack / mine", Key::Trigger(1)),
    action("inventory", "Inv", "Inventory", Key::Pad(Button::North)),
    action("chat", "Chat", "Chat", Key::Pad(Button::DPadRight)),
    action("drop", "Drop", "Drop item", Key::Pad(Button::East)),
    action("camera", "Cam", "Camera (F5)", Key::Pad(Button::DPadUp)),
    action("hotbar_previous", "<", "Hotbar left", Key::Pad(Button::LeftBumper)),
    action("hotbar_next", ">", "Hotbar right", Key::Pad(Button::RightBumper)),
    action("sprint", "Run", "Sprint", Key::Pad(Button::LeftStick)),
    action("swap_hands", "Swap", "Swap hands", Key::Pad(Button::West)),
    action("pick_block", "Pick", "Pick block", Key::Pad(Button::DPadLeft)),
    action("advancements", "Adv", "Advancements", Key::Pad(Button::DPadDown)),
    action("player_list", "List", "Player list", Key::Pad(Button::Select)),
    action("command", "/", "Command (/)", Key::Keys(&["slash"])),
    action("hotbar_1", "1", "Hotbar slot 1", Key::Keys(&["1"])),
    action("hotbar_2", "2", "Hotbar slot 2", Key::Keys(&["2"])),
    action("hotbar_3", "3", "Hotbar slot 3", Key::Keys(&["3"])),
    action("hotbar_4", "4", "Hotbar slot 4", Key::Keys(&["4"])),
    action("hotbar_5", "5", "Hotbar slot 5", Key::Keys(&["5"])),
    action("hotbar_6", "6", "Hotbar slot 6", Key::Keys(&["6"])),
    action("hotbar_7", "7", "Hotbar slot 7", Key::Keys(&["7"])),
    action("hotbar_8", "8", "Hotbar slot 8", Key::Keys(&["8"])),
    action("hotbar_9", "9", "Hotbar slot 9", Key::Keys(&["9"])),
    action("f1", "F1", "F1 Hide HUD", Key::Keys(&["f1"])),
    action("f2", "F2", "F2 Screenshot", Key::Keys(&["f2"])),
    action("f3", "F3", "F3 Debug", Key::Keys(&["f3"])),
    action("f3_b", "F3+B", "F3+B Hitboxes", Key::Keys(&["f3", "b"])),
    action("f3_g", "F3+G", "F3+G Chunks", Key::Keys(&["f3", "g"])),
    action("f3_h", "F3+H", "F3+H Tooltips", Key::Keys(&["f3", "h"])),
    action("f3_n", "F3+N", "F3+N Spectator", Key::Keys(&["f3", "n"])),
    action("f3_t", "F3+T", "F3+T Packs", Key::Keys(&["f3", "t"])),
    action("f3_f4", "F3+F4", "F3+F4 Modes", Key::Keys(&["f3", "f4"])),
    // Simple Voice Chat (voice_chat.rs): its menu, push to talk while held, and mute.
    action("voice_menu", "VC", "VC menu", Key::Keys(&[super::voice_chat::TOUCH_MENU])),
    action("voice_talk", "Talk", "VC talk (hold)", Key::Keys(&[super::voice_chat::TOUCH_TALK])),
    action("voice_mute", "Mic", "VC mute", Key::Keys(&[super::voice_chat::TOUCH_MUTE])),
    // Keyboard keys for native mods' keys (Options > Mods > a mod's keys): the ones the mods
    // built into the iOS app use by default. A button holds its key while the finger stays.
    action("key_b", "B", "Key B (mods)", Key::Keys(&["b"])),
    action("key_c", "C", "Key C (mods)", Key::Keys(&["c"])),
    action("key_e", "E", "Key E (mods)", Key::Keys(&["e"])),
    action("key_g", "G", "Key G (mods)", Key::Keys(&["g"])),
    action("key_h", "H", "Key H (mods)", Key::Keys(&["h"])),
    action("key_i", "I", "Key I (mods)", Key::Keys(&["i"])),
    action("key_j", "J", "Key J (mods)", Key::Keys(&["j"])),
    action("key_k", "K", "Key K (mods)", Key::Keys(&["k"])),
    action("key_m", "M", "Key M (mods)", Key::Keys(&["m"])),
    action("key_n", "N", "Key N (mods)", Key::Keys(&["n"])),
    action("key_o", "O", "Key O (mods)", Key::Keys(&["o"])),
    action("key_p", "P", "Key P (mods)", Key::Keys(&["p"])),
    action("key_r", "R", "Key R (mods)", Key::Keys(&["r"])),
    action("key_u", "U", "Key U (mods)", Key::Keys(&["u"])),
    action("key_v", "V", "Key V (mods)", Key::Keys(&["v"])),
    action("key_x", "X", "Key X (mods)", Key::Keys(&["x"])),
    action("key_y", "Y", "Key Y (mods)", Key::Keys(&["y"])),
    action("key_z", "Z", "Key Z (mods)", Key::Keys(&["z"])),
    action("key_tab", "Tab", "Key Tab (mods)", Key::Keys(&["tab"])),
];

/// The action named `id`.
pub(super) fn find_action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// A button the player placed (Edit HUD): its action, its centre as shares of the screen's width
/// and height, and its side as a share of the short side.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

impl Placed {
    /// Its rectangle in window pixels.
    pub(super) fn rect(&self, [w, h]: [f32; 2]) -> [f32; 4] {
        let s = self.size * w.min(h);
        [self.x * w - s / 2.0, self.y * h - s / 2.0, s, s]
    }
}

/// One Edit HUD layout: the buttons, the move stick's area, the Esc button and how opaque they
/// are. Positions are shares of the screen, so a layout fits any screen of the same shape.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct HudLayout {
    pub buttons: Vec<Placed>,
    /// The move stick's area: x, y, width and height.
    pub stick: [f32; 4],
    /// The Esc button's centre.
    pub esc: [f32; 2],
    /// The Esc button's size, against its default.
    pub esc_scale: f32,
    /// 0.2 to 1.
    pub opacity: f32,
}

impl HudLayout {
    pub(super) fn stick_rect(&self, [w, h]: [f32; 2]) -> [f32; 4] {
        let [x, y, sw, sh] = self.stick;
        [x * w, y * h, sw * w, sh * h]
    }
    pub(super) fn esc_rect(&self, [w, h]: [f32; 2]) -> [f32; 4] {
        let u = w.min(h) * 0.15 * self.esc_scale;
        let [cx, cy] = self.esc;
        [cx * w - u * 0.4, cy * h - u * 0.25, u * 0.8, u * 0.5]
    }
}

/// How many layouts Edit HUD keeps.
pub(super) const LAYOUTS: usize = 3;

/// `touch-controls.json`: the layouts the player saved (none: the defaults) and the one in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct HudFile {
    pub active: usize,
    pub layouts: Vec<Option<HudLayout>>,
}

impl HudFile {
    fn current(&self) -> Option<&HudLayout> {
        self.layouts.get(self.active)?.as_ref()
    }
}

/// The file the layouts are kept in, in the game folder.
const LAYOUT_FILE: &str = "touch-controls.json";
/// Controls: Bedrock's own layouts, so Ferrite's stay as they were.
const BEDROCK_LAYOUT_FILE: &str = "touch-controls-bedrock.json";

/// The file of the layouts of a style.
fn layout_file(bedrock: bool) -> &'static str {
    if bedrock { BEDROCK_LAYOUT_FILE } else { LAYOUT_FILE }
}

fn parse_buttons(value: &serde_json::Value) -> Vec<Placed> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|b| {
                    let id = b.get("id")?.as_str()?;
                    find_action(id)?;
                    let n = |k: &str| b.get(k).and_then(serde_json::Value::as_f64).map(|v| v as f32);
                    Some(Placed {
                        id: id.to_owned(),
                        x: n("x")?.clamp(0.0, 1.0),
                        y: n("y")?.clamp(0.0, 1.0),
                        size: n("size")?.clamp(0.03, 0.5),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn numbers<const N: usize>(value: &serde_json::Value) -> Option<[f32; N]> {
    let list = value.as_array()?;
    let mut out = [0.0; N];
    for (slot, v) in out.iter_mut().zip(list) {
        *slot = (v.as_f64()? as f32).clamp(0.0, 1.0);
    }
    (list.len() == N).then_some(out)
}

fn parse_layout(value: &serde_json::Value, defaults: &HudLayout) -> Option<HudLayout> {
    if value.is_null() {
        return None;
    }
    Some(HudLayout {
        buttons: parse_buttons(&value["buttons"]),
        stick: numbers(&value["stick"]).unwrap_or(defaults.stick),
        esc: numbers(&value["esc"]).unwrap_or(defaults.esc),
        esc_scale: value["esc_scale"]
            .as_f64()
            .map_or(defaults.esc_scale, |v| (v as f32).clamp(0.5, 2.5)),
        // Edit HUD no longer sets it (its Fainter and Bolder took the screen): full, whatever an
        // earlier build saved.
        opacity: defaults.opacity,
    })
}

/// The file, read against the default layout (for what it leaves out). The first Edit HUD kept
/// one layout of buttons only: it is the first layout.
fn load_layouts(defaults: &HudLayout, path: &str) -> HudFile {
    let Some(value) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return HudFile::default();
    };
    if let Some(list) = value["layouts"].as_array() {
        return HudFile {
            active: value["active"].as_u64().unwrap_or(0) as usize,
            layouts: list.iter().take(LAYOUTS).map(|l| parse_layout(l, defaults)).collect(),
        };
    }
    HudFile {
        active: 0,
        layouts: vec![parse_layout(&value, defaults)],
    }
}

fn save_layouts(file: &HudFile, path: &str) {
    let layout = |l: &Option<HudLayout>| match l {
        None => serde_json::Value::Null,
        Some(l) => serde_json::json!({
            "buttons": l.buttons.iter().map(|b| serde_json::json!({
                "id": b.id, "x": b.x, "y": b.y, "size": b.size,
            })).collect::<Vec<_>>(),
            "stick": l.stick,
            "esc": l.esc,
            "esc_scale": l.esc_scale,
            "opacity": l.opacity,
        }),
    };
    let text = serde_json::json!({
        "active": file.active,
        "layouts": file.layouts.iter().map(layout).collect::<Vec<_>>(),
    })
    .to_string();
    if let Err(e) = std::fs::write(path, text) {
        log::warn!("Horizon: the touch layout could not be saved: {e}");
    }
}

/// What starts a layout code (Edit HUD's Copy and Paste), so one is found in a pasted message.
const CODE_PREFIX: &str = "FERRITE-HUD1:";

/// A layout as a code to share: the prefix, then its JSON in base64.
pub(super) fn layout_code(layout: &HudLayout) -> String {
    let json = serde_json::json!({
        "buttons": layout.buttons.iter().map(|b| serde_json::json!({
            "id": b.id, "x": b.x, "y": b.y, "size": b.size,
        })).collect::<Vec<_>>(),
        "stick": layout.stick,
        "esc": layout.esc,
        "esc_scale": layout.esc_scale,
    });
    format!("{CODE_PREFIX}{}", horizon_client::lan::base64(json.to_string().as_bytes()))
}

/// The layout in a code, wherever it sits in `text` (a message it was pasted with): `None`
/// when there is none, or it isn't a layout.
pub(super) fn parse_layout_code(text: &str, defaults: &HudLayout) -> Option<HudLayout> {
    let start = text.find(CODE_PREFIX)? + CODE_PREFIX.len();
    let code: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        .collect();
    let bytes = horizon_client::skins::base64_decode(&code)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("buttons")?.as_array()?;
    parse_layout(&value, defaults)
}

/// Extra Settings that change what the fingers do, set by the game before each touch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TouchPrefs {
    /// Auto Sprint: the stick pushed to its edge, forward, sprints.
    pub auto_sprint: bool,
    /// Button Lock: only Hit and Use turn the view as their finger slides.
    pub button_lock: bool,
    /// Movement: the D-pad instead of the floating stick.
    pub dpad: bool,
}

/// Which buttons a layout has: Ferrite's own or Bedrock Edition's (Extra Settings' Controls),
/// and with Bedrock's, whether the player moves with the D-pad (no Sprint button) or the stick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Style {
    pub bedrock: bool,
    pub dpad: bool,
}

impl Style {
    /// The Extra Settings in use.
    pub(super) fn now() -> Self {
        Self {
            bedrock: horizon_client::ios_extras::bedrock(),
            dpad: horizon_client::ios_extras::dpad(),
        }
    }
}

/// A button over the chat screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChatKey {
    /// Completes the command or name being typed.
    Tab,
    /// The clipboard's text into the line.
    Paste,
    /// Sends the line.
    Enter,
}

/// A button: its rectangle in window pixels, what it does and what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pad {
    pub rect: [f32; 4],
    pub key: Key,
    pub label: &'static str,
    /// The action's name (`ACTIONS`).
    pub id: &'static str,
}

/// Where everything sits for a window of `size` pixels whose GUI is drawn at `gui_scale`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layout {
    pub keys: Vec<Pad>,
    /// The move stick's area: a finger landing here that hits no button starts the stick.
    pub stick_zone: [f32; 4],
    pub stick_radius: f32,
    /// The slop a finger may move and still be a tap.
    pub slop: f32,
    /// Finger travel per scrolled line in a screen.
    pub line: f32,
    /// The Esc button, top centre: shown in the world and in every screen.
    pub escape: [f32; 4],
    /// How opaque the buttons are.
    pub opacity: f32,
    /// Over the chat screen, top right.
    pub chat_keys: Vec<(ChatKey, &'static str, [f32; 4])>,
    /// Controls: Bedrock: its buttons, and what a finger does on the world and the hotbar.
    pub bedrock: bool,
    /// The hotbar, in window pixels: its slots are buttons with Controls: Bedrock.
    pub hotbar: [f32; 4],
}

impl Layout {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn new(size: [f32; 2], gui_scale: f32) -> Self {
        Self::new_in(size, gui_scale, [0.0; 4])
    }

    /// The default layout clear of the safe area's `insets` (left, top, right, bottom pixels),
    /// with Extra Settings' Safe Area on.
    pub(super) fn new_in(size: [f32; 2], gui_scale: f32, insets: [f32; 4]) -> Self {
        Self::new_styled(size, gui_scale, insets, Style::default())
    }

    /// The default layout of a `style`, clear of the safe area's `insets`.
    pub(super) fn new_styled(size: [f32; 2], gui_scale: f32, insets: [f32; 4], style: Style) -> Self {
        let [w, h] = size;
        let [inset_left, inset_top, inset_right, inset_bottom] = insets;
        let short = w.min(h);
        // A thumb-sized button: about 9 mm on a phone held sideways.
        let u = short * 0.15;
        let gap = u * 0.2;
        // Clear of the rounded corners, the camera housing and the home indicator.
        let side = (w * 0.055).max(u * 0.5).max(inset_right + u * 0.12);
        let bottom = u * 0.35 + inset_bottom;
        let top = (u * 0.18).max(inset_top + u * 0.08);
        let col = |i: f32| w - side - u * (i + 1.0) - gap * i;
        let row = |i: f32| h - bottom - u * (i + 1.0) - gap * i;
        let small = u * 0.72;
        let top_col = |i: f32| w - side - small * (i + 1.0) - gap * i;
        // Over the ends of the hotbar (182 GUI pixels wide, centred), clear of the bars above it
        // (39 GUI pixels from the bottom): beside it they met the buttons on a small phone.
        let hotbar_half = 91.0 * gui_scale;
        // The GUI is centred in the safe area (hud::SAFE_INSETS).
        let gui_centre = inset_left + (w - inset_left - inset_right) / 2.0;
        let hot_y = h - inset_bottom - 39.0 * gui_scale - gap - small;
        let key = |x: f32, y: f32, s: f32, key: Key, label: &'static str| Pad {
            rect: [x, y, s, s],
            key,
            label,
            id: ACTIONS
                .iter()
                .find(|a| a.key == key)
                .map_or("", |a| a.id),
        };
        let ferrite = vec![
            key(col(0.0), row(0.0), u, Key::Pad(Button::South), "Jump"),
            key(col(1.0), row(0.0), u, Key::Pad(Button::RightStick), "Sneak"),
            key(col(0.0), row(1.0), u, Key::Trigger(0), "Use"),
            key(col(1.0), row(1.0), u, Key::Trigger(1), "Hit"),
            key(top_col(0.0), top, small, Key::Pad(Button::North), "Inv"),
            key(top_col(1.0), top, small, Key::Pad(Button::DPadRight), "Chat"),
            key(top_col(2.0), top, small, Key::Pad(Button::East), "Drop"),
            key(top_col(3.0), top, small, Key::Pad(Button::DPadUp), "Cam"),
            key(
                gui_centre - hotbar_half,
                hot_y,
                small,
                Key::Pad(Button::LeftBumper),
                "<",
            ),
            key(
                gui_centre + hotbar_half - small,
                hot_y,
                small,
                Key::Pad(Button::RightBumper),
                ">",
            ),
        ];
        let esc_y = u * 0.12 + inset_top;
        // The hotbar: 182 by 22 GUI pixels, centred at the GUI's bottom.
        let hotbar = [
            gui_centre - hotbar_half,
            h - inset_bottom - 22.0 * gui_scale,
            hotbar_half * 2.0,
            22.0 * gui_scale,
        ];
        let (keys, escape) = if style.bedrock {
            // Bedrock Edition's places: Jump over Sneak at the right edge, a little above the
            // middle; Chat beside the menu button at the top centre; the inventory ("...") at
            // the hotbar's right end, a slot's size; the stick's Sprint left of Jump and Sneak.
            let mid = h * 0.47;
            let right = w - side - u;
            let (menu_w, top_h) = (u * 0.8, u * 0.5);
            let left = gui_centre - (top_h + gap + menu_w) / 2.0;
            let mut keys = vec![
                key(right, mid - gap / 2.0 - u, u, Key::Pad(Button::South), "Jump"),
                key(right, mid + gap / 2.0, u, Key::Sneak, "Sneak"),
                key(left, esc_y, top_h, Key::Pad(Button::DPadRight), "Chat"),
                key(
                    hotbar[0] + hotbar[2] + gui_scale,
                    hotbar[1],
                    hotbar[3],
                    Key::Pad(Button::North),
                    "...",
                ),
            ];
            if !style.dpad {
                keys.push(key(
                    right - gap - small,
                    mid - small / 2.0,
                    small,
                    Key::Pad(Button::LeftStick),
                    "Sprint",
                ));
            }
            (keys, [left + top_h + gap, esc_y, menu_w, top_h])
        } else {
            (ferrite, [w / 2.0 - u * 0.4, esc_y, u * 0.8, u * 0.5])
        };
        let (cw, ch) = (u * 0.95, u * 0.5);
        let chat_keys = [(ChatKey::Tab, "Tab"), (ChatKey::Paste, "Paste"), (ChatKey::Enter, "Enter")]
            .iter()
            .enumerate()
            .map(|(i, &(k, label))| {
                let x = w - side - (3 - i) as f32 * (cw + gap) + gap;
                (k, label, [x, esc_y, cw, ch])
            })
            .collect();
        Self {
            keys,
            stick_zone: [inset_left, h * 0.28, w * 0.40 - inset_left, h * 0.72 - inset_bottom],
            stick_radius: u * 0.8,
            slop: u * 0.14,
            line: u * 0.35,
            escape,
            opacity: 1.0,
            chat_keys,
            bedrock: style.bedrock,
            hotbar,
        }
    }
    /// The layout with the player's own (Edit HUD) in place of the defaults.
    pub(super) fn with(
        size: [f32; 2],
        gui_scale: f32,
        insets: [f32; 4],
        style: Style,
        custom: Option<&HudLayout>,
    ) -> Self {
        let mut layout = Self::new_styled(size, gui_scale, insets, style);
        if let Some(custom) = custom {
            layout.stick_zone = custom.stick_rect(size);
            layout.escape = custom.esc_rect(size);
            layout.opacity = custom.opacity;
            layout.keys = custom
                .buttons
                .iter()
                .filter_map(|p| {
                    let a = find_action(&p.id)?;
                    Some(Pad {
                        rect: p.rect(size),
                        key: a.key,
                        label: a.label,
                        id: a.id,
                    })
                })
                .collect();
        }
        layout
    }

    /// The whole layout as Edit HUD keeps it.
    pub(super) fn hud(&self, size: [f32; 2]) -> HudLayout {
        let [w, h] = size;
        let [x, y, sw, sh] = self.stick_zone;
        let [ex, ey, ew, eh] = self.escape;
        HudLayout {
            buttons: self.placed(size),
            stick: [x / w, y / h, sw / w, sh / h],
            esc: [(ex + ew / 2.0) / w, (ey + eh / 2.0) / h],
            esc_scale: ew / (w.min(h) * 0.15 * 0.8),
            opacity: self.opacity,
        }
    }

    /// The buttons as Edit HUD keeps them.
    pub(super) fn placed(&self, [w, h]: [f32; 2]) -> Vec<Placed> {
        let short = w.min(h);
        self.keys
            .iter()
            .map(|k| Placed {
                id: k.id.to_owned(),
                x: (k.rect[0] + k.rect[2] / 2.0) / w,
                y: (k.rect[1] + k.rect[3] / 2.0) / h,
                size: k.rect[2] / short,
            })
            .collect()
    }

    fn key_at(&self, at: [f32; 2]) -> Option<usize> {
        self.keys.iter().position(|k| inside(k.rect, at))
    }

    /// Controls: Bedrock: the hotbar slot under `at`.
    fn hotbar_slot(&self, at: [f32; 2]) -> Option<usize> {
        if !self.bedrock || !inside(self.hotbar, at) {
            return None;
        }
        let [x, _, w, _] = self.hotbar;
        Some((((at[0] - x) / (w / 9.0)).floor().max(0.0) as usize).min(8))
    }

    /// The D-pad (Extra Settings' Movement): its centre and its cells' side. It sits in the move
    /// stick's area's lower left corner (Edit HUD moves it with the area), or in the area's
    /// middle where the area is too small for it.
    pub(super) fn dpad(&self) -> ([f32; 2], f32) {
        let cell = self.stick_radius / 0.8 * 0.85;
        let [x, y, w, h] = self.stick_zone;
        let margin = cell * 0.5;
        let cx = (x + margin + cell * 1.5).min(x + w / 2.0);
        let cy = (y + h - margin - cell * 1.5).max(y + h / 2.0);
        ([cx, cy], cell)
    }

    /// The D-pad's cell under `at` as (column, row), each -1 to 1 (row -1 is the top: forward).
    /// Off the grid: `None`, or with `clamped` the nearest cell (a finger slid off keeps going).
    fn dpad_cell(&self, [px, py]: [f32; 2], clamped: bool) -> Option<(i8, i8)> {
        let ([cx, cy], cell) = self.dpad();
        let col = ((px - cx) / cell + 1.5).floor();
        let row = ((py - cy) / cell + 1.5).floor();
        let on = (0.0..3.0).contains(&col) && (0.0..3.0).contains(&row);
        (on || clamped).then(|| (col.clamp(0.0, 2.0) as i8 - 1, row.clamp(0.0, 2.0) as i8 - 1))
    }
}

/// A D-pad cell's direction on the move stick (up is forward): forward, back, left, right and
/// Bedrock's four diagonals (which show beside the arrow held); nothing for the centre.
fn dpad_direction((col, row): (i8, i8)) -> [f32; 2] {
    const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match (col, row) {
        (0, -1) => [0.0, 1.0],
        (0, 1) => [0.0, -1.0],
        (-1, 0) => [-1.0, 0.0],
        (1, 0) => [1.0, 0.0],
        (-1, -1) => [-D, D],
        (1, -1) => [D, D],
        (-1, 1) => [-D, -D],
        (1, 1) => [D, -D],
        _ => [0.0, 0.0],
    }
}

/// Whether a D-pad cell is one of the four arrows, where a finger starts it (the diagonals
/// show only while an arrow beside them is held, as on Bedrock).
fn dpad_arrow((col, row): (i8, i8)) -> bool {
    (col == 0) != (row == 0)
}

/// Controls: Bedrock: the unit ray from the camera through window point `at` of a `size`
/// window, for a view turned `yaw` and `pitch` degrees with a vertical field of view of `fov`
/// degrees (`GameRenderer.getProjectionMatrix`'s).
fn screen_ray([px, py]: [f64; 2], [w, h]: [f64; 2], yaw: f64, pitch: f64, fov: f64) -> [f64; 3] {
    let f = super::view_vector(yaw as f32, pitch as f32);
    // Facing south (+z), the right hand points west (-x).
    let y = yaw.to_radians();
    let r = [-y.cos(), 0.0, -y.sin()];
    let u = [
        r[1] * f[2] - r[2] * f[1],
        r[2] * f[0] - r[0] * f[2],
        r[0] * f[1] - r[1] * f[0],
    ];
    let tan_y = (fov.to_radians() / 2.0).tan();
    let tan_x = tan_y * w / h.max(1.0);
    let nx = px / w.max(1.0) * 2.0 - 1.0;
    let ny = 1.0 - py / h.max(1.0) * 2.0;
    let d: [f64; 3] = std::array::from_fn(|i| f[i] + r[i] * nx * tan_x + u[i] * ny * tan_y);
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
    d.map(|v| v / length)
}

/// Gyro Aim: a turn of the phone (`rate`, radians a second about its own x, y and z axes, for
/// `dt` seconds) as grabbed-mouse motion, for the window's `orientation`
/// (`UIInterfaceOrientation`; 3 has the phone's top to the left, 4 to the right). Turning the
/// phone right turns the view right; tilting its top edge toward you looks up, as through a
/// camera.
fn gyro_look([x, y, _]: [f64; 3], orientation: Option<i64>, dt: f64, speed: f32) -> [f64; 2] {
    // Radians about the screen's up and right axes.
    let (up, right) = match orientation {
        Some(3) => (x, -y),
        Some(4) => (-x, y),
        Some(2) => (-y, -x),
        _ => (y, x),
    };
    let k = GYRO_COUNTS * f64::from(speed) * dt;
    // A positive turn about up goes left, about right tilts the top toward you.
    [-up * k, -right * k]
}

fn inside([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

/// What the game should do about a touch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Out {
    /// The pointer is here now (window pixels).
    Cursor([f64; 2]),
    /// A mouse button went down or up.
    Mouse(MouseButton, bool),
    /// Scroll by this many lines (positive moves the content down).
    Wheel(f32),
    /// Turn the view by this much grabbed-mouse motion.
    Look(f64, f64),
    /// The Esc button: what Escape does where the player is (`pad_back`).
    Escape,
    /// Keyboard keys go down (in order) or up (in reverse).
    Keys(&'static [&'static str], bool),
    /// Controls: Bedrock: a tap on the world here (window pixels): the game hits or uses.
    WorldTap([f64; 2]),
    /// Controls: Bedrock: a finger held still on the world here: the game holds an action.
    WorldHold([f64; 2]),
    /// Controls: Bedrock: that finger let go.
    WorldRelease,
}

impl Out {
    /// The event a mouse would have made; `None` for a turn of the view, which is no event.
    pub(super) fn window_event(self) -> Option<WindowEvent> {
        let device_id = DeviceId::dummy();
        Some(match self {
            Out::Cursor([x, y]) => WindowEvent::CursorMoved {
                device_id,
                position: winit::dpi::PhysicalPosition::new(x, y),
            },
            Out::Mouse(button, down) => WindowEvent::MouseInput {
                device_id,
                state: if down {
                    ElementState::Pressed
                } else {
                    ElementState::Released
                },
                button,
            },
            Out::Wheel(lines) => WindowEvent::MouseWheel {
                device_id,
                delta: MouseScrollDelta::LineDelta(0.0, lines),
                phase: TouchPhase::Moved,
            },
            Out::Look(..)
            | Out::Escape
            | Out::Keys(..)
            | Out::WorldTap(_)
            | Out::WorldHold(_)
            | Out::WorldRelease => return None,
        })
    }
}

/// A touch in the renderer's pixels. winit scales a touch by the view's content scale and the
/// window's size by the screen's (iOS): where the two differ, a tap landed away from the button
/// drawn under it. Elsewhere a touch is in the window's pixels already.
pub(super) fn touch_pixels(window: &Window, surface: [u32; 2], touch: &Touch) -> [f64; 2] {
    let at = [touch.location.x, touch.location.y];
    if !cfg!(target_os = "ios") {
        return at;
    }
    let outer = window.outer_size();
    let ratio = |s: u32, o: u32| if o == 0 || s == 0 { 1.0 } else { f64::from(s) / f64::from(o) };
    let (fx, fy) = (ratio(surface[0], outer.width), ratio(surface[1], outer.height));
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::info!(
            "Horizon iOS: touches scaled by {fx:.3} x {fy:.3} (view scale {}, window {}x{}, \
             frame {}x{}); the first at {:.0}, {:.0}",
            window.scale_factor(),
            outer.width,
            outer.height,
            surface[0],
            surface[1],
            at[0],
            at[1],
        );
    }
    [at[0] * fx, at[1] * fy]
}

/// The default layout for a window of `size` pixels, at the GUI scale the HUD draws it with.
pub(super) fn layout_for(size: [u32; 2]) -> Layout {
    custom_layout_for(size, [0.0; 4], None)
}

fn custom_layout_for(size: [u32; 2], insets: [f32; 4], custom: Option<&HudLayout>) -> Layout {
    let scale = HudBatch::new(size).scale;
    Layout::with([size[0] as f32, size[1] as f32], scale, insets, Style::now(), custom)
}

/// A fling slows by this factor every second (iOS's normal deceleration, 0.998 a millisecond).
const FLING_DECAY: f64 = 0.135;
/// A fling stops below this many lines a second, and starts only above `FLING_START`.
const FLING_STOP: f64 = 1.0;
const FLING_START: f64 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    /// A screen's pointer, before it is known to be a tap, a scroll or a drag.
    Pending,
    Scroll,
    Drag,
    /// A right button drag: a stack held still on a slot, then slid (one item a slot).
    RightDrag,
    /// A second finger in a screen: a right click when it lifts.
    Second,
    Stick,
    Look,
    Key(usize),
    /// On the Esc button: nothing more until it lifts.
    Escape,
    /// Virtual Mouse: a finger moving the cursor, or a tap that clicks where the cursor is.
    Pointer,
    /// Virtual Mouse: held still, then moved: the cursor drags with the left button down.
    PointerDrag,
    /// On the D-pad: moves the way of the cell under it.
    DPad,
    /// Controls: Bedrock, on the world: a tap, a hold (held still), or a turn of the view.
    World,
    /// Controls: Bedrock, on a hotbar slot: picks it; held, drops its stack.
    Hotbar(usize),
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    role: Role,
    start: [f64; 2],
    last: [f64; 2],
    began: Instant,
    /// It landed on an inventory slot while a stack was carried: it slides to split the stack
    /// over the slots it crosses, and never scrolls.
    on_slot: bool,
    /// A scroll's speed in lines a second (smoothed), and when it last moved.
    speed: f64,
    moved_at: Instant,
    /// Virtual Mouse: it moved past the slop (or helped scroll or right click), so it is no tap.
    travelled: bool,
    /// D-pad: forward was tapped twice, so this finger sprints while it goes forward.
    sprint: bool,
    /// Controls: Bedrock, on the world: where it last came to rest, and since when.
    still_at: [f64; 2],
    still_since: Instant,
    /// Controls: Bedrock: on the world, its hold began; on the hotbar, it dropped the stack or
    /// slid off (either way it does nothing more).
    holding: bool,
}

/// The fingers down and what they hold.
#[derive(Default)]
pub(super) struct Controls {
    fingers: Vec<Finger>,
    /// The fingers were last read in the world (true) or in a screen.
    world: bool,
    /// What the fingers hold now.
    held: PadState,
    /// Buttons that went down since the last poll: a tap shorter than a frame still counts.
    pulse: PadState,
    /// A finger has touched the glass in this run.
    pub(super) used: bool,
    /// iOS: the system keyboard was put away (its return key, or a tap off any text field)
    /// while a field keeps the focus, as the game's fields do.
    pub(super) keyboard_hidden: bool,
    /// A text field had the focus at the last `sync_ime`.
    pub(super) field_focused: bool,
    /// The screen is kept on (Extra Settings' Keep Screen On).
    awake: bool,
    /// The player's own layouts (Edit HUD), once `touch-controls.json` was read.
    hud: HudFile,
    /// The style whose layouts `hud` holds (Controls: Bedrock has its own file).
    loaded: Option<bool>,
    /// Edit HUD, while it is open.
    editor: Option<super::touch_editor::Editor>,
    /// Set by the game before a finger lands: it lands on an inventory slot with a stack carried.
    pub(super) slot_under_next: bool,
    /// A list still gliding after the finger let go: lines a second, and the last frame.
    fling: Option<(f64, Instant)>,
    /// A controller, a keyboard or a mouse drove the game last: the touch HUD steps aside until
    /// a finger touches the glass again (ios_input.rs).
    pub(super) hardware: bool,
    /// A hardware keyboard or a mouse is connected: the touch HUD stays hidden, touches or not,
    /// until it is unplugged (ios_input.rs).
    pub(super) keyboard_mouse: bool,
    /// The hardware keyboard's keys and the mouse's buttons the game last heard as held.
    pub(super) hardware_keys: Vec<&'static str>,
    pub(super) hardware_mouse: [bool; 3],
    /// Extra Settings' Virtual Mouse, set by the game before each touch: the window's size while
    /// a finger in a screen moves a cursor instead of clicking where it lands.
    pub(super) virtual_mouse: Option<[f64; 2]>,
    /// Where that cursor is (window pixels); none in the world, so each screen starts it centred.
    pub(super) cursor: Option<[f64; 2]>,
    /// Extra Settings that change what the fingers do, set by the game before each touch.
    pub(super) prefs: TouchPrefs,
    /// D-pad: when a finger last let go of forward, for the double tap that sprints.
    forward_lifted: Option<Instant>,
    /// Gyro Aim: the gyroscope runs, and the frame it was last read.
    gyro_on: bool,
    gyro_at: Option<Instant>,
    /// Controls: Bedrock: the world finger's point (window pixels), for aiming, and when it was
    /// let go: its tap acts on the next tick, so the point aims a moment longer.
    aim: Option<([f64; 2], Option<Instant>)>,
    /// Controls: Bedrock: the trigger a world finger holds down (0 use, 1 attack), as the game
    /// chose when its hold began.
    pub(super) world_trigger: Option<usize>,
    /// Controls: Bedrock's Sneak: locked on by a double tap; its last tap; whether the sneak key
    /// is down.
    sneak_lock: bool,
    sneak_tapped: Option<Instant>,
    sneak_down: bool,
}

impl Controls {
    /// Whether touches are read at all: always on iOS; `HORIZON_TOUCH=1` elsewhere (a
    /// touchscreen laptop's fingers already arrive as a mouse).
    pub(super) fn enabled() -> bool {
        cfg!(target_os = "ios") || std::env::var_os("HORIZON_TOUCH").is_some_and(|v| v == "1")
    }

    /// Reads `touch-controls.json` once, against the default layout for `size`.
    fn load(&mut self, size: [u32; 2]) {
        let bedrock = horizon_client::ios_extras::bedrock();
        if self.loaded != Some(bedrock) {
            self.loaded = Some(bedrock);
            let defaults = layout_for(size).hud([size[0] as f32, size[1] as f32]);
            self.hud = load_layouts(&defaults, layout_file(bedrock));
        }
    }

    /// The virtual pad for this poll.
    pub(super) fn poll(&mut self) -> PadState {
        let mut state = self.held.merge(&std::mem::take(&mut self.pulse));
        // Controls: Bedrock: a finger held on the world.
        if let Some(t) = self.world_trigger {
            state.triggers[t] = 1.0;
        }
        // `merge` adds sticks: the pulse carries none.
        PadState {
            left: self.held.left,
            right: [0.0, 0.0],
            ..state
        }
    }

    /// The move stick's base and knob, in window pixels, while a finger holds it.
    pub(super) fn stick(&self) -> Option<([f64; 2], [f64; 2])> {
        self.fingers
            .iter()
            .find(|f| f.role == Role::Stick)
            .map(|f| (f.start, f.last))
    }

    /// Whether a finger is on the Esc button.
    pub(super) fn escape_held(&self) -> bool {
        self.fingers.iter().any(|f| f.role == Role::Escape)
    }

    /// Whether the button at `index` of the layout is held.
    pub(super) fn key_held(&self, index: usize) -> bool {
        self.fingers.iter().any(|f| f.role == Role::Key(index))
    }

    /// Lets go of everything: the mode changed under the fingers (a screen opened or closed).
    fn release(&mut self, layout: &Layout, out: &mut Vec<Out>) {
        for f in self.fingers.drain(..) {
            match f.role {
                Role::Drag | Role::PointerDrag => out.push(Out::Mouse(MouseButton::Left, false)),
                Role::RightDrag => out.push(Out::Mouse(MouseButton::Right, false)),
                Role::Key(i) => {
                    if let Some(Key::Keys(keys)) = layout.keys.get(i).map(|k| k.key) {
                        out.push(Out::Keys(keys, false));
                    }
                }
                Role::World if f.holding => out.push(Out::WorldRelease),
                _ => {}
            }
        }
        // A locked Sneak comes back down in the world (`sync_sneak`).
        if self.sneak_down {
            self.sneak_down = false;
            out.push(Out::Keys(SNEAK_KEY, false));
        }
        self.held = PadState::default();
        self.world_trigger = None;
        self.aim = None;
        self.fling = None;
    }

    /// Each frame: a list let go mid-swipe keeps gliding and slows down, as lists do on a phone.
    pub(super) fn fling_frame(&mut self, now: Instant) -> Vec<Out> {
        let Some((speed, last)) = self.fling else {
            return Vec::new();
        };
        let dt = now.saturating_duration_since(last).as_secs_f64().min(0.1);
        let speed = speed * FLING_DECAY.powf(dt);
        if speed.abs() < FLING_STOP || self.world {
            self.fling = None;
            return Vec::new();
        }
        self.fling = Some((speed, now));
        vec![Out::Wheel((speed * dt) as f32)]
    }

    /// One touch event. `world` is whether the game holds the pointer (the player is in the
    /// world with no screen open).
    pub(super) fn touch(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: [f64; 2],
        now: Instant,
        world: bool,
        layout: &Layout,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        self.used = true;
        if world != self.world {
            self.release(layout, &mut out);
            self.world = world;
        }
        let known = self.fingers.iter().position(|f| f.id == id);
        let slot_under = std::mem::take(&mut self.slot_under_next);
        match (phase, known) {
            (TouchPhase::Started, _) => {
                // A finger on the glass stops a gliding list, as on a phone, and brings the
                // touch HUD back after a controller, keyboard or mouse.
                self.fling = None;
                self.hardware = false;
                // A finger the system never ended.
                if let Some(i) = known {
                    self.lift(i, at, false, now, layout, &mut out);
                }
                // With a keyboard or mouse the buttons are hidden, so a finger only looks.
                let buttons = !self.keyboard_mouse;
                let role = if buttons && inside(layout.escape, [at[0] as f32, at[1] as f32]) {
                    out.push(Out::Escape);
                    Role::Escape
                } else if world && !buttons {
                    Role::Look
                } else if world {
                    self.world_role(at, layout)
                } else if let Some(screen) = self.virtual_mouse.filter(|_| !self.pointing()) {
                    // Virtual Mouse: the finger moves the cursor from where it is.
                    let [x, y] = self.cursor.unwrap_or([screen[0] / 2.0, screen[1] / 2.0]);
                    let cursor = self.clamp([x, y]);
                    self.cursor = Some(cursor);
                    out.push(Out::Cursor(cursor));
                    Role::Pointer
                } else if self.fingers.is_empty() {
                    out.push(Out::Cursor(at));
                    Role::Pending
                } else {
                    Role::Second
                };
                // D-pad: forward tapped again soon after it was let go sprints.
                let cell = layout.dpad_cell([at[0] as f32, at[1] as f32], true);
                let sprint = role == Role::DPad
                    && dpad_direction(cell.unwrap_or((0, 0)))[1] > 0.0
                    && self
                        .forward_lifted
                        .take()
                        .is_some_and(|t| now.saturating_duration_since(t) <= DOUBLE_TAP);
                self.fingers.push(Finger {
                    id,
                    role,
                    start: at,
                    last: at,
                    began: now,
                    on_slot: role == Role::Pending && slot_under,
                    speed: 0.0,
                    moved_at: now,
                    travelled: false,
                    sprint,
                    still_at: at,
                    still_since: now,
                    holding: false,
                });
                match role {
                    Role::Key(i) => match layout.keys[i].key {
                        Key::Keys(keys) => out.push(Out::Keys(keys, true)),
                        Key::Sneak => self.sneak_press(now),
                        key => self.press(key),
                    },
                    Role::World => self.aim = Some((at, None)),
                    // Bedrock picks the slot as the finger lands.
                    Role::Hotbar(slot) => {
                        out.push(Out::Keys(HOTBAR_KEYS[slot], true));
                        out.push(Out::Keys(HOTBAR_KEYS[slot], false));
                    }
                    _ => {}
                }
            }
            (TouchPhase::Moved, Some(i)) => self.moved(i, at, now, layout, &mut out),
            (TouchPhase::Ended, Some(i)) => self.lift(i, at, true, now, layout, &mut out),
            (TouchPhase::Cancelled, Some(i)) => self.lift(i, at, false, now, layout, &mut out),
            _ => {}
        }
        self.hold(layout);
        self.sync_sneak(world, layout, &mut out);
        out
    }

    /// A finger moves the Virtual Mouse's cursor.
    fn pointing(&self) -> bool {
        self.fingers
            .iter()
            .any(|f| matches!(f.role, Role::Pointer | Role::PointerDrag))
    }

    /// A point kept on the window, while the Virtual Mouse knows its size.
    fn clamp(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        match self.virtual_mouse {
            Some([w, h]) => [
                x.clamp(0.0, (w - 1.0).max(0.0)),
                y.clamp(0.0, (h - 1.0).max(0.0)),
            ],
            None => [x, y],
        }
    }

    fn world_role(&self, at: [f64; 2], layout: &Layout) -> Role {
        let p = [at[0] as f32, at[1] as f32];
        if let Some(i) = layout.key_at(p) {
            return Role::Key(i);
        }
        if let Some(slot) = layout.hotbar_slot(p) {
            return Role::Hotbar(slot);
        }
        // With Controls: Bedrock the world is tapped and held as well as turned.
        let open = if layout.bedrock { Role::World } else { Role::Look };
        // The D-pad takes the stick's place, started on an arrow; the rest of its area turns
        // the view.
        if self.prefs.dpad {
            let free = !self.fingers.iter().any(|f| f.role == Role::DPad);
            if free && layout.dpad_cell(p, false).is_some_and(dpad_arrow) {
                return Role::DPad;
            }
            return open;
        }
        let stick_free = !self.fingers.iter().any(|f| f.role == Role::Stick);
        if stick_free && inside(layout.stick_zone, p) {
            return Role::Stick;
        }
        open
    }

    fn press(&mut self, key: Key) {
        match key {
            Key::Pad(button) => self.pulse.set(button, true),
            Key::Trigger(i) => self.pulse.triggers[i] = 1.0,
            Key::Keys(_) | Key::Sneak => {}
        }
    }

    /// Presses trigger `t` (0 use, 1 attack) for one poll: a tap.
    pub(super) fn pulse_trigger(&mut self, t: usize) {
        self.pulse.triggers[t] = 1.0;
    }

    /// Controls: Bedrock: where the finger aims (window pixels): a world finger down, or one
    /// let go within `AIM_LINGER`, for its tap's tick.
    pub(super) fn aim_point(&self, now: Instant) -> Option<[f64; 2]> {
        let (at, lifted) = self.aim?;
        lifted
            .is_none_or(|t| now.saturating_duration_since(t) <= AIM_LINGER)
            .then_some(at)
    }

    /// Bedrock's Sneak pressed: a second tap soon after the first locks it on, or off.
    fn sneak_press(&mut self, now: Instant) {
        let again = self
            .sneak_tapped
            .take()
            .is_some_and(|t| now.saturating_duration_since(t) <= DOUBLE_TAP);
        if again {
            self.sneak_lock = !self.sneak_lock;
        } else {
            self.sneak_tapped = Some(now);
        }
    }

    /// Whether Bedrock's Sneak is locked on.
    pub(super) fn sneak_locked(&self) -> bool {
        self.sneak_lock
    }

    /// The sneak key is down while Bedrock's Sneak is held or locked, in the world.
    fn sync_sneak(&mut self, world: bool, layout: &Layout, out: &mut Vec<Out>) {
        let pressed = self.fingers.iter().any(|f| match f.role {
            Role::Key(i) => layout.keys.get(i).is_some_and(|k| k.key == Key::Sneak),
            _ => false,
        });
        let want = world && (pressed || self.sneak_lock);
        if want != self.sneak_down {
            self.sneak_down = want;
            out.push(Out::Keys(SNEAK_KEY, want));
        }
    }

    /// A hotbar slot held toward dropping its stack (Controls: Bedrock): the slot and how far
    /// along the hold is, 0 to 1.
    pub(super) fn hotbar_hold(&self, now: Instant) -> Option<(usize, f32)> {
        self.fingers.iter().find_map(|f| match f.role {
            Role::Hotbar(slot) if !f.holding => {
                let t = now.saturating_duration_since(f.began).as_secs_f32();
                Some((slot, (t / DROP_HOLD.as_secs_f32()).clamp(0.0, 1.0)))
            }
            _ => None,
        })
    }

    /// Each frame in the world (Controls: Bedrock): a finger held still on the world starts
    /// its hold, a hotbar slot held long enough drops its stack, and a locked Sneak is down.
    pub(super) fn world_frame(&mut self, now: Instant, layout: &Layout) -> Vec<Out> {
        let mut out = Vec::new();
        for f in &mut self.fingers {
            match f.role {
                Role::World
                    if !f.holding && now.saturating_duration_since(f.still_since) >= WORLD_HOLD =>
                {
                    f.holding = true;
                    out.push(Out::WorldHold(f.last));
                }
                Role::Hotbar(_)
                    if !f.holding && now.saturating_duration_since(f.began) >= DROP_HOLD =>
                {
                    f.holding = true;
                    out.push(Out::Keys(DROP_STACK, true));
                    out.push(Out::Keys(DROP_STACK, false));
                }
                _ => {}
            }
        }
        self.sync_sneak(true, layout, &mut out);
        out
    }

    fn moved(&mut self, i: usize, at: [f64; 2], now: Instant, layout: &Layout, out: &mut Vec<Out>) {
        let f = self.fingers[i];
        let (dx, dy) = (at[0] - f.last[0], at[1] - f.last[1]);
        self.fingers[i].last = at;
        match f.role {
            Role::Pending => {
                let (tx, ty) = (at[0] - f.start[0], at[1] - f.start[1]);
                if tx.hypot(ty) <= f64::from(layout.slop) {
                    return;
                }
                let held = now.duration_since(f.began) >= HOLD;
                if f.on_slot {
                    // A carried stack slid over slots: vanilla's drag that spreads it, evenly
                    // with the left button, or one item a slot (the right) after holding still.
                    let button = if held {
                        self.fingers[i].role = Role::RightDrag;
                        MouseButton::Right
                    } else {
                        self.fingers[i].role = Role::Drag;
                        MouseButton::Left
                    };
                    out.push(Out::Cursor(f.start));
                    out.push(Out::Mouse(button, true));
                    out.push(Out::Cursor(at));
                } else if tx.abs() > ty.abs() || held {
                    self.fingers[i].role = Role::Drag;
                    out.push(Out::Cursor(f.start));
                    out.push(Out::Mouse(MouseButton::Left, true));
                    out.push(Out::Cursor(at));
                } else {
                    self.fingers[i].role = Role::Scroll;
                    out.push(Out::Wheel(ty as f32 / layout.line));
                }
            }
            Role::Scroll => {
                let lines = dy / f64::from(layout.line);
                // The speed for a fling: this move's, blended with the ones before.
                let dt = now.saturating_duration_since(f.moved_at).as_secs_f64();
                if dt > 0.0 {
                    let speed = lines / dt.max(0.008);
                    self.fingers[i].speed = f.speed * 0.4 + speed * 0.6;
                }
                self.fingers[i].moved_at = now;
                out.push(Out::Wheel(lines as f32));
            }
            Role::Drag | Role::RightDrag => out.push(Out::Cursor(at)),
            // Button Lock: a finger on a button other than Hit or Use holds still.
            Role::Key(k)
                if self.prefs.button_lock
                    && !layout
                        .keys
                        .get(k)
                        .is_some_and(|p| matches!(p.key, Key::Trigger(_))) => {}
            Role::Look | Role::Key(_) => {
                if dx != 0.0 || dy != 0.0 {
                    out.push(Out::Look(dx * LOOK_SCALE, dy * LOOK_SCALE));
                }
            }
            Role::Pointer | Role::PointerDrag => {
                // Two fingers scrolling move together: the cursor stays where it is.
                if self.fingers.iter().any(|f| f.role == Role::Scroll) {
                    self.fingers[i].travelled = true;
                    return;
                }
                let cursor = self.cursor.unwrap_or(f.start);
                let mut delta = [dx, dy];
                if !f.travelled {
                    let (tx, ty) = (at[0] - f.start[0], at[1] - f.start[1]);
                    if tx.hypot(ty) <= f64::from(layout.slop) {
                        return;
                    }
                    self.fingers[i].travelled = true;
                    delta = [tx, ty];
                    if now.duration_since(f.began) >= POINTER_HOLD {
                        self.fingers[i].role = Role::PointerDrag;
                        out.push(Out::Cursor(cursor));
                        out.push(Out::Mouse(MouseButton::Left, true));
                    }
                }
                let moved = self.clamp([
                    cursor[0] + delta[0] * POINTER_SPEED,
                    cursor[1] + delta[1] * POINTER_SPEED,
                ]);
                if moved != cursor {
                    self.cursor = Some(moved);
                    out.push(Out::Cursor(moved));
                }
            }
            // Virtual Mouse: a second finger slid up or down scrolls, as on a trackpad.
            Role::Second if self.virtual_mouse.is_some() => {
                let (tx, ty) = (at[0] - f.start[0], at[1] - f.start[1]);
                if tx.hypot(ty) <= f64::from(layout.slop) {
                    return;
                }
                self.fingers[i].role = Role::Scroll;
                self.fingers[i].moved_at = now;
                for other in &mut self.fingers {
                    if other.role == Role::Pointer {
                        other.travelled = true;
                    }
                }
                out.push(Out::Wheel(ty as f32 / layout.line));
            }
            // Controls: Bedrock: moving turns the view and is no tap; come to rest again, it
            // holds (`world_frame`). Its point aims.
            Role::World => {
                self.aim = Some((at, None));
                let [rx, ry] = [at[0] - f.still_at[0], at[1] - f.still_at[1]];
                if rx.hypot(ry) > f64::from(layout.slop) {
                    let [tx, ty] = if f.travelled { [dx, dy] } else { [rx, ry] };
                    let finger = &mut self.fingers[i];
                    finger.travelled = true;
                    finger.still_at = at;
                    finger.still_since = now;
                    out.push(Out::Look(tx * LOOK_SCALE, ty * LOOK_SCALE));
                } else if f.travelled && (dx != 0.0 || dy != 0.0) {
                    out.push(Out::Look(dx * LOOK_SCALE, dy * LOOK_SCALE));
                }
            }
            // Slid off the slot: no drop.
            Role::Hotbar(_) => {
                if (at[0] - f.start[0]).hypot(at[1] - f.start[1]) > f64::from(layout.slop) {
                    self.fingers[i].holding = true;
                }
            }
            Role::Stick | Role::DPad | Role::Second | Role::Escape => {}
        }
    }

    fn lift(
        &mut self,
        i: usize,
        at: [f64; 2],
        ended: bool,
        now: Instant,
        layout: &Layout,
        out: &mut Vec<Out>,
    ) {
        let f = self.fingers.remove(i);
        match f.role {
            Role::Pending if ended => {
                out.push(Out::Cursor(at));
                out.push(Out::Mouse(MouseButton::Left, true));
                out.push(Out::Mouse(MouseButton::Left, false));
            }
            Role::Drag => {
                out.push(Out::Cursor(at));
                out.push(Out::Mouse(MouseButton::Left, false));
            }
            Role::RightDrag => {
                out.push(Out::Cursor(at));
                out.push(Out::Mouse(MouseButton::Right, false));
            }
            // Virtual Mouse: a tap clicks where the cursor is, not where the finger landed.
            Role::Pointer if ended && !f.travelled => {
                if let Some(cursor) = self.cursor {
                    out.push(Out::Cursor(cursor));
                    out.push(Out::Mouse(MouseButton::Left, true));
                    out.push(Out::Mouse(MouseButton::Left, false));
                }
            }
            Role::PointerDrag => {
                if let Some(cursor) = self.cursor {
                    out.push(Out::Cursor(cursor));
                }
                out.push(Out::Mouse(MouseButton::Left, false));
            }
            // A swipe let go while still moving glides on; one that stopped first doesn't.
            Role::Scroll if ended => {
                let still = now.saturating_duration_since(f.moved_at) > Duration::from_millis(80);
                if !still && f.speed.abs() > FLING_START {
                    self.fling = Some((f.speed, now));
                }
            }
            // A right click where the first finger rests; that finger is no longer a tap.
            Role::Second if ended => {
                if let Some(first) = self.fingers.iter_mut().find(|f| f.role == Role::Pending) {
                    first.role = Role::Scroll;
                    out.push(Out::Cursor(first.last));
                    out.push(Out::Mouse(MouseButton::Right, true));
                    out.push(Out::Mouse(MouseButton::Right, false));
                } else if let Some(first) = self.fingers.iter_mut().find(|f| f.role == Role::Pointer)
                {
                    // Virtual Mouse: the right click is where the cursor is.
                    first.travelled = true;
                    if let Some(cursor) = self.cursor {
                        out.push(Out::Cursor(cursor));
                        out.push(Out::Mouse(MouseButton::Right, true));
                        out.push(Out::Mouse(MouseButton::Right, false));
                    }
                }
            }
            Role::Key(i) => {
                if let Some(Key::Keys(keys)) = layout.keys.get(i).map(|k| k.key) {
                    out.push(Out::Keys(keys, false));
                }
            }
            // D-pad: forward let go, for the double tap that sprints.
            Role::DPad if ended => {
                let cell = layout.dpad_cell([at[0] as f32, at[1] as f32], true);
                if dpad_direction(cell.unwrap_or((0, 0)))[1] > 0.0 {
                    self.forward_lifted = Some(now);
                }
            }
            // Controls: Bedrock: a hold ends; an unmoved finger let go before its hold was a
            // tap. Its point aims a moment longer, for the tap's tick.
            Role::World => {
                self.aim = Some((at, Some(now)));
                if f.holding {
                    out.push(Out::WorldRelease);
                } else if ended && !f.travelled {
                    out.push(Out::WorldTap(at));
                }
            }
            _ => {}
        }
    }

    /// The D-pad's cell a finger holds, for drawing it.
    pub(super) fn dpad_held(&self, layout: &Layout) -> Option<(i8, i8)> {
        let f = self.fingers.iter().find(|f| f.role == Role::DPad)?;
        layout.dpad_cell([f.last[0] as f32, f.last[1] as f32], true)
    }

    /// What the fingers hold, from scratch.
    fn hold(&mut self, layout: &Layout) {
        let mut held = PadState::default();
        for f in &self.fingers {
            match f.role {
                Role::Key(i) => match layout.keys.get(i).map(|k| k.key) {
                    Some(Key::Pad(button)) => held.set(button, true),
                    Some(Key::Trigger(t)) => held.triggers[t] = 1.0,
                    Some(Key::Keys(_) | Key::Sneak) | None => {}
                },
                Role::Stick => {
                    let r = f64::from(layout.stick_radius);
                    let x = ((f.last[0] - f.start[0]) / r) as f32;
                    // Up is positive on a pad, down on the glass.
                    let y = ((f.start[1] - f.last[1]) / r) as f32;
                    let length = x.hypot(y);
                    // Auto Sprint: at the stick's edge, mostly forward.
                    let auto =
                        self.prefs.auto_sprint && length >= AUTO_SPRINT_AT && y >= length * 0.7;
                    if length > SPRINT_AT || auto {
                        held.set(Button::LeftStick, true);
                    }
                    let shrink = if length > 1.0 { 1.0 / length } else { 1.0 };
                    held.left = [x * shrink, y * shrink];
                }
                Role::DPad => {
                    let cell = layout.dpad_cell([f.last[0] as f32, f.last[1] as f32], true);
                    let way = dpad_direction(cell.unwrap_or((0, 0)));
                    if f.sprint && way[1] > 0.0 {
                        held.set(Button::LeftStick, true);
                    }
                    held.left = way;
                }
                _ => {}
            }
        }
        self.held = held;
    }
}

impl Game<'_> {
    /// Whether the fingers play the world (the game holds the pointer) or work a screen.
    pub(super) fn touch_world(&self) -> bool {
        self.captured && self.title.is_none() && self.screen == Screen::Playing
    }

    fn touch_size(&self) -> Option<[u32; 2]> {
        let window = self.window.as_ref()?;
        Some(self.renderer.as_ref().map_or_else(
            || horizon_client::gfx::surface_size(window).into(),
            |r| [r.config.width, r.config.height],
        ))
    }

    /// iOS with Extra Settings' Safe Area on: the safe area's insets in the frame's pixels
    /// (left, top, right, bottom), from winit's safe area, in the view's scale, turned into the
    /// frame's. Zero otherwise.
    pub(super) fn safe_insets(&self) -> [f32; 4] {
        if !cfg!(target_os = "ios") || !horizon_client::ios_extras::safe_area() {
            return [0.0; 4];
        }
        let (Some(window), Some(size)) = (self.window.as_ref(), self.touch_size()) else {
            return [0.0; 4];
        };
        let (outer, inner) = (window.outer_size(), window.inner_size());
        let Ok(origin) = window.inner_position() else {
            return [0.0; 4];
        };
        if outer.width == 0 || outer.height == 0 {
            return [0.0; 4];
        }
        let fx = size[0] as f32 / outer.width as f32;
        let fy = size[1] as f32 / outer.height as f32;
        let (ox, oy) = (origin.x.max(0) as f32, origin.y.max(0) as f32);
        let left = (ox * fx).round();
        let top = (oy * fy).round();
        let right = ((outer.width as f32 - ox - inner.width as f32) * fx).max(0.0).round();
        let bottom = ((outer.height as f32 - oy - inner.height as f32) * fy).max(0.0).round();
        [left, top, right, bottom]
    }

    /// Extra Settings' Virtual Mouse, with no keyboard or mouse connected: the window's size
    /// (`size`, its pixels) for the cursor's bounds.
    fn virtual_mouse(&self, size: [u32; 2]) -> Option<[f64; 2]> {
        (horizon_client::ios_extras::virtual_mouse() && !self.touch.keyboard_mouse)
            .then(|| [f64::from(size[0]), f64::from(size[1])])
    }

    /// Where the GUI's pixels start in the frame's: the safe area's corner when that is on (the
    /// GUI is drawn in it, hud::SAFE_INSETS), raised with the chat while the keyboard is up.
    fn touch_origin(&self, size: [u32; 2]) -> [f32; 2] {
        let [inset_left, inset_top, _, _] = self.safe_insets();
        [inset_left, inset_top - self.chat_lift(size) * HudBatch::new(size).scale]
    }

    fn touch_layout(&self) -> Option<Layout> {
        Some(custom_layout_for(
            self.touch_size()?,
            self.safe_insets(),
            self.touch.hud.current(),
        ))
    }

    /// The default layout of this screen, clear of its safe area when that is on.
    fn default_hud(&self, size: [u32; 2]) -> HudLayout {
        custom_layout_for(size, self.safe_insets(), None).hud([size[0] as f32, size[1] as f32])
    }

    /// Edit HUD (the title's button in Quit Game's place on iOS).
    pub(super) fn open_touch_editor(&mut self) {
        let Some(size) = self.touch_size() else {
            return;
        };
        self.touch.load(size);
        let defaults = self.default_hud(size);
        let layouts = super::touch_editor::slots(&self.touch.hud.layouts, &defaults);
        self.touch.editor = Some(super::touch_editor::Editor::new(layouts, self.touch.hud.active));
    }

    /// A finger in Edit HUD.
    fn touch_editor_event(&mut self, touch: &Touch, at: [f64; 2], size: [u32; 2]) {
        let fsize = [size[0] as f32, size[1] as f32];
        let defaults = self.default_hud(size);
        let Some(editor) = &mut self.touch.editor else {
            return;
        };
        let at = [at[0] as f32, at[1] as f32];
        let done = editor.touch(touch.id, touch.phase, at, fsize, &defaults);
        // Copy and Paste: the clipboard is the system's.
        match editor.request.take() {
            Some(super::touch_editor::Request::Copy(code)) => {
                #[cfg(target_os = "ios")]
                horizon_threads::ios_pasteboard::set(&code);
                log::info!("Horizon: Edit HUD copied the layout {code}");
                editor.note = Some("Layout copied: paste the code anywhere to share it");
            }
            Some(super::touch_editor::Request::Paste) => {
                #[cfg(target_os = "ios")]
                let text = horizon_threads::ios_pasteboard::get();
                #[cfg(not(target_os = "ios"))]
                let text: Option<String> = None;
                editor.paste(text.and_then(|t| parse_layout_code(&t, &defaults)));
            }
            None => {}
        }
        if let Some((layouts, active)) = done {
            // A layout like the default is no layout: it follows the game's later changes.
            let layouts: Vec<Option<HudLayout>> = layouts
                .into_iter()
                .map(|l| (l != defaults).then_some(l))
                .collect();
            self.touch.hud = HudFile { active, layouts };
            let path = layout_file(horizon_client::ios_extras::bedrock());
            if self.touch.hud.layouts.iter().all(Option::is_none) && active == 0 {
                let _ = std::fs::remove_file(path);
            } else {
                save_layouts(&self.touch.hud, path);
            }
            self.touch.editor = None;
        }
    }

    /// Controls: Bedrock aims where the finger is (Bedrock's tap to interact) in worlds of the
    /// player's own: single player, one opened to LAN, one joined from the LAN list. On other
    /// servers it aims at the crosshair, as anti-cheat plugins expect a player to.
    pub(super) fn touch_aims(&self) -> bool {
        horizon_client::ios_extras::bedrock()
            && Controls::enabled()
            && !self.touch.hardware
            && !self.touch.keyboard_mouse
            && (self.integrated.is_some() || self.remote.as_ref().is_some_and(|r| r.lan))
    }

    /// The finger's ray (`touch_aims`): from the camera through where the finger is, or was a
    /// moment ago. None with no finger: between touches nothing is aimed at, as on Bedrock.
    pub(super) fn touch_ray(&self) -> Option<[f64; 3]> {
        let at = self.touch.aim_point(Instant::now())?;
        let size = self.touch_size()?;
        let (_, yaw, pitch, fov) = self.locator_camera?;
        Some(screen_ray(
            at,
            [f64::from(size[0]), f64::from(size[1])],
            f64::from(yaw),
            f64::from(pitch),
            f64::from(fov),
        ))
    }

    /// Whether the aim (the finger or the crosshair) is on a mob before any block
    /// (`GameRenderer.pick`: a nearer block hides it).
    fn touch_aimed_mob(&self) -> bool {
        let (Some((_, distance)), Some((eye, _))) = (self.mob_hit(), self.aim()) else {
            return false;
        };
        self.pick_unfiltered().is_none_or(|hit| {
            let d: f64 = (0..3).map(|i| (hit.point[i] - eye[i]).powi(2)).sum();
            distance < d.sqrt()
        })
    }

    /// Controls: Bedrock: a tap on the world hits the mob aimed at, or else uses: places a
    /// block, opens a door or a chest, throws, fishes.
    fn touch_world_tap(&mut self) {
        let trigger = if self.touch_aimed_mob() { 1 } else { 0 };
        self.touch.pulse_trigger(trigger);
    }

    /// Controls: Bedrock: a finger held still on the world uses the mob aimed at once (trade,
    /// ride, feed, tame); with an item used over time (food, a bow, a shield, a spyglass) uses
    /// it while held; else breaks the block aimed at while held.
    fn touch_world_hold(&mut self) {
        if self.touch_aimed_mob() {
            self.touch.pulse_trigger(0);
            return;
        }
        let used_over_time = self.held().is_some_and(|stack| self.use_duration(stack) > 0);
        let on_block = self.pick().is_some();
        self.touch.world_trigger = Some(if used_over_time || !on_block { 0 } else { 1 });
    }

    /// How far the block being broken is, 0 to 1 (Bedrock's ring).
    fn touch_break_progress(&self) -> Option<f32> {
        self.remote
            .as_ref()
            .and_then(|r| r.break_progress())
            .or_else(|| self.mining.as_ref().map(|m| m.progress))
    }

    /// Whether the chat screen is open (its buttons show).
    fn chat_open(&self) -> bool {
        self.title.is_none() && self.screen == Screen::Chat
    }

    /// iOS: how far up, in GUI pixels, the chat screen and its lines go so the keyboard doesn't
    /// cover what you type. 0 without the keyboard or the chat.
    pub(super) fn chat_lift(&self, size: [u32; 2]) -> f32 {
        if !self.chat_open() {
            return 0.0;
        }
        #[cfg(target_os = "ios")]
        let covered = horizon_threads::ios_keyboard::covered();
        #[cfg(not(target_os = "ios"))]
        let covered = 0.0f32;
        if covered <= 0.0 {
            return 0.0;
        }
        // The GUI ends at the safe area's bottom when that is on.
        let [_, _, _, inset_bottom] = self.safe_insets();
        let pixels = (covered * size[1] as f32 - inset_bottom).max(0.0);
        (pixels / HudBatch::new(size).scale).ceil()
    }

    /// A chat button: Tab, Paste or Enter.
    fn touch_chat_key(&mut self, key: ChatKey, event_loop: &dyn EventLoopCtl) {
        match key {
            ChatKey::Tab => self.replay_line("key tab tap", event_loop),
            ChatKey::Enter => self.keyboard_return(event_loop),
            ChatKey::Paste => {
                #[cfg(target_os = "ios")]
                if let Some(text) = horizon_threads::ios_pasteboard::get() {
                    self.ime_commit(&text.replace(['\r', '\n'], " "));
                }
            }
        }
    }

    /// A finger on the glass (`WindowEvent::Touch`).
    pub(super) fn touch_event(&mut self, event_loop: &dyn EventLoopCtl, id: WindowId, touch: Touch) {
        if !Controls::enabled() {
            return;
        }
        let Some(size) = self.touch_size() else {
            return;
        };
        self.touch.load(size);
        let Some(layout) = self.touch_layout() else {
            return;
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = self.renderer.as_ref().map_or_else(
            || horizon_client::gfx::surface_size(&window).into(),
            |r| [r.config.width, r.config.height],
        );
        let at = touch_pixels(&window, size, &touch);
        if self.touch.editor.is_some() {
            self.last_input = Instant::now();
            return self.touch_editor_event(&touch, at, size);
        }
        let world = self.touch_world();
        // The GUI is drawn in the safe area (hud::SAFE_INSETS) when that is on, and higher with
        // the chat while the keyboard is up (`chat_lift`): the pointer is in its pixels.
        let [inset_left, inset_top] = self.touch_origin(size);
        self.touch.virtual_mouse = self.virtual_mouse(size);
        self.touch.prefs = touch_prefs();
        // The chat screen's own buttons.
        if self.chat_open() && touch.phase == TouchPhase::Started {
            let p = [at[0] as f32, at[1] as f32];
            if let Some(&(key, _, _)) = layout.chat_keys.iter().find(|(_, _, r)| inside(*r, p)) {
                self.last_input = Instant::now();
                return self.touch_chat_key(key, event_loop);
            }
        }
        // The system keyboard covers half the screen and the game's fields keep the focus: a tap
        // on a text field brings it up, a tap anywhere else puts it away. Chat's line is the
        // screen's bottom 16 GUI pixels.
        if !world && touch.phase == TouchPhase::Started {
            let batch = HudBatch::new(size);
            // With the Virtual Mouse a tap clicks where the cursor is, not under the finger.
            let point = match (self.touch.virtual_mouse, self.touch.cursor) {
                (Some(_), Some(cursor)) => cursor,
                (Some([w, h]), None) => [w / 2.0, h / 2.0],
                (None, _) => at,
            };
            let gui = (
                (point[0] as f32 - inset_left) / batch.scale,
                (point[1] as f32 - inset_top) / batch.scale,
            );
            let chat_line = self.chat_open() && gui.1 >= batch.height - 16.0;
            self.touch.keyboard_hidden =
                !(chat_line || super::pad_menu::field_at(&self.pad_visible_targets(), gui));
            // A finger landing on a slot with a stack carried slides to split it.
            self.touch.slot_under_next =
                self.carried.is_some() && self.slot_at(&batch, gui.0, gui.1).is_some();
        }
        let outs = self
            .touch
            .touch(touch.id, touch.phase, at, Instant::now(), world, &layout);
        self.last_input = Instant::now();
        self.touch_outs(event_loop, id, outs, [inset_left, inset_top]);
    }

    /// iPad: a mouse or trackpad pointer moved over a menu with no button down (`points`, the
    /// window's, as `ios_gamecontroller::hover` gives them). The pointer moves as on a computer, so
    /// a carried stack follows it and slots light up under it. In the world the mouse turns the view.
    #[cfg(target_os = "ios")]
    pub(super) fn pointer_hover(&mut self, event_loop: &dyn EventLoopCtl, points: [f64; 2]) {
        if self.touch_world() {
            return;
        }
        let (Some(window), Some(size)) = (self.window.clone(), self.touch_size()) else {
            return;
        };
        // As winit gives a touch: the window's points in the view's pixels.
        let scale = window.scale_factor();
        let touch = Touch {
            device_id: DeviceId::dummy(),
            phase: TouchPhase::Moved,
            location: winit::dpi::PhysicalPosition::new(points[0] * scale, points[1] * scale),
            force: None,
            id: 0,
        };
        let at = touch_pixels(&window, size, &touch);
        let origin = self.touch_origin(size);
        self.touch_outs(event_loop, window.id(), vec![Out::Cursor(at)], origin);
    }

    /// Each frame: a list let go mid-swipe keeps gliding.
    pub(super) fn touch_frame(&mut self, event_loop: &dyn EventLoopCtl) {
        if !Controls::enabled() {
            return;
        }
        let Some(id) = self.window.as_ref().map(|w| w.id()) else {
            return;
        };
        // Virtual Mouse: the cursor starts in the middle of each screen, as a mouse's does when
        // a screen lets go of it.
        if self.touch_world() {
            self.touch.cursor = None;
        } else if self.touch.cursor.is_none()
            && !self.touch.hardware
            && let Some(size) = self.touch_size()
            && let Some([w, h]) = self.virtual_mouse(size)
        {
            let centre = [w / 2.0, h / 2.0];
            self.touch.cursor = Some(centre);
            let origin = self.touch_origin(size);
            self.touch_outs(event_loop, id, vec![Out::Cursor(centre)], origin);
        }
        self.gyro_frame();
        // Controls: Bedrock: fingers held still on the world or the hotbar, and a locked Sneak.
        if self.touch_world()
            && !self.touch.keyboard_mouse
            && let Some(layout) = self.touch_layout()
        {
            let outs = self.touch.world_frame(Instant::now(), &layout);
            if !outs.is_empty() {
                self.touch_outs(event_loop, id, outs, [0.0, 0.0]);
            }
        }
        let outs = self.touch.fling_frame(Instant::now());
        if outs.is_empty() {
            return;
        }
        self.touch_outs(event_loop, id, outs, [0.0, 0.0]);
    }

    /// Gyro Aim, each frame: the gyroscope runs while the player is in the world with it on, and
    /// the phone's turn since the last frame turns the view.
    fn gyro_frame(&mut self) {
        let speed = horizon_client::ios_extras::gyro_aim();
        let want = speed > 0.0 && self.touch_world() && self.pending_save.is_none();
        if want != self.touch.gyro_on {
            self.touch.gyro_on = want;
            self.touch.gyro_at = None;
            #[cfg(target_os = "ios")]
            match horizon_threads::ios_sensors::gyro(want) {
                Ok(()) if want => log::info!("Horizon iOS: Gyro Aim is reading the gyroscope"),
                Ok(()) => {}
                Err(e) => log::warn!("Horizon iOS: Gyro Aim can't run: {e}"),
            }
        }
        if !want {
            return;
        }
        let now = Instant::now();
        let dt = self
            .touch
            .gyro_at
            .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f64().min(0.1));
        self.touch.gyro_at = Some(now);
        #[cfg(target_os = "ios")]
        if let Some(rate) = horizon_threads::ios_sensors::rotation_rate() {
            let orientation = horizon_threads::ios_sensors::interface_orientation();
            let [x, y] = gyro_look(rate, orientation, dt, speed);
            if x != 0.0 || y != 0.0 {
                self.mouse.add_motion(x, y);
            }
        }
        #[cfg(not(target_os = "ios"))]
        let _ = dt;
    }

    /// Does what the fingers asked: pointer events (moved out of the safe area's `inset`), turns
    /// of the view, Esc and keys.
    fn touch_outs(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        id: WindowId,
        outs: Vec<Out>,
        [inset_left, inset_top]: [f32; 2],
    ) {
        let scroll = horizon_client::ios_extras::scroll_speed();
        for out in outs {
            let out = match out {
                Out::Cursor([x, y]) => {
                    Out::Cursor([x - f64::from(inset_left), y - f64::from(inset_top)])
                }
                // Extra Settings' Scroll Speed.
                Out::Wheel(lines) => Out::Wheel(lines * scroll),
                out => out,
            };
            match (out, out.window_event()) {
                (_, Some(event)) => {
                    self.handle_window_event(event_loop, id, event, input_trace::InputOrigin::User);
                }
                // MouseHandler.onMove with the pointer grabbed, as `device_event` does.
                (Out::Look(x, y), None) => {
                    if self.pending_save.is_none() && self.touch_world() {
                        let speed = f64::from(horizon_client::ios_extras::look_speed());
                        self.mouse.add_motion(x * speed, y * speed);
                    }
                }
                (Out::Escape, None) => {
                    if let Err(e) = self.pad_back() {
                        log::warn!("Horizon: Esc: {e}");
                    }
                }
                // The control socket's own key path: F3 combinations, F2's screenshot and the
                // rest behave as on a keyboard.
                (Out::Keys(keys, down), None) => {
                    let names: Vec<&str> = if down {
                        keys.to_vec()
                    } else {
                        keys.iter().rev().copied().collect()
                    };
                    for name in names {
                        if self.vc_touch(name, down) {
                            continue;
                        }
                        let action = if down { "down" } else { "up" };
                        self.replay_line(&format!("key {name} {action}"), event_loop);
                    }
                }
                (Out::WorldTap(_), None) => {
                    if self.pending_save.is_none() && self.touch_world() {
                        self.touch_world_tap();
                    }
                }
                (Out::WorldHold(_), None) => {
                    if self.pending_save.is_none() && self.touch_world() {
                        self.touch_world_hold();
                    }
                }
                (Out::WorldRelease, None) => self.touch.world_trigger = None,
                _ => {}
            }
        }
    }

    /// iOS: the system keyboard's return key, which types a line break the game's fields don't
    /// take: Enter, as the keyboard's would be (it sends a chat line, runs a command, confirms a
    /// sign or a screen), and the keyboard goes away. Over the title, with no world, the screens
    /// have their Done buttons: the keyboard goes away only.
    pub(super) fn keyboard_return(&mut self, event_loop: &dyn EventLoopCtl) {
        self.touch.keyboard_hidden = true;
        // The pack screen's search and link import run on Return, over the title too.
        if self.screen == Screen::Options
            && let Some(events) = self.ui.options.pack_return(&self.gui.atlas)
        {
            if let Err(e) = self.handle_option_events(events) {
                log::warn!("Horizon: the pack screen's Return: {e}");
            }
            self.sync_ime();
            return;
        }
        if self.title.is_none() && self.player.is_some() {
            self.replay_line("key enter tap", event_loop);
        }
        self.sync_ime();
    }

    /// iOS: the app stopped being the active one (the app switcher, a call, the lock screen) or
    /// is active again. The window's focus says so to the game: it pauses, which saves the
    /// world, and lets go of what was held.
    pub(super) fn app_active(&mut self, event_loop: &dyn EventLoopCtl, active: bool) {
        let Some(id) = self.window.as_ref().map(|w| w.id()) else {
            return;
        };
        if self.focused != active {
            self.handle_window_event(
                event_loop,
                id,
                WindowEvent::Focused(active),
                input_trace::InputOrigin::User,
            );
        }
        if !active {
            // Now, not after the half second a desktop window waits: the app may be off the
            // screen and stopped before then, and the pause is what saves the world.
            let now = Instant::now();
            self.focus_lost = Some(now.checked_sub(Duration::from_secs(1)).unwrap_or(now));
            self.pause_if_inactive();
            // Off the screen, paused and saved: an end now isn't a crash.
            #[cfg(target_os = "ios")]
            super::crash_watch::clear();
        }
    }

    /// Edit HUD over the title: the layout where it would be in the world, the tools and the Add
    /// list.
    fn draw_touch_editor(&self, batch: &mut HudBatch) {
        use super::touch_editor::{Sel, Tool};
        let Some(editor) = &self.touch.editor else {
            return;
        };
        let Some(size) = self.touch_size() else {
            return;
        };
        let fsize = [size[0] as f32, size[1] as f32];
        let layout = editor.current();
        let s = batch.scale;
        let atlas = &self.gui.atlas;
        let white = rgba(255, 255, 255, 230);
        let selected = rgba(90, 160, 255, 170);
        let opacity = layout.opacity * horizon_client::ios_extras::opacity();
        let fade = |a: u8| (f32::from(a) * opacity).round() as u8;
        let plate = |batch: &mut HudBatch, r: [f32; 4], fill: u32, label: &str| {
            let [x, y, w, h] = r.map(|v| v / s);
            batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(0, 0, 0, 120));
            batch.fill(atlas, x, y, w, h, fill);
            let tw = HudBatch::text_width(atlas, label);
            let fit = ((w - 4.0) / tw).min(1.0);
            if fit >= 1.0 {
                batch.text(atlas, label, x + (w - tw) / 2.0, y + (h - 8.0) / 2.0, white, true);
            } else {
                // Drawn at its size, then shrunk about its corner into the plate.
                let (lx, ly) = (x + (w - tw * fit) / 2.0, y + (h - 8.0 * fit) / 2.0);
                let start = batch.vertices.len();
                batch.text(atlas, label, 0.0, 0.0, white, true);
                for v in &mut batch.vertices[start..] {
                    v.pos = [lx + v.pos[0] * fit, ly + v.pos[1] * fit];
                }
            }
        };
        batch.fill(atlas, 0.0, 0.0, fsize[0] / s, fsize[1] / s, rgba(0, 0, 0, 150));
        let stick = layout.stick_rect(fsize);
        let [zx, zy, zw, zh] = stick.map(|v| v / s);
        let zone = if editor.selected == Some(Sel::Stick) {
            rgba(90, 160, 255, 60)
        } else {
            rgba(255, 255, 255, 18)
        };
        batch.fill(atlas, zx, zy, zw, zh, zone);
        let note = if horizon_client::ios_extras::dpad() {
            "D-pad area"
        } else {
            "Move stick area"
        };
        batch.text(atlas, note, zx + 6.0, zy + 6.0, rgba(255, 255, 255, 140), true);
        let esc_fill = if editor.selected == Some(Sel::Esc) {
            selected
        } else {
            rgba(0, 0, 0, fade(160))
        };
        plate(batch, layout.esc_rect(fsize), esc_fill, "Esc");
        for (i, b) in layout.buttons.iter().enumerate() {
            let label = find_action(&b.id).map_or("?", |a| a.label);
            let fill = if editor.selected == Some(Sel::Button(i)) {
                selected
            } else {
                rgba(255, 255, 255, fade(50))
            };
            plate(batch, b.rect(fsize), fill, label);
        }
        let bar = super::touch_editor::toolbar(fsize);
        if let (Some(top), Some(bottom)) = (
            bar.iter().map(|t| t.2[1]).reduce(f32::min),
            bar.iter().map(|t| t.2[1] + t.2[3]).reduce(f32::max),
        ) {
            let pad = 4.0;
            let (top, bottom) = (top / s - pad, bottom / s + pad + 12.0);
            batch.fill(atlas, 0.0, top, fsize[0] / s, bottom - top, rgba(0, 0, 0, 200));
        }
        for (tool, label, r) in bar {
            let usable = match tool {
                Tool::Remove => matches!(editor.selected, Some(Sel::Button(_))),
                Tool::Smaller | Tool::Bigger => editor.selected.is_some(),
                _ => true,
            };
            let fill = if tool == Tool::Done {
                rgba(60, 150, 70, 200)
            } else if !usable {
                rgba(40, 40, 40, 240)
            } else {
                rgba(70, 70, 70, 250)
            };
            let label = match tool {
                Tool::Layout => format!("Layout {}", editor.active + 1),
                _ => label.to_owned(),
            };
            plate(batch, r, fill, &label);
        }
        let hint = if let Some(note) = editor.note {
            note
        } else if editor.picking {
            "Tap a button to add it"
        } else {
            match editor.selected {
                Some(Sel::Button(_)) => "Drag to move it; Remove, Smaller and Bigger change it",
                Some(Sel::Stick) => "Drag to move the stick area; Smaller and Bigger resize it",
                Some(Sel::Esc) => "Drag to move the Esc button; Smaller and Bigger resize it",
                None => "Drag a button, the Esc button or the stick area to move it",
            }
        };
        let tw = HudBatch::text_width(atlas, hint);
        let hy = super::touch_editor::toolbar_bottom(fsize) / s + 4.0;
        batch.text(atlas, hint, (fsize[0] / s - tw) / 2.0, hy, white, true);
        if editor.picking {
            let (panel, tiles) = super::touch_editor::picker(fsize, &layout.buttons);
            let [px, py, pw, ph] = panel.map(|v| v / s);
            batch.fill(atlas, px - 1.0, py - 1.0, pw + 2.0, ph + 2.0, rgba(255, 255, 255, 90));
            batch.fill(atlas, px, py, pw, ph, rgba(20, 20, 20, 235));
            let title = "Add a button";
            let tw = HudBatch::text_width(atlas, title);
            batch.text(atlas, title, px + (pw - tw) / 2.0, py + 6.0, white, true);
            for (action, r) in tiles {
                plate(batch, r, rgba(70, 70, 70, 230), ACTIONS[action].name);
            }
        }
    }

    /// The buttons and the stick over the HUD, while the fingers play the world.
    pub(super) fn draw_touch_controls(&mut self, batch: &mut HudBatch) {
        if !Controls::enabled() {
            return;
        }
        // Extra Settings' Keep Screen On, followed each frame.
        let awake = horizon_client::ios_extras::keep_awake();
        if awake != self.touch.awake {
            self.touch.awake = awake;
            #[cfg(target_os = "ios")]
            horizon_threads::ios_display::keep_awake(awake);
        }
        let Some(size) = self.touch_size() else {
            return;
        };
        self.touch.load(size);
        let Some(layout) = self.touch_layout() else {
            return;
        };
        if self.touch.editor.is_some() {
            return self.draw_touch_editor(batch);
        }
        // A controller, keyboard or mouse plays: the buttons step aside until the next touch,
        // or for as long as a keyboard or mouse is connected.
        if self.touch.hardware || self.touch.keyboard_mouse {
            return;
        }
        let s = batch.scale;
        let atlas = &self.gui.atlas;
        let opacity = layout.opacity * horizon_client::ios_extras::opacity();
        let fade = |a: u8| (f32::from(a) * opacity).round() as u8;
        let idle = rgba(255, 255, 255, fade(34));
        let down = rgba(255, 255, 255, fade(96).max(40));
        let edge = rgba(0, 0, 0, fade(70));
        let ink = rgba(255, 255, 255, fade(200).max(60));
        {
            let [x, y, w, h] = layout.escape.map(|v| v / s);
            batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, edge);
            let plate = if self.touch.escape_held() {
                down
            } else {
                rgba(0, 0, 0, fade(90))
            };
            batch.fill(atlas, x, y, w, h, plate);
            let esc_ink = rgba(255, 255, 255, fade(220).max(60));
            if layout.bedrock && self.touch_world() {
                // Bedrock's menu button.
                draw_glyph(batch, atlas, [x, y, w, h], Glyph::Pause, esc_ink);
            } else {
                let tw = HudBatch::text_width(atlas, "Esc");
                batch.text(atlas, "Esc", x + (w - tw) / 2.0, y + (h - 8.0) / 2.0, esc_ink, true);
            }
        }
        if self.chat_open() {
            for &(_, label, r) in &layout.chat_keys {
                let [x, y, w, h] = r.map(|v| v / s);
                batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(0, 0, 0, 90));
                batch.fill(atlas, x, y, w, h, rgba(0, 0, 0, 150));
                let tw = HudBatch::text_width(atlas, label);
                let white = rgba(255, 255, 255, 230);
                batch.text(atlas, label, x + (w - tw) / 2.0, y + (h - 8.0) / 2.0, white, true);
            }
        }
        if !self.touch_world() {
            // Virtual Mouse: the cursor over the screen, where a tap clicks.
            if self.virtual_mouse(size).is_some()
                && let Some([x, y]) = self.touch.cursor
            {
                super::pad_menu::draw_arrow(batch, atlas, x as f32 / s, y as f32 / s);
            }
            return;
        }
        if self.ui.hide_gui {
            return;
        }
        // Bedrock's Jump and Sneak change with what the player does.
        let player = self.player.as_ref();
        let flying = player.is_some_and(|p| p.flying);
        let swimming = !flying && player.is_some_and(|p| p.fluids.was_touching_water);
        let riding = self.riding.is_some();
        for (i, key) in layout.keys.iter().enumerate() {
            let [x, y, w, h] = key.rect.map(|v| v / s);
            batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, edge);
            let locked = key.key == Key::Sneak && self.touch.sneak_locked();
            let colour = if self.touch.key_held(i) || locked { down } else { idle };
            batch.fill(atlas, x, y, w, h, colour);
            let glyph = layout
                .bedrock
                .then(|| bedrock_glyph(key.key, flying, swimming, riding))
                .flatten();
            if let Some(glyph) = glyph {
                draw_glyph(batch, atlas, [x, y, w, h], glyph, ink);
            } else {
                let tw = HudBatch::text_width(atlas, key.label);
                batch.text(atlas, key.label, x + (w - tw) / 2.0, y + (h - 8.0) / 2.0, ink, true);
            }
        }
        if layout.bedrock {
            let now = Instant::now();
            // A hotbar slot held toward dropping its stack fills from the bottom.
            if let Some((slot, t)) = self.touch.hotbar_hold(now).filter(|(_, t)| *t > 0.2) {
                let [hx, hy, hw, hh] = layout.hotbar.map(|v| v / s);
                let sw = hw / 9.0;
                let fill = (hh - 2.0) * t;
                let x = hx + sw * slot as f32 + 1.0;
                batch.fill(atlas, x, hy + hh - 1.0 - fill, sw - 2.0, fill, rgba(255, 255, 255, 80));
            }
            // Bedrock's ring of 24 marks around the finger (or the crosshair) while a block
            // breaks.
            if self.touch.world_trigger == Some(1)
                && let Some(progress) = self.touch_break_progress()
            {
                let centre = match self.touch.aim_point(now).filter(|_| self.touch_aims()) {
                    Some([px, py]) => [px as f32 / s, py as f32 / s],
                    None => [size[0] as f32 / s / 2.0, size[1] as f32 / s / 2.0],
                };
                draw_break_ring(batch, atlas, centre, progress, [edge, ink]);
            }
        }
        if horizon_client::ios_extras::dpad() {
            let held = self.touch.dpad_held(&layout);
            draw_dpad(batch, atlas, &layout, held, [idle, down, edge, ink]);
        }
        if let Some((base, knob)) = self.touch.stick() {
            let r = layout.stick_radius / s;
            let [bx, by] = base.map(|v| v as f32 / s);
            batch.fill(atlas, bx - r - 1.0, by - r - 1.0, r * 2.0 + 2.0, r * 2.0 + 2.0, edge);
            batch.fill(atlas, bx - r, by - r, r * 2.0, r * 2.0, idle);
            let (dx, dy) = (knob[0] as f32 / s - bx, knob[1] as f32 / s - by);
            let length = dx.hypot(dy).max(0.001);
            let reach = length.min(r) / length;
            let k = r * 0.45;
            batch.fill(
                atlas,
                bx + dx * reach - k,
                by + dy * reach - k,
                k * 2.0,
                k * 2.0,
                down,
            );
        }
    }
}

/// The Extra Settings the fingers follow.
fn touch_prefs() -> TouchPrefs {
    use horizon_client::ios_extras as extras;
    TouchPrefs {
        auto_sprint: extras::auto_sprint(),
        button_lock: extras::button_lock(),
        dpad: extras::dpad(),
    }
}

/// The D-pad: forward, back, left and right, and the diagonals beside the arrow held, as
/// Bedrock shows them (on a diagonal, those sharing an arrow with it). `held` is the cell a
/// finger is on; `[idle, down, edge, ink]` the colours the buttons use.
fn draw_dpad(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    layout: &Layout,
    held: Option<(i8, i8)>,
    [idle, down, edge, ink]: [u32; 4],
) {
    let s = batch.scale;
    let ([cx, cy], cell) = layout.dpad();
    let mut cells: Vec<(i8, i8)> = vec![(0, -1), (0, 1), (-1, 0), (1, 0)];
    if let Some((hc, hr)) = held.filter(|&c| c != (0, 0)) {
        for d in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let beside = (hc != 0 && d.0 == hc) || (hr != 0 && d.1 == hr);
            if beside {
                cells.push(d);
            }
        }
    }
    let cells = &cells;
    let side = cell / s;
    for &(col, row) in cells {
        let x = (cx + (f32::from(col) - 0.5) * cell) / s;
        let y = (cy + (f32::from(row) - 0.5) * cell) / s;
        let (x, y, w) = (x + 1.0, y + 1.0, side - 2.0);
        batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, w + 2.0, edge);
        let fill = if held == Some((col, row)) { down } else { idle };
        batch.fill(atlas, x, y, w, w, fill);
        // An arrowhead the way the cell moves, a third of the cell across.
        let (mx, my) = (x + w / 2.0, y + w / 2.0);
        let half = (w * 0.18).max(2.0);
        let rows = (half * 1.2).round().max(2.0) as i32;
        let point = match (col, row) {
            (0, 1) => 1,
            (-1, 0) => 2,
            (1, 0) => 3,
            (_, 1) => 1,
            _ => 0,
        };
        // The diagonals' arrowheads point forward or back, off centre toward their side.
        let mx = mx + f32::from(col) * f32::from(u8::from(row != 0)) * w * 0.12;
        for r in 0..rows {
            let t = (r + 1) as f32 / rows as f32;
            let span = (half * 2.0 * t).max(1.0);
            let step = r as f32 - rows as f32 / 2.0;
            match point {
                0 => batch.fill(atlas, mx - span / 2.0, my + step, span, 1.0, ink),
                1 => batch.fill(atlas, mx - span / 2.0, my - step - 1.0, span, 1.0, ink),
                2 => batch.fill(atlas, mx + step, my - span / 2.0, 1.0, span, ink),
                _ => batch.fill(atlas, mx - step - 1.0, my - span / 2.0, 1.0, span, ink),
            }
        }
    }
}

/// A picture on a Bedrock button (Controls: Bedrock), drawn with fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyph {
    Up,
    Down,
    /// Fly up and fly down: two arrowheads.
    UpUp,
    DownDown,
    /// Swim up and swim down: an arrowhead over or under a wave.
    UpWave,
    DownWave,
    /// Get off what the player rides.
    Dismount,
    /// Two arrowheads pointing right.
    Sprint,
    /// A speech bubble.
    Chat,
    /// Two bars.
    Pause,
    /// Three dots: the inventory.
    Dots,
}

/// Controls: Bedrock: the picture on a button, for what the player does (Jump becomes swim up
/// and fly up; Sneak swim down, fly down and dismount). None: the button shows its label.
fn bedrock_glyph(key: Key, flying: bool, swimming: bool, riding: bool) -> Option<Glyph> {
    Some(match key {
        Key::Pad(Button::South) if flying => Glyph::UpUp,
        Key::Pad(Button::South) if swimming => Glyph::UpWave,
        Key::Pad(Button::South) => Glyph::Up,
        Key::Sneak | Key::Pad(Button::RightStick) if riding => Glyph::Dismount,
        Key::Sneak | Key::Pad(Button::RightStick) if flying => Glyph::DownDown,
        Key::Sneak | Key::Pad(Button::RightStick) if swimming => Glyph::DownWave,
        Key::Sneak | Key::Pad(Button::RightStick) => Glyph::Down,
        Key::Pad(Button::LeftStick) => Glyph::Sprint,
        Key::Pad(Button::DPadRight) => Glyph::Chat,
        Key::Pad(Button::North) => Glyph::Dots,
        _ => return None,
    })
}

/// An arrowhead `half` GUI pixels from its tip to either corner, its tip at `(cx, tip)`,
/// pointing up or down.
fn arrowhead(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    cx: f32,
    tip: f32,
    half: f32,
    up: bool,
    ink: u32,
) {
    let rows = half.round().max(2.0) as i32;
    for r in 0..rows {
        let span = (half * 2.0 * (r + 1) as f32 / rows as f32).max(1.0);
        let y = if up { tip + r as f32 } else { tip - r as f32 - 1.0 };
        batch.fill(atlas, cx - span / 2.0, y, span, 1.0, ink);
    }
}

/// A wave across `(cx, y)`, `width` GUI pixels wide.
fn wave(batch: &mut HudBatch, atlas: &horizon_client::hud::HudAtlas, cx: f32, y: f32, width: f32, ink: u32) {
    let step = (width / 6.0).max(1.0);
    for i in 0..6 {
        let dy = if i % 2 == 0 { 0.0 } else { 1.0 };
        batch.fill(atlas, cx - width / 2.0 + step * i as f32, y + dy, step, 1.0, ink);
    }
}

/// `glyph` in the middle of button `[x, y, w, h]` (GUI pixels).
fn draw_glyph(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    [x, y, w, h]: [f32; 4],
    glyph: Glyph,
    ink: u32,
) {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let side = w.min(h);
    let half = (side * 0.2).max(2.0);
    match glyph {
        Glyph::Up => arrowhead(batch, atlas, cx, cy - half / 2.0, half, true, ink),
        Glyph::Down => arrowhead(batch, atlas, cx, cy + half / 2.0, half, false, ink),
        Glyph::UpUp => {
            arrowhead(batch, atlas, cx, cy - half, half, true, ink);
            arrowhead(batch, atlas, cx, cy + 1.0, half, true, ink);
        }
        Glyph::DownDown => {
            arrowhead(batch, atlas, cx, cy + half, half, false, ink);
            arrowhead(batch, atlas, cx, cy - 1.0, half, false, ink);
        }
        Glyph::UpWave => {
            arrowhead(batch, atlas, cx, cy - half, half, true, ink);
            wave(batch, atlas, cx, cy + half * 0.6, half * 2.4, ink);
        }
        Glyph::DownWave => {
            wave(batch, atlas, cx, cy - half * 0.9, half * 2.4, ink);
            arrowhead(batch, atlas, cx, cy + half, half, false, ink);
        }
        Glyph::Dismount => {
            arrowhead(batch, atlas, cx, cy + half * 0.4, half, false, ink);
            batch.fill(atlas, cx - half, cy + half * 0.8, half * 2.0, 1.0, ink);
        }
        Glyph::Sprint => {
            let rows = half.round().max(2.0) as i32;
            for offset in [-half * 0.6, half * 0.6] {
                let tip = cx + offset + half * 0.5;
                for r in 0..rows {
                    let span = (half * 2.0 * (r + 1) as f32 / rows as f32).max(1.0);
                    batch.fill(atlas, tip - r as f32 - 1.0, cy - span / 2.0, 1.0, span, ink);
                }
            }
        }
        Glyph::Chat => {
            let (bw, bh) = (half * 2.6, half * 1.7);
            let (bx, by) = (cx - bw / 2.0, cy - bh / 2.0 - 1.0);
            batch.fill(atlas, bx, by, bw, 1.0, ink);
            batch.fill(atlas, bx, by + bh - 1.0, bw, 1.0, ink);
            batch.fill(atlas, bx, by, 1.0, bh, ink);
            batch.fill(atlas, bx + bw - 1.0, by, 1.0, bh, ink);
            // Its tail, down and to the left.
            batch.fill(atlas, bx + bw * 0.25, by + bh, 2.0, 1.0, ink);
            batch.fill(atlas, bx + bw * 0.25, by + bh + 1.0, 1.0, 1.0, ink);
        }
        Glyph::Pause => {
            let (bw, bh) = ((half * 0.5).max(1.0), half * 1.8);
            batch.fill(atlas, cx - bw * 1.6, cy - bh / 2.0, bw, bh, ink);
            batch.fill(atlas, cx + bw * 0.6, cy - bh / 2.0, bw, bh, ink);
        }
        Glyph::Dots => {
            let d = (side * 0.1).max(1.0).round();
            for i in -1..=1 {
                batch.fill(atlas, cx + i as f32 * d * 2.0 - d / 2.0, cy - d / 2.0, d, d, ink);
            }
        }
    }
}

/// Bedrock's ring while a block breaks: 24 marks around `centre` (GUI pixels), lit clockwise
/// from the top as far as `progress` (0 to 1).
fn draw_break_ring(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    [cx, cy]: [f32; 2],
    progress: f32,
    [dim, lit]: [u32; 2],
) {
    const MARKS: usize = 24;
    const RADIUS: f32 = 14.0;
    let on = (progress.clamp(0.0, 1.0) * MARKS as f32).ceil() as usize;
    for i in 0..MARKS {
        let a = i as f32 / MARKS as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let (x, y) = (cx + RADIUS * a.cos(), cy + RADIUS * a.sin());
        batch.fill(atlas, x - 1.0, y - 1.0, 2.0, 2.0, if i < on { lit } else { dim });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [2556.0, 1179.0];

    fn layout() -> Layout {
        Layout::new(SIZE, 4.0)
    }
    fn centre(l: &Layout, label: &str) -> [f64; 2] {
        let k = l.keys.iter().find(|k| k.label == label).unwrap();
        [
            f64::from(k.rect[0] + k.rect[2] / 2.0),
            f64::from(k.rect[1] + k.rect[3] / 2.0),
        ]
    }

    #[test]
    fn the_buttons_fit_the_screen_and_do_not_overlap() {
        for size in [SIZE, [1334.0, 750.0], [2796.0, 1290.0], [2048.0, 1536.0]] {
            let l = Layout::new(size, 3.0);
            for (i, a) in l.keys.iter().enumerate() {
                let [x, y, w, h] = a.rect;
                assert!(x >= 0.0 && y >= 0.0 && x + w <= size[0] && y + h <= size[1], "{a:?}");
                for b in &l.keys[i + 1..] {
                    let [bx, by, bw, bh] = b.rect;
                    let apart = x + w <= bx || bx + bw <= x || y + h <= by || by + bh <= y;
                    assert!(apart, "{a:?} overlaps {b:?} at {size:?}");
                }
                let [ex, ey, ew, eh] = l.escape;
                let clear = x + w <= ex || ex + ew <= x || y + h <= ey || ey + eh <= y;
                assert!(clear, "{a:?} overlaps Esc at {size:?}");
                // The stick's area holds no button but the hotbar's, which a finger meets first.
                assert!(!inside(l.stick_zone, [x + w / 2.0, y + h / 2.0]) || a.label == "<");
            }
        }
    }

    #[test]
    fn the_default_buttons_keep_clear_of_the_safe_area() {
        // An iPhone held sideways: the Dynamic Island's side, the other side and the home
        // indicator (59, 59 and 21 points at 3x).
        let insets = [177.0, 0.0, 177.0, 63.0];
        let l = Layout::new_in(SIZE, 4.0, insets);
        let inside_safe = |[x, y, w, h]: [f32; 4]| {
            x >= insets[0] && y >= insets[1] && x + w <= SIZE[0] - insets[2] && y + h <= SIZE[1] - insets[3]
        };
        for k in &l.keys {
            assert!(inside_safe(k.rect), "{k:?}");
        }
        assert!(inside_safe(l.escape));
        for (_, _, r) in &l.chat_keys {
            assert!(inside_safe(*r), "{r:?}");
        }
        assert!(l.stick_zone[0] >= insets[0]);
    }

    #[test]
    fn esc_works_in_the_world_and_in_screens_and_does_nothing_else() {
        let (l, t0) = (layout(), Instant::now());
        let [x, y, w, h] = l.escape;
        let esc = [f64::from(x + w / 2.0), f64::from(y + h / 2.0)];
        for world in [true, false] {
            let mut c = Controls::default();
            assert_eq!(c.touch(1, TouchPhase::Started, esc, t0, world, &l), [Out::Escape]);
            assert!(c.escape_held());
            let away = [esc[0] + 200.0, esc[1] + 200.0];
            assert!(c.touch(1, TouchPhase::Moved, away, t0, world, &l).is_empty());
            assert!(c.touch(1, TouchPhase::Ended, away, t0, world, &l).is_empty());
            assert_eq!(c.poll(), PadState::default());
        }
    }

    #[test]
    fn with_a_keyboard_or_mouse_the_hidden_buttons_take_no_fingers() {
        let (l, t0) = (layout(), Instant::now());
        let [x, y, w, h] = l.escape;
        let esc = [f64::from(x + w / 2.0), f64::from(y + h / 2.0)];
        let mut c = Controls {
            keyboard_mouse: true,
            ..Controls::default()
        };
        // Esc and a button in the world only turn the view.
        assert!(c.touch(1, TouchPhase::Started, esc, t0, true, &l).is_empty());
        assert!(!c.escape_held());
        let jump = centre(&l, l.keys[0].label);
        assert!(c.touch(2, TouchPhase::Started, jump, t0, true, &l).is_empty());
        assert_eq!(c.poll(), PadState::default());
        // In a screen a tap still clicks.
        let mut c = Controls {
            keyboard_mouse: true,
            ..Controls::default()
        };
        assert_eq!(
            c.touch(1, TouchPhase::Started, [300.0, 200.0], t0, false, &l),
            [Out::Cursor([300.0, 200.0])]
        );
    }

    #[test]
    fn a_tap_in_a_screen_is_a_click_where_it_lands() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        assert_eq!(
            c.touch(1, TouchPhase::Started, [300.0, 200.0], t0, false, &l),
            [Out::Cursor([300.0, 200.0])]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [302.0, 201.0], t0, false, &l),
            [
                Out::Cursor([302.0, 201.0]),
                Out::Mouse(MouseButton::Left, true),
                Out::Mouse(MouseButton::Left, false)
            ]
        );
    }

    #[test]
    fn a_quick_vertical_swipe_scrolls_and_never_clicks() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let moved = c.touch(1, TouchPhase::Moved, [305.0, 600.0 + f64::from(l.line) * 2.0], t0, false, &l);
        assert_eq!(moved, [Out::Wheel(2.0)]);
        assert!(c.touch(1, TouchPhase::Ended, [305.0, 900.0], t0, false, &l).is_empty());
    }

    #[test]
    fn a_sideways_or_held_drag_is_a_button_drag() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [500.0, 610.0], t0, false, &l),
            [
                Out::Cursor([300.0, 600.0]),
                Out::Mouse(MouseButton::Left, true),
                Out::Cursor([500.0, 610.0])
            ]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [520.0, 610.0], t0, false, &l),
            [Out::Cursor([520.0, 610.0]), Out::Mouse(MouseButton::Left, false)]
        );
        // Held still first, then moved down: a drag too.
        c.touch(2, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let later = t0 + HOLD;
        let moved = c.touch(2, TouchPhase::Moved, [300.0, 800.0], later, false, &l);
        assert_eq!(moved[1], Out::Mouse(MouseButton::Left, true));
    }

    #[test]
    fn a_carried_stack_slid_down_from_a_slot_spreads_instead_of_scrolling() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.slot_under_next = true;
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        // Straight down, quickly: a scroll anywhere else, the left button's even split here.
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [300.0, 700.0], t0, false, &l),
            [
                Out::Cursor([300.0, 600.0]),
                Out::Mouse(MouseButton::Left, true),
                Out::Cursor([300.0, 700.0])
            ]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [300.0, 760.0], t0, false, &l),
            [Out::Cursor([300.0, 760.0]), Out::Mouse(MouseButton::Left, false)]
        );
        // The hint is for one finger only: the next swipe scrolls again.
        c.touch(2, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let next = c.touch(2, TouchPhase::Moved, [300.0, 700.0], t0, false, &l);
        assert!(matches!(next[0], Out::Wheel(_)));
    }

    #[test]
    fn a_carried_stack_held_then_slid_puts_one_in_each_slot() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.slot_under_next = true;
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let moved = c.touch(1, TouchPhase::Moved, [400.0, 600.0], t0 + HOLD, false, &l);
        assert_eq!(moved[1], Out::Mouse(MouseButton::Right, true));
        let lifted = c.touch(1, TouchPhase::Ended, [420.0, 600.0], t0 + HOLD, false, &l);
        assert_eq!(lifted[1], Out::Mouse(MouseButton::Right, false));
        // A screen closing mid-drag lets go of the right button too.
        c.slot_under_next = true;
        c.touch(2, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        c.touch(2, TouchPhase::Moved, [400.0, 600.0], t0 + HOLD, false, &l);
        let closed = c.touch(2, TouchPhase::Moved, [410.0, 600.0], t0 + HOLD, true, &l);
        assert_eq!(closed[0], Out::Mouse(MouseButton::Right, false));
    }

    fn virtual_mouse() -> Controls {
        Controls {
            virtual_mouse: Some([f64::from(SIZE[0]), f64::from(SIZE[1])]),
            ..Controls::default()
        }
    }
    const MIDDLE: [f64; 2] = [SIZE[0] as f64 / 2.0, SIZE[1] as f64 / 2.0];

    #[test]
    fn with_the_virtual_mouse_a_tap_clicks_at_the_cursor_not_the_finger() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = virtual_mouse();
        assert_eq!(
            c.touch(1, TouchPhase::Started, [300.0, 200.0], t0, false, &l),
            [Out::Cursor(MIDDLE)]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [302.0, 201.0], t0, false, &l),
            [
                Out::Cursor(MIDDLE),
                Out::Mouse(MouseButton::Left, true),
                Out::Mouse(MouseButton::Left, false)
            ]
        );
    }

    #[test]
    fn with_the_virtual_mouse_a_slide_moves_the_cursor_and_clicks_nothing() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = virtual_mouse();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        // Inside the slop: still a tap, the cursor stays.
        let slop = f64::from(l.slop) / 2.0;
        assert!(c.touch(1, TouchPhase::Moved, [300.0 + slop, 600.0], t0, false, &l).is_empty());
        // Past it: the whole way from where the finger landed, faster than the finger.
        let first = [MIDDLE[0] + 200.0 * POINTER_SPEED, MIDDLE[1]];
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [500.0, 600.0], t0, false, &l),
            [Out::Cursor(first)]
        );
        let second = [first[0], first[1] + 50.0 * POINTER_SPEED];
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [500.0, 650.0], t0, false, &l),
            [Out::Cursor(second)]
        );
        assert!(c.touch(1, TouchPhase::Ended, [500.0, 650.0], t0, false, &l).is_empty());
        // The next finger picks the cursor up where it was left.
        assert_eq!(
            c.touch(2, TouchPhase::Started, [2000.0, 100.0], t0, false, &l),
            [Out::Cursor(second)]
        );
    }

    #[test]
    fn the_virtual_mouse_stays_on_the_screen() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = virtual_mouse();
        c.touch(1, TouchPhase::Started, [100.0, 100.0], t0, false, &l);
        let out = c.touch(1, TouchPhase::Moved, [2500.0, 1100.0], t0, false, &l);
        assert_eq!(out, [Out::Cursor([f64::from(SIZE[0]) - 1.0, f64::from(SIZE[1]) - 1.0])]);
        // Pushed against the corner it doesn't move, so nothing is sent.
        assert!(c.touch(1, TouchPhase::Moved, [2550.0, 1150.0], t0, false, &l).is_empty());
    }

    #[test]
    fn with_the_virtual_mouse_held_then_slid_drags_with_the_button_down() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = virtual_mouse();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        let moved = c.touch(1, TouchPhase::Moved, [400.0, 600.0], t0 + POINTER_HOLD, false, &l);
        let to = [MIDDLE[0] + 100.0 * POINTER_SPEED, MIDDLE[1]];
        assert_eq!(
            moved,
            [
                Out::Cursor(MIDDLE),
                Out::Mouse(MouseButton::Left, true),
                Out::Cursor(to)
            ]
        );
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [400.0, 600.0], t0 + POINTER_HOLD, false, &l),
            [Out::Cursor(to), Out::Mouse(MouseButton::Left, false)]
        );
        // A screen closing mid-drag lets go of the button.
        c.touch(2, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        c.touch(2, TouchPhase::Moved, [400.0, 600.0], t0 + POINTER_HOLD, false, &l);
        let closed = c.touch(2, TouchPhase::Moved, [410.0, 600.0], t0 + POINTER_HOLD, true, &l);
        assert_eq!(closed[0], Out::Mouse(MouseButton::Left, false));
    }

    #[test]
    fn with_the_virtual_mouse_a_second_finger_right_clicks_or_scrolls() {
        let (l, t0) = (layout(), Instant::now());
        // A tap of a second finger: a right click at the cursor, and the first lifts quietly.
        let mut c = virtual_mouse();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        assert!(c.touch(2, TouchPhase::Started, [500.0, 600.0], t0, false, &l).is_empty());
        assert_eq!(
            c.touch(2, TouchPhase::Ended, [500.0, 600.0], t0, false, &l),
            [
                Out::Cursor(MIDDLE),
                Out::Mouse(MouseButton::Right, true),
                Out::Mouse(MouseButton::Right, false)
            ]
        );
        assert!(c.touch(1, TouchPhase::Ended, [300.0, 600.0], t0, false, &l).is_empty());
        // Two fingers slid down: a scroll; the cursor stays and nothing clicks.
        let mut c = virtual_mouse();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        c.touch(2, TouchPhase::Started, [500.0, 600.0], t0, false, &l);
        let line = f64::from(l.line);
        assert_eq!(
            c.touch(2, TouchPhase::Moved, [500.0, 600.0 + line * 2.0], t0, false, &l),
            [Out::Wheel(2.0)]
        );
        assert!(c.touch(1, TouchPhase::Moved, [300.0, 600.0 + line * 2.0], t0, false, &l).is_empty());
        assert!(c.touch(2, TouchPhase::Ended, [500.0, 600.0 + line * 2.0], t0, false, &l).is_empty());
        assert!(c.touch(1, TouchPhase::Ended, [300.0, 600.0 + line * 2.0], t0, false, &l).is_empty());
    }

    #[test]
    fn the_virtual_mouse_leaves_the_world_alone() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = virtual_mouse();
        c.touch(1, TouchPhase::Started, [1300.0, 300.0], t0, true, &l);
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [1310.0, 300.0], t0, true, &l),
            [Out::Look(10.0 * LOOK_SCALE, 0.0)]
        );
    }

    #[test]
    fn a_tap_on_a_slot_with_a_stack_is_still_a_click() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.slot_under_next = true;
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        assert_eq!(
            c.touch(1, TouchPhase::Ended, [300.0, 600.0], t0, false, &l),
            [
                Out::Cursor([300.0, 600.0]),
                Out::Mouse(MouseButton::Left, true),
                Out::Mouse(MouseButton::Left, false)
            ]
        );
    }

    fn wheel_total(outs: &[Out]) -> f32 {
        outs.iter()
            .map(|o| if let Out::Wheel(lines) = o { *lines } else { 0.0 })
            .sum()
    }

    #[test]
    fn a_flicked_list_glides_then_stops_and_a_finger_stops_it() {
        let (l, t0) = (layout(), Instant::now());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        for step in 1..=5u64 {
            let y = 600.0 + 40.0 * step as f64;
            c.touch(1, TouchPhase::Moved, [300.0, y], ms(16 * step), false, &l);
        }
        c.touch(1, TouchPhase::Ended, [300.0, 800.0], ms(80), false, &l);
        let first = wheel_total(&c.fling_frame(ms(96)));
        assert!(first > 0.0, "it glides on in the swipe's direction");
        let mut later = 0.0;
        let mut frame = 96;
        let mut stopped = false;
        while frame < 6000 {
            frame += 16;
            let outs = c.fling_frame(ms(frame));
            if outs.is_empty() {
                stopped = true;
                break;
            }
            later = wheel_total(&outs);
        }
        assert!(stopped, "it slows down and stops");
        assert!(later < first, "each frame moves less than the one before");
        // A new finger stops a glide at once.
        c.touch(2, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        for step in 1..=5u64 {
            let y = 600.0 + 40.0 * step as f64;
            c.touch(2, TouchPhase::Moved, [300.0, y], ms(16 * step), false, &l);
        }
        c.touch(2, TouchPhase::Ended, [300.0, 800.0], ms(80), false, &l);
        c.touch(3, TouchPhase::Started, [300.0, 600.0], ms(90), false, &l);
        assert!(c.fling_frame(ms(110)).is_empty());
    }

    #[test]
    fn a_swipe_that_stopped_before_lifting_does_not_glide() {
        let (l, t0) = (layout(), Instant::now());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        for step in 1..=5u64 {
            let y = 600.0 + 40.0 * step as f64;
            c.touch(1, TouchPhase::Moved, [300.0, y], ms(16 * step), false, &l);
        }
        c.touch(1, TouchPhase::Ended, [300.0, 800.0], ms(400), false, &l);
        assert!(c.fling_frame(ms(416)).is_empty());
    }

    #[test]
    fn a_second_finger_right_clicks_at_the_first() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [300.0, 600.0], t0, false, &l);
        assert!(c.touch(2, TouchPhase::Started, [900.0, 600.0], t0, false, &l).is_empty());
        assert_eq!(
            c.touch(2, TouchPhase::Ended, [900.0, 600.0], t0, false, &l),
            [
                Out::Cursor([300.0, 600.0]),
                Out::Mouse(MouseButton::Right, true),
                Out::Mouse(MouseButton::Right, false)
            ]
        );
        // The first finger lifting afterwards does not left click.
        assert!(c.touch(1, TouchPhase::Ended, [300.0, 600.0], t0, false, &l).is_empty());
    }

    #[test]
    fn the_stick_moves_and_sprints_past_its_edge() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        let base = [400.0, 900.0];
        c.touch(1, TouchPhase::Started, base, t0, true, &l);
        let r = f64::from(l.stick_radius);
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r / 2.0], t0, true, &l);
        let pad = c.poll();
        assert!((pad.left[1] - 0.5).abs() < 1e-4 && pad.left[0] == 0.0, "{pad:?}");
        assert!(!pad.held(Button::LeftStick));
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r * 2.0], t0, true, &l);
        let pad = c.poll();
        assert!((pad.left[1] - 1.0).abs() < 1e-4);
        assert!(pad.held(Button::LeftStick));
        c.touch(1, TouchPhase::Ended, base, t0, true, &l);
        assert_eq!(c.poll(), PadState::default());
    }

    #[test]
    fn a_button_tapped_between_two_polls_still_counts_once() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        let jump = centre(&l, "Jump");
        c.touch(1, TouchPhase::Started, jump, t0, true, &l);
        c.touch(1, TouchPhase::Ended, jump, t0, true, &l);
        assert!(c.poll().held(Button::South));
        assert!(!c.poll().held(Button::South));
        // The triggers too.
        let hit = centre(&l, "Hit");
        c.touch(1, TouchPhase::Started, hit, t0, true, &l);
        assert_eq!(c.poll().triggers, [0.0, 1.0]);
        assert_eq!(c.poll().triggers, [0.0, 1.0]);
        c.touch(1, TouchPhase::Ended, hit, t0, true, &l);
        assert_eq!(c.poll().triggers, [0.0, 0.0]);
    }

    #[test]
    fn fingers_off_the_stick_and_on_buttons_turn_the_view() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [1500.0, 500.0], t0, true, &l);
        assert_eq!(
            c.touch(1, TouchPhase::Moved, [1510.0, 480.0], t0, true, &l),
            [Out::Look(10.0 * LOOK_SCALE, -20.0 * LOOK_SCALE)]
        );
        let hit = centre(&l, "Hit");
        c.touch(2, TouchPhase::Started, hit, t0, true, &l);
        let moved = c.touch(2, TouchPhase::Moved, [hit[0] + 4.0, hit[1]], t0, true, &l);
        assert_eq!(moved, [Out::Look(4.0 * LOOK_SCALE, 0.0)]);
        // Still held after sliding off the button.
        assert_eq!(c.poll().triggers[1], 1.0);
    }

    #[test]
    fn a_screen_opening_lets_go_of_everything() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.touch(1, TouchPhase::Started, [400.0, 900.0], t0, true, &l);
        c.touch(1, TouchPhase::Moved, [400.0, 700.0], t0, true, &l);
        c.poll();
        // The inventory opened: the next touch is a screen's.
        let out = c.touch(2, TouchPhase::Started, [800.0, 400.0], t0, false, &l);
        assert_eq!(out, [Out::Cursor([800.0, 400.0])]);
        assert_eq!(c.poll(), PadState::default());
        // The old stick finger lifting does nothing.
        assert!(c.touch(1, TouchPhase::Ended, [400.0, 700.0], t0, false, &l).is_empty());
    }

    #[test]
    fn auto_sprint_sprints_at_the_sticks_edge_going_forward() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.prefs.auto_sprint = true;
        let base = [400.0, 900.0];
        let r = f64::from(l.stick_radius);
        c.touch(1, TouchPhase::Started, base, t0, true, &l);
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r * 0.98], t0, true, &l);
        assert!(c.poll().held(Button::LeftStick));
        // Not halfway, nor at the edge sideways.
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r * 0.6], t0, true, &l);
        assert!(!c.poll().held(Button::LeftStick));
        c.touch(1, TouchPhase::Moved, [base[0] + r, base[1]], t0, true, &l);
        assert!(!c.poll().held(Button::LeftStick));
        // Off: only past the edge, as before.
        c.prefs.auto_sprint = false;
        c.touch(1, TouchPhase::Moved, [base[0], base[1] - r], t0, true, &l);
        assert!(!c.poll().held(Button::LeftStick));
    }

    #[test]
    fn button_lock_keeps_jump_still_but_hit_still_turns_the_view() {
        let (l, t0) = (layout(), Instant::now());
        let mut c = Controls::default();
        c.prefs.button_lock = true;
        let jump = centre(&l, "Jump");
        c.touch(1, TouchPhase::Started, jump, t0, true, &l);
        let moved = c.touch(1, TouchPhase::Moved, [jump[0] + 30.0, jump[1]], t0, true, &l);
        assert!(moved.is_empty(), "{moved:?}");
        assert!(c.poll().held(Button::South));
        let hit = centre(&l, "Hit");
        c.touch(2, TouchPhase::Started, hit, t0, true, &l);
        let moved = c.touch(2, TouchPhase::Moved, [hit[0] + 4.0, hit[1]], t0, true, &l);
        assert_eq!(moved, [Out::Look(4.0 * LOOK_SCALE, 0.0)]);
    }

    #[test]
    fn the_dpad_moves_the_way_of_the_cell_under_the_finger_and_a_double_tap_sprints() {
        let (l, t0) = (layout(), Instant::now());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut c = Controls::default();
        c.prefs.dpad = true;
        let ([cx, cy], cell) = l.dpad();
        // It sits in the stick's area, clear of the buttons and on the screen.
        let [zx, zy, zw, zh] = l.stick_zone;
        assert!(cx - cell * 1.5 >= zx && cx + cell * 1.5 <= zx + zw);
        assert!(cy - cell * 1.5 >= zy && cy + cell * 1.5 <= zy + zh);
        for k in &l.keys {
            let [x, y, w, h] = k.rect;
            let apart = x >= cx + cell * 1.5 || x + w <= cx - cell * 1.5 || y >= cy + cell * 1.5
                || y + h <= cy - cell * 1.5;
            assert!(apart, "{} over the D-pad", k.label);
        }
        let at = |col: f32, row: f32| [f64::from(cx + col * cell), f64::from(cy + row * cell)];
        // Off the D-pad, the rest of the stick's area turns the view.
        c.touch(9, TouchPhase::Started, [800.0, 500.0], t0, true, &l);
        let moved = c.touch(9, TouchPhase::Moved, [810.0, 500.0], t0, true, &l);
        assert_eq!(moved, [Out::Look(10.0 * LOOK_SCALE, 0.0)]);
        c.touch(9, TouchPhase::Ended, [810.0, 500.0], t0, true, &l);
        // Forward, then slid to the forward right, then off the grid: it keeps going that way.
        c.touch(1, TouchPhase::Started, at(0.0, -1.0), ms(0), true, &l);
        let pad = c.poll();
        assert_eq!(pad.left, [0.0, 1.0]);
        assert!(!pad.held(Button::LeftStick));
        let d = std::f32::consts::FRAC_1_SQRT_2;
        c.touch(1, TouchPhase::Moved, at(1.0, -1.0), ms(10), true, &l);
        assert_eq!(c.poll().left, [d, d]);
        c.touch(1, TouchPhase::Moved, at(3.0, -1.0), ms(20), true, &l);
        assert_eq!(c.poll().left, [d, d]);
        c.touch(1, TouchPhase::Moved, at(0.0, 1.0), ms(30), true, &l);
        assert_eq!(c.poll().left, [0.0, -1.0]);
        // The centre stands still.
        c.touch(1, TouchPhase::Moved, at(0.0, 0.0), ms(40), true, &l);
        assert_eq!(c.poll().left, [0.0, 0.0]);
        // Forward let go and tapped again at once: it sprints while it goes forward.
        c.touch(1, TouchPhase::Moved, at(0.0, -1.0), ms(45), true, &l);
        c.touch(1, TouchPhase::Ended, at(0.0, -1.0), ms(50), true, &l);
        c.touch(2, TouchPhase::Started, at(0.0, -1.0), ms(200), true, &l);
        let pad = c.poll();
        assert!(pad.held(Button::LeftStick) && pad.left == [0.0, 1.0], "{pad:?}");
        c.touch(2, TouchPhase::Moved, at(-1.0, 0.0), ms(250), true, &l);
        let pad = c.poll();
        assert!(!pad.held(Button::LeftStick) && pad.left == [-1.0, 0.0], "{pad:?}");
        c.touch(2, TouchPhase::Ended, at(-1.0, 0.0), ms(300), true, &l);
        // A second tap too late doesn't.
        c.touch(3, TouchPhase::Started, at(0.0, -1.0), ms(300), true, &l);
        c.touch(3, TouchPhase::Ended, at(0.0, -1.0), ms(400), true, &l);
        c.touch(4, TouchPhase::Started, at(0.0, -1.0), ms(900), true, &l);
        assert!(!c.poll().held(Button::LeftStick));
        assert_eq!(c.dpad_held(&l), Some((0, -1)));
    }

    fn bedrock(dpad: bool) -> Layout {
        Layout::new_styled(SIZE, 4.0, [0.0; 4], Style { bedrock: true, dpad })
    }

    #[test]
    fn bedrock_buttons_sit_where_bedrock_has_them_and_fit_any_screen() {
        for size in [SIZE, [1334.0, 750.0], [2796.0, 1290.0], [2048.0, 1536.0]] {
            for dpad in [true, false] {
                let l = Layout::new_styled(size, 3.0, [0.0; 4], Style { bedrock: true, dpad });
                for (i, a) in l.keys.iter().enumerate() {
                    let [x, y, w, h] = a.rect;
                    assert!(x >= 0.0 && y >= 0.0 && x + w <= size[0] && y + h <= size[1], "{a:?}");
                    for b in &l.keys[i + 1..] {
                        let [bx, by, bw, bh] = b.rect;
                        let apart = x + w <= bx || bx + bw <= x || y + h <= by || by + bh <= y;
                        assert!(apart, "{a:?} overlaps {b:?} at {size:?}");
                    }
                    let [ex, ey, ew, eh] = l.escape;
                    let clear = x + w <= ex || ex + ew <= x || y + h <= ey || ey + eh <= y;
                    assert!(clear, "{a:?} overlaps the menu button at {size:?}");
                    assert!(!inside(l.hotbar, [x + w / 2.0, y + h / 2.0]), "{a:?} on the hotbar");
                    assert!(!inside(l.stick_zone, [x + w / 2.0, y + h / 2.0]), "{a:?} in the stick's area");
                }
                // No Hit or Use: the world is tapped and held. Sprint comes with the stick only.
                assert!(!l.keys.iter().any(|k| matches!(k.key, Key::Trigger(_))));
                assert_eq!(l.keys.iter().any(|k| k.id == "sprint"), !dpad);
                // Jump over Sneak at the right edge; Chat and the menu at the top centre; the
                // inventory at the hotbar's right end.
                let find = |id: &str| l.keys.iter().find(|k| k.id == id).unwrap().rect;
                let (jump, sneak) = (find("jump"), find("sneak_bedrock"));
                assert!(jump[1] + jump[3] <= sneak[1] && jump[0] == sneak[0]);
                assert!(jump[0] > size[0] * 0.75);
                let chat = find("chat");
                assert!(chat[1] < size[1] * 0.15 && l.escape[1] < size[1] * 0.15);
                assert!(chat[0] < size[0] / 2.0 && l.escape[0] + l.escape[2] > size[0] / 2.0);
                let inventory = find("inventory");
                assert!((inventory[0] - (l.hotbar[0] + l.hotbar[2])).abs() <= 4.0);
                assert_eq!(inventory[1], l.hotbar[1]);
            }
        }
        // Clear of a phone's safe area.
        let insets = [177.0, 0.0, 177.0, 63.0];
        let l = Layout::new_styled(SIZE, 4.0, insets, Style { bedrock: true, dpad: false });
        let inside_safe = |[x, y, w, h]: [f32; 4]| {
            x >= insets[0] && y >= insets[1] && x + w <= SIZE[0] - insets[2] && y + h <= SIZE[1] - insets[3]
        };
        for k in &l.keys {
            assert!(inside_safe(k.rect), "{k:?}");
        }
        assert!(inside_safe(l.escape) && inside_safe(l.hotbar));
    }

    #[test]
    fn the_dpad_goes_eight_ways_as_bedrocks_does_and_starts_on_an_arrow() {
        let (l, t0) = (bedrock(true), Instant::now());
        let mut c = Controls::default();
        c.prefs.dpad = true;
        let ([cx, cy], cell) = l.dpad();
        let at = |col: f32, row: f32| [f64::from(cx + col * cell), f64::from(cy + row * cell)];
        let d = std::f32::consts::FRAC_1_SQRT_2;
        // Back, then slid to the back left and the back right: the back diagonals go too.
        c.touch(1, TouchPhase::Started, at(0.0, 1.0), t0, true, &l);
        assert_eq!(c.poll().left, [0.0, -1.0]);
        c.touch(1, TouchPhase::Moved, at(-1.0, 1.0), t0, true, &l);
        assert_eq!(c.poll().left, [-d, -d]);
        assert_eq!(c.dpad_held(&l), Some((-1, 1)));
        c.touch(1, TouchPhase::Moved, at(1.0, 1.0), t0, true, &l);
        assert_eq!(c.poll().left, [d, -d]);
        c.touch(1, TouchPhase::Ended, at(1.0, 1.0), t0, true, &l);
        // A finger landing on a hidden diagonal or the centre isn't on the D-pad.
        for (col, row) in [(-1.0, -1.0), (1.0, 1.0), (0.0, 0.0)] {
            c.touch(2, TouchPhase::Started, at(col, row), t0, true, &l);
            assert_eq!(c.poll().left, [0.0, 0.0], "{col} {row}");
            assert_eq!(c.dpad_held(&l), None);
            c.touch(2, TouchPhase::Ended, at(col, row), t0, true, &l);
        }
    }

    #[test]
    fn bedrock_taps_holds_and_turns_on_the_world() {
        let (l, t0) = (bedrock(true), Instant::now());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut c = Controls::default();
        c.prefs.dpad = true;
        let open = [1500.0, 300.0];
        // A quick tap: a tap, aimed where it landed a moment longer (for its tick).
        c.touch(1, TouchPhase::Started, open, ms(0), true, &l);
        assert_eq!(c.aim_point(ms(10)), Some(open));
        assert!(c.world_frame(ms(100), &l).is_empty());
        let out = c.touch(1, TouchPhase::Ended, open, ms(150), true, &l);
        assert_eq!(out, [Out::WorldTap(open)]);
        assert_eq!(c.aim_point(ms(200)), Some(open));
        assert_eq!(c.aim_point(ms(151) + AIM_LINGER), None);
        // Held still: a hold, once, then its end.
        c.touch(2, TouchPhase::Started, open, ms(1000), true, &l);
        assert!(c.world_frame(ms(999) + WORLD_HOLD, &l).is_empty());
        assert_eq!(c.world_frame(ms(1000) + WORLD_HOLD, &l), [Out::WorldHold(open)]);
        assert!(c.world_frame(ms(2000), &l).is_empty(), "once");
        // The game chose to break: the attack trigger stays down.
        c.world_trigger = Some(1);
        assert_eq!(c.poll().triggers[1], 1.0);
        assert_eq!(c.poll().triggers[1], 1.0);
        let out = c.touch(2, TouchPhase::Ended, open, ms(2100), true, &l);
        assert_eq!(out, [Out::WorldRelease]);
        // A drag turns the view and is no tap; at rest again, it holds where it rests.
        c.touch(3, TouchPhase::Started, open, ms(3000), true, &l);
        let far = [open[0] + 100.0, open[1]];
        let out = c.touch(3, TouchPhase::Moved, far, ms(3050), true, &l);
        assert_eq!(out, [Out::Look(100.0 * LOOK_SCALE, 0.0)]);
        assert!(c.world_frame(ms(3049) + WORLD_HOLD, &l).is_empty());
        assert_eq!(c.world_frame(ms(3050) + WORLD_HOLD, &l), [Out::WorldHold(far)]);
        assert_eq!(c.touch(3, TouchPhase::Ended, far, ms(4000), true, &l), [Out::WorldRelease]);
        c.touch(4, TouchPhase::Started, open, ms(5000), true, &l);
        c.touch(4, TouchPhase::Moved, far, ms(5050), true, &l);
        let out = c.touch(4, TouchPhase::Ended, far, ms(5100), true, &l);
        assert!(out.is_empty(), "{out:?}");
        // Ferrite's layout only turns the view there.
        let ferrite = layout();
        let mut c = Controls::default();
        c.touch(5, TouchPhase::Started, open, ms(6000), true, &ferrite);
        assert!(c.world_frame(ms(7000), &ferrite).is_empty());
        assert!(c.touch(5, TouchPhase::Ended, open, ms(7100), true, &ferrite).is_empty());
        assert_eq!(c.aim_point(ms(7100)), None);
    }

    #[test]
    fn bedrock_hotbar_slots_are_tapped_and_held_to_drop() {
        let (l, t0) = (bedrock(true), Instant::now());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut c = Controls::default();
        let [hx, hy, hw, hh] = l.hotbar;
        let slot = |i: usize| [f64::from(hx + hw / 9.0 * (i as f32 + 0.5)), f64::from(hy + hh / 2.0)];
        let out = c.touch(1, TouchPhase::Started, slot(2), ms(0), true, &l);
        assert_eq!(out, [Out::Keys(&["3"], true), Out::Keys(&["3"], false)]);
        assert!(c.world_frame(ms(500), &l).is_empty());
        assert_eq!(c.hotbar_hold(ms(500)), Some((2, 0.5)));
        let dropped = c.world_frame(ms(1000), &l);
        assert_eq!(dropped, [Out::Keys(DROP_STACK, true), Out::Keys(DROP_STACK, false)]);
        assert!(c.world_frame(ms(3000), &l).is_empty(), "once");
        assert_eq!(c.hotbar_hold(ms(3000)), None);
        assert!(c.touch(1, TouchPhase::Ended, slot(2), ms(3100), true, &l).is_empty());
        // The last slot; slid off it, no drop.
        let out = c.touch(2, TouchPhase::Started, slot(8), ms(4000), true, &l);
        assert_eq!(out[0], Out::Keys(&["9"], true));
        c.touch(2, TouchPhase::Moved, [slot(8)[0], slot(8)[1] - 200.0], ms(4100), true, &l);
        assert!(c.world_frame(ms(6000), &l).is_empty());
        // Ferrite's layout leaves the hotbar to the fingers that look.
        assert_eq!(layout().hotbar_slot([hx + 10.0, hy + 10.0]), None);
    }

    #[test]
    fn bedrock_sneak_holds_and_a_double_tap_locks_it() {
        let (l, t0) = (bedrock(true), Instant::now());
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut c = Controls::default();
        let sneak = {
            let k = l.keys.iter().find(|k| k.key == Key::Sneak).unwrap();
            [f64::from(k.rect[0] + k.rect[2] / 2.0), f64::from(k.rect[1] + k.rect[3] / 2.0)]
        };
        let (down, up) = (Out::Keys(SNEAK_KEY, true), Out::Keys(SNEAK_KEY, false));
        // Held: down while held.
        assert_eq!(c.touch(1, TouchPhase::Started, sneak, ms(0), true, &l), [down]);
        assert_eq!(c.touch(1, TouchPhase::Ended, sneak, ms(500), true, &l), [up]);
        // Two quick taps: still down after the finger lets go.
        c.touch(2, TouchPhase::Started, sneak, ms(2000), true, &l);
        c.touch(2, TouchPhase::Ended, sneak, ms(2080), true, &l);
        assert_eq!(c.touch(3, TouchPhase::Started, sneak, ms(2200), true, &l), [down]);
        assert!(c.touch(3, TouchPhase::Ended, sneak, ms(2280), true, &l).is_empty());
        assert!(c.sneak_locked());
        // A screen lets go of it; back in the world it is down again.
        let out = c.touch(4, TouchPhase::Started, [100.0, 100.0], ms(3000), false, &l);
        assert!(out.contains(&up), "{out:?}");
        c.touch(4, TouchPhase::Ended, [100.0, 100.0], ms(3050), false, &l);
        assert_eq!(c.world_frame(ms(4000), &l), [down]);
        // Two quick taps again: let go.
        c.touch(5, TouchPhase::Started, sneak, ms(5000), true, &l);
        c.touch(5, TouchPhase::Ended, sneak, ms(5080), true, &l);
        c.touch(6, TouchPhase::Started, sneak, ms(5200), true, &l);
        assert_eq!(c.touch(6, TouchPhase::Ended, sneak, ms(5280), true, &l), [up]);
        assert!(!c.sneak_locked());
    }

    #[test]
    fn a_finger_aims_along_its_ray_through_the_view() {
        let size = [2000.0, 1000.0];
        // The middle of the screen is the view's own direction.
        let centre = screen_ray([1000.0, 500.0], size, 30.0, 20.0, 70.0);
        let view = super::super::view_vector(30.0, 20.0);
        for i in 0..3 {
            assert!((centre[i] - view[i]).abs() < 1e-9, "{centre:?} {view:?}");
        }
        // Facing south, a finger right of the middle aims west (-x); one above it, up.
        let right = screen_ray([1500.0, 500.0], size, 0.0, 0.0, 70.0);
        assert!(right[0] < 0.0 && right[2] > 0.0, "{right:?}");
        let up = screen_ray([1000.0, 100.0], size, 0.0, 0.0, 70.0);
        assert!(up[1] > 0.0, "{up:?}");
        // At the top edge, half the field of view up.
        let top = screen_ray([1000.0, 0.0], size, 0.0, 0.0, 70.0);
        assert!((top[1].asin().to_degrees() - 35.0).abs() < 1e-6, "{top:?}");
        let length: f64 = right.iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!((length - 1.0).abs() < 1e-9);
    }

    #[test]
    fn bedrock_buttons_show_what_they_do_now() {
        let jump = Key::Pad(Button::South);
        assert_eq!(bedrock_glyph(jump, false, false, false), Some(Glyph::Up));
        assert_eq!(bedrock_glyph(jump, false, true, false), Some(Glyph::UpWave));
        assert_eq!(bedrock_glyph(jump, true, false, false), Some(Glyph::UpUp));
        assert_eq!(bedrock_glyph(Key::Sneak, false, false, false), Some(Glyph::Down));
        assert_eq!(bedrock_glyph(Key::Sneak, false, true, false), Some(Glyph::DownWave));
        assert_eq!(bedrock_glyph(Key::Sneak, true, false, false), Some(Glyph::DownDown));
        assert_eq!(bedrock_glyph(Key::Sneak, false, false, true), Some(Glyph::Dismount));
        assert_eq!(bedrock_glyph(Key::Pad(Button::North), false, false, false), Some(Glyph::Dots));
        // A button added in Edit HUD keeps its label.
        assert_eq!(bedrock_glyph(Key::Keys(&["f3"]), false, false, false), None);
    }

    #[test]
    fn gyro_turns_the_view_the_way_the_phone_turns() {
        // The phone's top to the left (3): turning it right is a turn about its x axis, negative.
        let [x, y] = gyro_look([-1.0, 0.0, 0.0], Some(3), 0.1, 1.0);
        assert!(x > 0.0 && y == 0.0, "{x} {y}");
        // One to one at Low: a tenth of a radian is 5.73 degrees, 0.15 degrees a count.
        assert!((x - 0.1 * GYRO_COUNTS).abs() < 1e-9);
        // Its top edge tilted toward you looks up.
        let [_, up] = gyro_look([0.0, -1.0, 0.0], Some(3), 0.1, 1.0);
        assert!(up < 0.0);
        // Held the other way round, the phone's axes are too.
        assert_eq!(
            gyro_look([1.0, 1.0, 0.0], Some(4), 0.1, 1.0),
            gyro_look([-1.0, -1.0, 0.0], Some(3), 0.1, 1.0)
        );
        // A higher speed turns further; no time, no turn; a roll alone turns nothing.
        let [fast, _] = gyro_look([-1.0, 0.0, 0.0], Some(3), 0.1, 3.5);
        assert!((fast - x * 3.5).abs() < 1e-9);
        assert_eq!(gyro_look([1.0, 1.0, 0.0], Some(3), 0.0, 2.0), [0.0, 0.0]);
        assert_eq!(gyro_look([0.0, 0.0, 5.0], Some(3), 0.1, 2.0), [0.0, 0.0]);
    }

    #[test]
    fn a_layout_code_survives_a_round_trip_and_junk_is_no_layout() {
        let hud = layout().hud(SIZE);
        let code = layout_code(&hud);
        assert!(code.starts_with(CODE_PREFIX) && !code.contains(char::is_whitespace));
        assert_eq!(parse_layout_code(&code, &hud), Some(hud.clone()));
        assert_eq!(parse_layout_code(&format!("{CODE_PREFIX}!!!"), &hud), None);
        // `{}`: no buttons.
        assert_eq!(parse_layout_code(&format!("{CODE_PREFIX}e30="), &hud), None);
        assert_eq!(parse_layout_code("hello", &hud), None);
    }
}
