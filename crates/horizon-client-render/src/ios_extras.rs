//! Extra Settings (Ferrite): the iOS port's own settings, on their own Options page
//! (`options_ui::Page::IosExtras`, opened from the title). Kept in `ios-settings.txt` in the game
//! folder, apart from `options.txt`, so the game's own files stay as they are.
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const FILE: &str = "ios-settings.txt";

static LOADED: Once = Once::new();
static SAFE_AREA: AtomicBool = AtomicBool::new(false);
static OPACITY: AtomicU32 = AtomicU32::new(100);
static LOOK_SPEED: AtomicU32 = AtomicU32::new(100);
static KEEP_AWAKE: AtomicBool = AtomicBool::new(false);
static SPEED_TRADE: AtomicBool = AtomicBool::new(true);
static SPEED_RATE: AtomicU32 = AtomicU32::new(10);
static SPEED_TOGGLE: AtomicBool = AtomicBool::new(false);
static VIRTUAL_MOUSE: AtomicBool = AtomicBool::new(false);
static HEAT_GUARD: AtomicBool = AtomicBool::new(true);
static AUTO_SPRINT: AtomicBool = AtomicBool::new(false);
static BUTTON_LOCK: AtomicBool = AtomicBool::new(false);
static DPAD: AtomicBool = AtomicBool::new(false);
static BEDROCK: AtomicBool = AtomicBool::new(false);
static SCROLL_SPEED: AtomicU32 = AtomicU32::new(100);
static GYRO: AtomicU32 = AtomicU32::new(0);

/// The page's settings, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// The GUI (HUD, menus, buttons) inside the screen's safe area, clear of the Dynamic Island
    /// and the home indicator; backgrounds still fill the screen.
    SafeArea,
    /// How opaque the touch buttons are.
    Opacity,
    /// How far a finger turns the view.
    LookSpeed,
    /// The screen doesn't dim or lock while the game runs.
    KeepAwake,
    /// Speed Trade: a button right of a trade's result that keeps trading the selected offer.
    SpeedTrade,
    /// How many times a second Speed Trade trades.
    SpeedTradeRate,
    /// Speed Trade trades while its button is held, or from one tap to the next.
    SpeedTradeMode,
    /// In menus a finger moves a cursor, as on a trackpad, instead of tapping where it lands.
    VirtualMouse,
    /// When the phone runs hot, the frame rate, the world's resolution and the render distance
    /// step down until it cools.
    HeatGuard,
    /// The move stick pushed to its edge, forward, sprints (else only past the edge).
    AutoSprint,
    /// Only Hit and Use turn the view when their finger slides; the other buttons hold still.
    ButtonLock,
    /// The touch buttons: Ferrite's own, or Bedrock Edition's (its places; a tap or a hold on the
    /// world acts, the hotbar's slots are tapped).
    Controls,
    /// Moving with the floating stick, or with a fixed D-pad (Bedrock's classic controls).
    Movement,
    /// How far a swipe scrolls a menu.
    ScrollSpeed,
    /// Turning the phone turns the view (the gyroscope), off or at one of three speeds.
    GyroAim,
}

pub const ITEMS: [Item; 15] = [
    Item::SafeArea,
    Item::Opacity,
    Item::LookSpeed,
    Item::Controls,
    Item::Movement,
    Item::AutoSprint,
    Item::ButtonLock,
    Item::GyroAim,
    Item::VirtualMouse,
    Item::ScrollSpeed,
    Item::KeepAwake,
    Item::HeatGuard,
    Item::SpeedTrade,
    Item::SpeedTradeRate,
    Item::SpeedTradeMode,
];

const OPACITIES: [u32; 5] = [100, 75, 50, 35, 20];
const LOOK_SPEEDS: [u32; 7] = [50, 75, 100, 125, 150, 200, 300];
/// Speed Trade's trades a second: Normal, Fast, Instant (every game tick).
const SPEED_RATES: [u32; 3] = [4, 10, 20];
/// Scroll Speed, in percent of a finger's travel: Slow, Normal, Fast, Faster.
const SCROLL_SPEEDS: [u32; 4] = [60, 100, 160, 250];
/// Gyro Aim: Off, Low, Medium, High.
const GYRO_LEVELS: [u32; 4] = [0, 1, 2, 3];

