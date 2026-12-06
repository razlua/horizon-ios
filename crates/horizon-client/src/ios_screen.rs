//! iOS: the screen shown before the game starts (game/ios_boot.rs): the first start's unpacking
//! of the resources, the account picker and the Microsoft sign-in. Drawn like `no_resources`,
//! with the bundled fonts, so it shows before any of Minecraft's files are there.
use crate::ui_theme::{Face, Ui, color};

/// What a tap on the screen does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Open Microsoft's page with the code filled in.
    OpenLink,
    /// Ask Microsoft for a new code.
    Retry,
    /// Start without an account.
    Offline,
    /// Play as the saved account at this index.
    Play(usize),
    /// Sign another Microsoft account in.
    AddAccount,
    /// The account buttons remove instead of playing (and back).
    RemoveMode,
    /// Forget the saved account at this index.
    Remove(usize),
    /// Back to the account list.
    Back,
    /// Start the game files' download again (it goes on where it stopped).
    RetrySetup,
    /// Type a new offline name.
    ChangeName,
    /// Play offline with the name shown.
    PlayOffline,
    /// Open the newer build's download page.
    GetUpdate,
}

/// What the SwiftUI launcher (packaging/ios/swift) sent: one of this screen's actions, or the
/// offline name typed in its text field, to play with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherAction {
    Screen(Action),
    OfflineName(String),
    /// A setting from the launcher's Settings tab: `set:<key>=<value>`.
    Setting { key: String, value: String },
    /// The Refresh tab's Check: what a new signature would be.
    SignerCheck,
    /// The Refresh tab's Sign out of the Apple ID.
    SignerSignOut,
    /// The Refresh tab's Test connection: reach the iPhone's installer (LocalDevVPN, pairing file).
    SignerTest,
    /// The Refresh tab's Refresh now: sign Ferrite again and install it over itself.
    SignerRefresh,
    /// The update banner's Update in Ferrite: the newer release signed and installed over this app.
    SelfUpdate,
    /// More, then Close Ferrite: the app ends (the launcher shows before any world opens).
    Close,
    /// The Play tab's card about the last run ending while playing, dismissed.
    CrashDismiss,
    /// Profiles: choose one (empty: Default), make one (chosen too), delete one.
    Instance(String),
    InstanceNew(String),
    InstanceDelete(String),
    /// The skin changer's Upload: the PNG the launcher saved (`.skin-upload.png` in the game
    /// folder) as the skin of the saved account at `index`, on the slim or the classic model.
    SkinUpload { index: usize, slim: bool },
    /// The Mods tab: mod `id` (built in, or a content mod in `horizon-mods`) turned on or off.
    Mod { id: String, on: bool },
    /// The Mods tab's Turn all off: every built-in mod off.
    ModsAllOff,
    /// The Mods tab added or removed files (Files import, Delete): list them again.
    ModsRescan,
}

/// The width and height of a PNG, from its header. None for anything else.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((number(16), number(20)))
}

/// Whether a PNG of this size is a Minecraft skin: 64 x 64, or the old 64 x 32.
pub fn is_skin_size(size: (u32, u32)) -> bool {
    matches!(size, (64, 64) | (64, 32))
}