fn load() {
    LOADED.call_once(|| {
        let Ok(text) = std::fs::read_to_string(FILE) else {
            return;
        };
        for line in text.lines() {
            let Some((key, value)) = line.trim_end_matches('\r').split_once(':') else {
                continue;
            };
            let number = || value.parse::<u32>().ok();
            match key {
                "safeArea" => SAFE_AREA.store(value == "true", Relaxed),
                "buttonOpacity" => {
                    if let Some(v) = number().filter(|v| OPACITIES.contains(v)) {
                        OPACITY.store(v, Relaxed);
                    }
                }
                "lookSpeed" => {
                    if let Some(v) = number().filter(|v| LOOK_SPEEDS.contains(v)) {
                        LOOK_SPEED.store(v, Relaxed);
                    }
                }
                "keepScreenOn" => KEEP_AWAKE.store(value == "true", Relaxed),
                "speedTrade" => SPEED_TRADE.store(value != "false", Relaxed),
                "speedTradeRate" => {
                    if let Some(v) = number().filter(|v| SPEED_RATES.contains(v)) {
                        SPEED_RATE.store(v, Relaxed);
                    }
                }
                "speedTradeMode" => SPEED_TOGGLE.store(value == "toggle", Relaxed),
                "virtualMouse" => VIRTUAL_MOUSE.store(value == "true", Relaxed),
                "heatGuard" => HEAT_GUARD.store(value != "false", Relaxed),
                "autoSprint" => AUTO_SPRINT.store(value == "true", Relaxed),
                "buttonLock" => BUTTON_LOCK.store(value == "true", Relaxed),
                "movement" => DPAD.store(value == "dpad", Relaxed),
                "controls" => BEDROCK.store(value == "bedrock", Relaxed),
                "scrollSpeed" => {
                    if let Some(v) = number().filter(|v| SCROLL_SPEEDS.contains(v)) {
                        SCROLL_SPEED.store(v, Relaxed);
                    }
                }
                "gyroAim" => {
                    if let Some(v) = number().filter(|v| GYRO_LEVELS.contains(v)) {
                        GYRO.store(v, Relaxed);
                    }
                }
                _ => {}
            }
        }
    });
}

fn save() {
    let text = format!(
        "safeArea:{}\nbuttonOpacity:{}\nlookSpeed:{}\nkeepScreenOn:{}\nspeedTrade:{}\nspeedTradeRate:{}\nspeedTradeMode:{}\nvirtualMouse:{}\nheatGuard:{}\nautoSprint:{}\nbuttonLock:{}\nmovement:{}\nscrollSpeed:{}\ngyroAim:{}\ncontrols:{}\n",
        SAFE_AREA.load(Relaxed),
        OPACITY.load(Relaxed),
        LOOK_SPEED.load(Relaxed),
        KEEP_AWAKE.load(Relaxed),
        SPEED_TRADE.load(Relaxed),
        SPEED_RATE.load(Relaxed),
        if SPEED_TOGGLE.load(Relaxed) { "toggle" } else { "hold" },
        VIRTUAL_MOUSE.load(Relaxed),
        HEAT_GUARD.load(Relaxed),
        AUTO_SPRINT.load(Relaxed),
        BUTTON_LOCK.load(Relaxed),
        if DPAD.load(Relaxed) { "dpad" } else { "stick" },
        SCROLL_SPEED.load(Relaxed),
        GYRO.load(Relaxed),
        if BEDROCK.load(Relaxed) { "bedrock" } else { "ferrite" },
    );
    if let Err(e) = std::fs::write(FILE, text) {
        log::warn!("Horizon: {FILE} could not be saved: {e}");
    }
}

/// Whether the GUI keeps to the safe area (`hud::SAFE_INSETS`).
pub fn safe_area() -> bool {
    load();
    SAFE_AREA.load(Relaxed)
}

/// The touch buttons' opacity, 0.2 to 1.
pub fn opacity() -> f32 {
    load();
    OPACITY.load(Relaxed) as f32 / 100.0
}

/// How far a finger turns the view, against the default.
pub fn look_speed() -> f32 {
    load();
    LOOK_SPEED.load(Relaxed) as f32 / 100.0
}

/// Whether the screen stays on while the game runs.
pub fn keep_awake() -> bool {
    load();
    KEEP_AWAKE.load(Relaxed)
}

/// Whether the trading screen has Speed Trade's button.
pub fn speed_trade() -> bool {
    load();
    SPEED_TRADE.load(Relaxed)
}

/// Speed Trade's trades a second.
pub fn speed_trade_rate() -> u32 {
    load();
    SPEED_RATE.load(Relaxed)
}

/// Whether Speed Trade's button is tapped on and off (else it trades while held).
pub fn speed_trade_toggle() -> bool {
    load();
    SPEED_TOGGLE.load(Relaxed)
}

/// Whether a finger moves a cursor in menus (a trackpad) instead of tapping where it lands.
pub fn virtual_mouse() -> bool {
    load();
    VIRTUAL_MOUSE.load(Relaxed)
}

/// Whether the quality steps down while the phone runs hot.
pub fn heat_guard() -> bool {
    load();
    HEAT_GUARD.load(Relaxed)
}

/// Whether the move stick sprints when pushed to its edge, forward.
pub fn auto_sprint() -> bool {
    load();
    AUTO_SPRINT.load(Relaxed)
}

/// Whether only Hit and Use turn the view when their finger slides.
pub fn button_lock() -> bool {
    load();
    BUTTON_LOCK.load(Relaxed)
}

/// Whether the player moves with the D-pad instead of the floating stick.
pub fn dpad() -> bool {
    load();
    DPAD.load(Relaxed)
}

/// Whether the touch buttons are Bedrock Edition's (else Ferrite's own).
pub fn bedrock() -> bool {
    load();
    BEDROCK.load(Relaxed)
}

/// How far a swipe scrolls a menu, against the default.
pub fn scroll_speed() -> f32 {
    load();
    SCROLL_SPEED.load(Relaxed) as f32 / 100.0
}

/// Gyro Aim's speed: 0 is off; else how many degrees the view turns for each the phone does.
pub fn gyro_aim() -> f32 {
    load();
    match GYRO.load(Relaxed) {
        1 => 1.0,
        2 => 2.0,
        3 => 3.5,
        _ => 0.0,
    }
}

fn scroll_name(speed: u32) -> &'static str {
    match speed {
        0..=79 => "Slow",
        80..=129 => "Normal",
        130..=199 => "Fast",
        _ => "Faster",
    }
}

fn gyro_name(level: u32) -> &'static str {
    match level {
        1 => "Low",
        2 => "Medium",
        3 => "High",
        _ => "OFF",
    }
}

fn rate_name(rate: u32) -> &'static str {
    match rate {
        0..=5 => "Normal",
        6..=15 => "Fast",
        _ => "Instant",
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "ON" } else { "OFF" }
}

/// The button's label.
pub fn label(item: Item) -> String {
    load();
    match item {
        Item::SafeArea => format!("Safe Area: {}", on_off(SAFE_AREA.load(Relaxed))),
        Item::Opacity => format!("Button Opacity: {}%", OPACITY.load(Relaxed)),
        Item::LookSpeed => format!("Touch Look Speed: {}%", LOOK_SPEED.load(Relaxed)),
        Item::KeepAwake => format!("Keep Screen On: {}", on_off(KEEP_AWAKE.load(Relaxed))),
        Item::SpeedTrade => format!("Speed Trade: {}", on_off(SPEED_TRADE.load(Relaxed))),
        Item::SpeedTradeRate => {
            let rate = SPEED_RATE.load(Relaxed);
            format!("Speed Trade Rate: {} ({rate}/s)", rate_name(rate))
        }
        Item::SpeedTradeMode => format!(
            "Speed Trade Mode: {}",
            if SPEED_TOGGLE.load(Relaxed) { "Tap on/off" } else { "Hold" }
        ),
        Item::VirtualMouse => format!("Virtual Mouse: {}", on_off(VIRTUAL_MOUSE.load(Relaxed))),
        Item::HeatGuard => format!("Heat Guard: {}", on_off(HEAT_GUARD.load(Relaxed))),
        Item::AutoSprint => format!("Auto Sprint: {}", on_off(AUTO_SPRINT.load(Relaxed))),
        Item::ButtonLock => format!("Button Lock: {}", on_off(BUTTON_LOCK.load(Relaxed))),
        Item::Controls => format!(
            "Controls: {}",
            if BEDROCK.load(Relaxed) { "Bedrock" } else { "Ferrite" }
        ),
        Item::Movement => format!(
            "Movement: {}",
            if DPAD.load(Relaxed) { "D-pad" } else { "Stick" }
        ),
        Item::ScrollSpeed => format!("Scroll Speed: {}", scroll_name(SCROLL_SPEED.load(Relaxed))),
        Item::GyroAim => format!("Gyro Aim: {}", gyro_name(GYRO.load(Relaxed))),
    }
}