/// The launcher's action text (`play:0`, `add_account`, `offline_name:Steve`, ...). None for one
/// this build doesn't know.
pub fn parse_launcher_action(text: &str) -> Option<LauncherAction> {
    let (word, arg) = match text.split_once(':') {
        Some((word, arg)) => (word, Some(arg)),
        None => (text, None),
    };
    let index = || arg?.parse::<usize>().ok();
    let action = match word {
        "open_link" => Action::OpenLink,
        "retry" => Action::Retry,
        "offline" => Action::Offline,
        "play" => Action::Play(index()?),
        "add_account" => Action::AddAccount,
        "remove_mode" => Action::RemoveMode,
        "remove" => Action::Remove(index()?),
        "back" => Action::Back,
        "retry_setup" => Action::RetrySetup,
        "get_update" => Action::GetUpdate,
        "offline_name" => return Some(LauncherAction::OfflineName(arg?.to_owned())),
        "signer_check" => return Some(LauncherAction::SignerCheck),
        "signer_sign_out" => return Some(LauncherAction::SignerSignOut),
        "signer_test" => return Some(LauncherAction::SignerTest),
        "signer_refresh" => return Some(LauncherAction::SignerRefresh),
        "self_update" => return Some(LauncherAction::SelfUpdate),
        "close" => return Some(LauncherAction::Close),
        "crash_dismiss" => return Some(LauncherAction::CrashDismiss),
        "instance" => return Some(LauncherAction::Instance(arg.unwrap_or("").to_owned())),
        "instance_new" => return Some(LauncherAction::InstanceNew(arg?.to_owned())),
        "instance_delete" => return Some(LauncherAction::InstanceDelete(arg?.to_owned())),
        "skin_upload" => {
            let (index, model) = arg?.split_once(':')?;
            let slim = match model {
                "slim" => true,
                "classic" => false,
                _ => return None,
            };
            return Some(LauncherAction::SkinUpload {
                index: index.parse().ok()?,
                slim,
            });
        }
        "mod" => {
            let (id, on) = arg?.split_once('=')?;
            let on = match on {
                "on" => true,
                "off" => false,
                _ => return None,
            };
            // Mod ids are `[a-z0-9_]`: nothing else reaches horizon-mods.txt.
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
                return None;
            }
            return Some(LauncherAction::Mod { id: id.to_owned(), on });
        }
        "mods_all_off" => return Some(LauncherAction::ModsAllOff),
        "mods_rescan" => return Some(LauncherAction::ModsRescan),
        "set" => {
            let (key, value) = arg?.split_once('=')?;
            return Some(LauncherAction::Setting {
                key: key.to_owned(),
                value: value.to_owned(),
            });
        }
        _ => return None,
    };
    Some(LauncherAction::Screen(action))
}

#[cfg(test)]
mod launcher_tests {
    use super::*;

    #[test]
    fn the_launcher_s_actions_are_the_screen_s() {
        let screen = |a| Some(LauncherAction::Screen(a));
        assert_eq!(parse_launcher_action("play:2"), screen(Action::Play(2)));
        assert_eq!(parse_launcher_action("remove:0"), screen(Action::Remove(0)));
        assert_eq!(parse_launcher_action("add_account"), screen(Action::AddAccount));
        assert_eq!(parse_launcher_action("get_update"), screen(Action::GetUpdate));
        assert_eq!(
            parse_launcher_action("offline_name:Steve_1"),
            Some(LauncherAction::OfflineName("Steve_1".into()))
        );
        assert_eq!(
            parse_launcher_action("set:render_distance=16"),
            Some(LauncherAction::Setting { key: "render_distance".into(), value: "16".into() })
        );
        assert_eq!(parse_launcher_action("set:render_distance"), None);
        assert_eq!(parse_launcher_action("signer_check"), Some(LauncherAction::SignerCheck));
        assert_eq!(parse_launcher_action("signer_test"), Some(LauncherAction::SignerTest));
        assert_eq!(parse_launcher_action("signer_refresh"), Some(LauncherAction::SignerRefresh));
        assert_eq!(parse_launcher_action("close"), Some(LauncherAction::Close));
        assert_eq!(parse_launcher_action("self_update"), Some(LauncherAction::SelfUpdate));
        assert_eq!(parse_launcher_action("crash_dismiss"), Some(LauncherAction::CrashDismiss));
        assert_eq!(parse_launcher_action("instance:PvP"), Some(LauncherAction::Instance("PvP".into())));
        assert_eq!(parse_launcher_action("instance:"), Some(LauncherAction::Instance(String::new())));
        assert_eq!(parse_launcher_action("instance_new:Survival 2"), Some(LauncherAction::InstanceNew("Survival 2".into())));
        assert_eq!(parse_launcher_action("instance_delete"), None);
        assert_eq!(parse_launcher_action("play"), None);
        assert_eq!(parse_launcher_action("play:x"), None);
        assert_eq!(parse_launcher_action("fly"), None);
        assert_eq!(parse_launcher_action("mod:appleskin=on"), Some(LauncherAction::Mod { id: "appleskin".into(), on: true }));
        assert_eq!(parse_launcher_action("mod:coords_hud=off"), Some(LauncherAction::Mod { id: "coords_hud".into(), on: false }));
        assert_eq!(parse_launcher_action("mod:appleskin=maybe"), None);
        assert_eq!(parse_launcher_action("mod:a.b=on"), None);
        assert_eq!(parse_launcher_action("mod:x\nmod.y=on"), None);
        assert_eq!(parse_launcher_action("mods_all_off"), Some(LauncherAction::ModsAllOff));
        assert_eq!(parse_launcher_action("mods_rescan"), Some(LauncherAction::ModsRescan));
    }

    #[test]
    fn a_skin_upload_names_the_account_and_the_model() {
        assert_eq!(
            parse_launcher_action("skin_upload:1:slim"),
            Some(LauncherAction::SkinUpload { index: 1, slim: true })
        );
        assert_eq!(
            parse_launcher_action("skin_upload:0:classic"),
            Some(LauncherAction::SkinUpload { index: 0, slim: false })
        );
        assert_eq!(parse_launcher_action("skin_upload:0:wide"), None);
        assert_eq!(parse_launcher_action("skin_upload:x:slim"), None);
        assert_eq!(parse_launcher_action("skin_upload:2"), None);
    }

    #[test]
    fn a_skin_is_a_png_of_64_by_64_or_64_by_32() {
        let png = |w: u32, h: u32| {
            let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            bytes.extend_from_slice(&w.to_be_bytes());
            bytes.extend_from_slice(&h.to_be_bytes());
            bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
            bytes
        };
        assert_eq!(png_size(&png(64, 64)), Some((64, 64)));
        assert!(is_skin_size(png_size(&png(64, 32)).unwrap()));
        assert!(!is_skin_size(png_size(&png(128, 128)).unwrap()));
        assert_eq!(png_size(b"GIF89a not a png at all......"), None);
        assert_eq!(png_size(&[0x89, b'P']), None);
    }
}

/// How a button looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// The accent colour: what the screen is for.
    Primary,
    #[default]
    Plain,
    /// Removing something.
    Danger,
}

/// What the screen says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub title: String,
    pub lines: Vec<String>,
    /// Shown large: the code to enter.
    pub code: Option<String>,
    /// Shown below the text, muted: what is going on in the background.
    pub status: Option<String>,
    /// The unpacking's progress, 0 to 1, as a bar under the status.
    pub progress: Option<f32>,
    pub buttons: Vec<(String, Action, Look)>,
}

const COLUMN: f32 = 640.0;
const TITLE_SIZE: f32 = horizon_theme::TITLE.px;
const TITLE_LINE: f32 = 40.0;
const BODY: f32 = horizon_theme::BODY.px;
const LINE: f32 = 24.0;
const CODE_SIZE: f32 = 44.0;
const CODE_LINE: f32 = 60.0;
const BUTTON_TEXT: f32 = horizon_theme::UI.px;
const CONTROL: f32 = horizon_theme::CONTROL_LARGE;
const GAP: f32 = 12.0;
const BAR: f32 = 8.0;

struct Placed {
    x: f32,
    y: f32,
    width: f32,
    lines: Vec<String>,
    buttons: Vec<(f32, f32, f32, usize)>,
    /// Where the status line goes.
    status_y: f32,
}

impl Screen {
    fn place(&self, ui: &Ui) -> Placed {
        let width = COLUMN.min(ui.w - 64.0).max(160.0);
        let x = ((ui.w - width) / 2.0).round();
        let lines: Vec<String> = self
            .lines
            .iter()
            .flat_map(|l| wrap(ui, Face::Regular, BODY, l, width))
            .collect();
        // The buttons in rows that fit the column.
        let mut rows: Vec<Vec<(f32, usize)>> = Vec::new();
        let mut row_w = 0.0;
        for (i, (label, _, _)) in self.buttons.iter().enumerate() {
            let w = (ui.measure(Face::Medium, BUTTON_TEXT, label) + 48.0).round();
            if rows.is_empty() || row_w + GAP + w > width {
                rows.push(Vec::new());
                row_w = w;
            } else {
                row_w += GAP + w;
            }
            if let Some(row) = rows.last_mut() {
                row.push((w, i));
            }
        }
        let code_h = if self.code.is_some() { CODE_LINE + 8.0 } else { 0.0 };
        let buttons_h = if rows.is_empty() {
            0.0
        } else {
            24.0 + rows.len() as f32 * CONTROL + (rows.len() - 1) as f32 * GAP
        };
        let status_h = if self.status.is_some() { 16.0 + LINE } else { 0.0 }
            + if self.progress.is_some() { 12.0 + BAR } else { 0.0 };
        let height = TITLE_LINE + 16.0 + lines.len() as f32 * LINE + code_h + buttons_h + status_h;
        let y = ((ui.h - height) / 2.0).max(16.0).round();
        let mut by = y + TITLE_LINE + 16.0 + lines.len() as f32 * LINE + code_h + 24.0;
        let mut buttons = Vec::new();
        for row in &rows {
            let mut bx = x;
            for &(w, i) in row {
                buttons.push((bx, by, w, i));
                bx += w + GAP;
            }
            by += CONTROL + GAP;
        }
        let status_y = if rows.is_empty() {
            y + TITLE_LINE + 16.0 + lines.len() as f32 * LINE + code_h + 16.0
        } else {
            by - GAP + 16.0
        };
        Placed {
            x,
            y,
            width,
            lines,
            buttons,
            status_y,
        }
    }