/// What the setting does, under the buttons while one is hovered or last tapped.
pub fn help(item: Item) -> &'static str {
    match item {
        Item::SafeArea => "Keeps the HUD clear of the notch.",
        Item::Opacity => "How see-through buttons are.",
        Item::LookSpeed => "How far a finger turns the view.",
        Item::KeepAwake => "No dimming while Ferrite is open.",
        Item::SpeedTrade => "A trade button that repeats.",
        Item::SpeedTradeRate => "How fast Speed Trade trades.",
        Item::SpeedTradeMode => "Hold the button, or tap on/off.",
        Item::VirtualMouse => "A cursor you drag in menus.",
        Item::HeatGuard => "Eases off when the phone runs hot.",
        Item::AutoSprint => "Sprint with the stick pushed full.",
        Item::ButtonLock => "Only Hit and Use turn the view.",
        Item::Controls => "Ferrite's buttons or Bedrock's.",
        Item::Movement => "Floating stick or Bedrock D-pad.",
        Item::ScrollSpeed => "How far a swipe scrolls menus.",
        Item::GyroAim => "Tilt the phone to aim.",
    }
}

fn next(list: &[u32], now: u32, back: bool) -> u32 {
    let i = list.iter().position(|v| *v == now).unwrap_or(0);
    let n = list.len();
    list[if back { (i + n - 1) % n } else { (i + 1) % n }]
}

/// Moves the setting to its next value (`back`: the one before) and saves.
pub fn cycle(item: Item, back: bool) {
    load();
    match item {
        Item::SafeArea => {
            SAFE_AREA.fetch_xor(true, Relaxed);
        }
        Item::Opacity => OPACITY.store(next(&OPACITIES, OPACITY.load(Relaxed), back), Relaxed),
        Item::LookSpeed => {
            LOOK_SPEED.store(next(&LOOK_SPEEDS, LOOK_SPEED.load(Relaxed), back), Relaxed)
        }
        Item::KeepAwake => {
            KEEP_AWAKE.fetch_xor(true, Relaxed);
        }
        Item::SpeedTrade => {
            SPEED_TRADE.fetch_xor(true, Relaxed);
        }
        Item::SpeedTradeRate => {
            SPEED_RATE.store(next(&SPEED_RATES, SPEED_RATE.load(Relaxed), back), Relaxed)
        }
        Item::SpeedTradeMode => {
            SPEED_TOGGLE.fetch_xor(true, Relaxed);
        }
        Item::VirtualMouse => {
            VIRTUAL_MOUSE.fetch_xor(true, Relaxed);
        }
        Item::HeatGuard => {
            HEAT_GUARD.fetch_xor(true, Relaxed);
        }
        Item::AutoSprint => {
            AUTO_SPRINT.fetch_xor(true, Relaxed);
        }
        Item::ButtonLock => {
            BUTTON_LOCK.fetch_xor(true, Relaxed);
        }
        Item::Controls => {
            BEDROCK.fetch_xor(true, Relaxed);
        }
        Item::Movement => {
            DPAD.fetch_xor(true, Relaxed);
        }
        Item::ScrollSpeed => {
            SCROLL_SPEED.store(next(&SCROLL_SPEEDS, SCROLL_SPEED.load(Relaxed), back), Relaxed)
        }
        Item::GyroAim => GYRO.store(next(&GYRO_LEVELS, GYRO.load(Relaxed), back), Relaxed),
    }
    save();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_cycle_both_ways_and_wrap() {
        assert_eq!(next(&OPACITIES, 100, false), 75);
        assert_eq!(next(&OPACITIES, 20, false), 100);
        assert_eq!(next(&OPACITIES, 100, true), 20);
        assert_eq!(next(&LOOK_SPEEDS, 100, false), 125);
        // An unknown value starts from the first.
        assert_eq!(next(&LOOK_SPEEDS, 7, false), 75);
        assert_eq!(next(&SPEED_RATES, 20, false), 4);
        assert_eq!(next(&SCROLL_SPEEDS, 100, false), 160);
        assert_eq!(next(&GYRO_LEVELS, 3, false), 0);
        assert_eq!(next(&GYRO_LEVELS, 0, true), 3);
    }

    #[test]
    fn every_setting_has_a_label_and_a_short_help_line() {
        for item in ITEMS {
            assert!(!label(item).is_empty());
            // Two columns on a phone: each line fits one.
            assert!(help(item).len() <= 34, "{item:?}: {}", help(item));
        }
        assert_eq!(rate_name(4), "Normal");
        assert_eq!(rate_name(10), "Fast");
        assert_eq!(rate_name(20), "Instant");
        for speed in SCROLL_SPEEDS {
            assert_ne!(scroll_name(speed), "", "{speed}");
        }
        assert_eq!(scroll_name(100), "Normal");
        assert_eq!(gyro_name(0), "OFF");
        assert_eq!(gyro_name(2), "Medium");
        // Every label differs, so the launcher can tell them apart.
        let names: std::collections::HashSet<_> = SCROLL_SPEEDS.map(scroll_name).into();
        assert_eq!(names.len(), SCROLL_SPEEDS.len());
    }
}