    pub fn draw(&self, ui: &mut Ui) {
        let placed = self.place(ui);
        ui.rounded(0.0, 0.0, ui.w, ui.h, 0.0, color::BG);
        let mut y = placed.y;
        ui.text_line(
            Face::Medium,
            TITLE_SIZE,
            TITLE_LINE,
            placed.x,
            y,
            color::TEXT,
            &self.title,
        );
        y += TITLE_LINE + 16.0;
        for line in &placed.lines {
            ui.text_line(Face::Regular, BODY, LINE, placed.x, y, color::TEXT, line);
            y += LINE;
        }
        if let Some(code) = &self.code {
            y += 8.0;
            ui.text_line(Face::Medium, CODE_SIZE, CODE_LINE, placed.x, y, color::ACCENT, code);
        }
        for &(bx, by, w, i) in &placed.buttons {
            let (label, _, look) = &self.buttons[i];
            let hovered = inside(ui.cursor, bx, by, w);
            let (plate, ink) = match (look, hovered) {
                (Look::Primary, false) => (color::ACCENT, color::ON_ACCENT),
                (Look::Primary, true) => {
                    (color::with_alpha(color::ACCENT, 0.85), color::ON_ACCENT)
                }
                (Look::Danger, _) => (color::hex(0xC83C3C, 235), color::TEXT),
                (Look::Plain, false) => (color::RAISED, color::TEXT),
                (Look::Plain, true) => (color::HOVER, color::TEXT),
            };
            ui.rounded(bx, by, w, CONTROL, CONTROL / 2.0, plate);
            let lw = ui.measure(Face::Medium, BUTTON_TEXT, label);
            let lx = bx + ((w - lw) / 2.0).round();
            ui.text_line(Face::Medium, BUTTON_TEXT, CONTROL, lx, by, ink, label);
        }
        let mut sy = placed.status_y;
        if let Some(status) = &self.status {
            for line in wrap(ui, Face::Regular, BODY, status, placed.width) {
                ui.text_line(Face::Regular, BODY, LINE, placed.x, sy, color::MUTED, &line);
                sy += LINE;
            }
        }
        if let Some(progress) = self.progress {
            sy += 12.0;
            ui.rounded(placed.x, sy, placed.width, BAR, BAR / 2.0, color::RAISED);
            let filled = (placed.width * progress.clamp(0.0, 1.0)).max(BAR);
            ui.rounded(placed.x, sy, filled, BAR, BAR / 2.0, color::ACCENT);
        }
    }

    /// The button under the cursor (`ui.cursor`, in dp), if any.
    pub fn click(&self, ui: &Ui) -> Option<Action> {
        self.place(ui)
            .buttons
            .iter()
            .find(|b| inside(ui.cursor, b.0, b.1, b.2))
            .map(|b| self.buttons[b.3].1)
    }
}

fn inside((cx, cy): (f32, f32), x: f32, y: f32, w: f32) -> bool {
    cx >= x && cx < x + w && cy >= y && cy < y + CONTROL
}

/// `text` broken at spaces into lines no wider than `width` dp.
fn wrap(ui: &Ui, face: Face, size: f32, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && ui.measure(face, size, &candidate) > width {
            lines.push(std::mem::take(&mut line));
            line = word.to_owned();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
