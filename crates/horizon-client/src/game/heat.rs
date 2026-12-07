//! Heat Guard (Extra Settings, on by default): when the phone runs hot (iOS's thermal state), the
//! frame rate, the world's resolution and the render distance step down, and come back a step at
//! a time once it has stayed cooler for a while. A hot phone slows its chips anyway; doing less
//! first keeps the frame rate even instead of sinking, and the phone cooler in the hand. Nothing
//! the player chose is changed or saved: these are caps on top of their settings.
use super::Game;
use horizon_client::text::Text;
use std::time::{Duration, Instant};

/// How long the phone stays cooler before one step comes back.
const COOL_FOR: Duration = Duration::from_secs(45);
/// How often the thermal state is read.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// How far the guard holds the game down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Level {
    /// The player's settings as they are.
    #[default]
    Off,
    /// iOS says "serious": the chips are being slowed.
    Warm,
    /// iOS says "critical": close to iOS stepping in itself.
    Hot,
}

/// What the phone reports, as far as the guard cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Heat {
    /// Nominal or fair.
    Cool,
    Serious,
    Critical,
}

#[derive(Default)]
pub(super) struct HeatGuard {
    level: Level,
    /// Since when the phone has been cooler than the level.
    cooler_since: Option<Instant>,
    /// When the state was last read.
    looked: Option<Instant>,
}

impl HeatGuard {
    /// Whether it is time to read the state again.
    fn due(&mut self, now: Instant) -> bool {
        if self
            .looked
            .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY)
        {
            return false;
        }
        self.looked = Some(now);
        true
    }

    /// One reading. The new level, when it changed: at once when the phone got hotter, a step
    /// at a time when it stayed cooler for `COOL_FOR`.
    pub(super) fn step(&mut self, heat: Heat, now: Instant) -> Option<Level> {
        let wanted = match heat {
            Heat::Cool => Level::Off,
            Heat::Serious => Level::Warm,
            Heat::Critical => Level::Hot,
        };
        if wanted >= self.level {
            self.cooler_since = None;
            if wanted == self.level {
                return None;
            }
            self.level = wanted;
            return Some(wanted);
        }
        let since = *self.cooler_since.get_or_insert(now);
        if now.saturating_duration_since(since) < COOL_FOR {
            return None;
        }
        self.level = match self.level {
            Level::Hot => Level::Warm,
            _ => Level::Off,
        };
        // The next step back waits as long again.
        self.cooler_since = (self.level != wanted).then_some(now);
        Some(self.level)
    }

    /// Lets go at once (Heat Guard turned off). Whether it held anything.
    fn clear(&mut self) -> bool {
        self.cooler_since = None;
        std::mem::take(&mut self.level) != Level::Off
    }

    /// The frame rate cap, if any.
    pub(super) fn fps_cap(&self) -> Option<i32> {
        match self.level {
            Level::Off => None,
            Level::Warm => Some(60),
            Level::Hot => Some(30),
        }
    }

    /// The world's resolution in use, in percent, for the player's `chosen`.
    pub(super) fn scale(&self, chosen: u32) -> u32 {
        let share = match self.level {
            Level::Off => return chosen,
            Level::Warm => 80,
            Level::Hot => 65,
        };
        (chosen * share / 100).max(50).min(chosen)
    }

    /// The render distance in use for `chosen` (already what memory allows).
    pub(super) fn distance(&self, chosen: i32) -> i32 {
        match self.level {
            Level::Off => chosen,
            Level::Warm => chosen.min(8),
            Level::Hot => chosen.min(6),
        }
    }
}

impl Game<'_> {
    /// Every tick while a world is open: the thermal state every two seconds.
    pub(super) fn tick_heat(&mut self) {
        let now = Instant::now();
        if !self.heat.due(now) {
            return;
        }
        if !horizon_client::ios_extras::heat_guard() {
            if self.heat.clear() {
                self.apply_heat(Level::Off, "Heat Guard is off: your settings are back.");
            }
            return;
        }
        let Some(heat) = thermal() else {
            return;
        };
        let Some(level) = self.heat.step(heat, now) else {
            return;
        };
        let said = match level {
            Level::Hot => {
                "The phone is very hot: frame rate, resolution and render distance are lowered \
                 for now (Heat Guard)."
            }
            Level::Warm => {
                "The phone is hot: frame rate, resolution and render distance are lowered for \
                 now (Heat Guard)."
            }
            Level::Off => "The phone has cooled down: your settings are back.",
        };
        self.apply_heat(level, said);
    }

    fn apply_heat(&mut self, level: Level, said: &str) {
        log::info!("Horizon: Heat Guard: {level:?}");
        self.apply_render_distance_in_use();
        if let Some(r) = self.renderer.as_mut() {
            let h = &self.settings.horizon;
            r.set_world_post(
                self.heat.scale(h.resolution_scale) as f32 / 100.0,
                h.fxaa,
                h.taa,
                h.upscaling.ratio(),
            );
        }
        self.system_message(Text::literal(said));
    }
}

/// The phone's thermal state; `None` where there is none to read.
fn thermal() -> Option<Heat> {
    #[cfg(target_os = "ios")]
    {
        use horizon_threads::ios_sensors::Thermal;
        Some(match horizon_threads::ios_sensors::thermal() {
            Thermal::Critical => Heat::Critical,
            Thermal::Serious => Heat::Serious,
            Thermal::Fair | Thermal::Nominal => Heat::Cool,
        })
    }
    #[cfg(not(target_os = "ios"))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_steps_down_at_once_and_back_up_slowly() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut g = HeatGuard::default();
        assert_eq!(g.step(Heat::Cool, at(0)), None);
        assert_eq!(g.step(Heat::Serious, at(2)), Some(Level::Warm));
        assert_eq!(g.step(Heat::Critical, at(4)), Some(Level::Hot));
        assert_eq!(g.fps_cap(), Some(30));
        // Cooler, but not for long enough.
        assert_eq!(g.step(Heat::Cool, at(6)), None);
        assert_eq!(g.step(Heat::Cool, at(40)), None);
        // A step at a time.
        assert_eq!(g.step(Heat::Cool, at(51)), Some(Level::Warm));
        assert_eq!(g.step(Heat::Cool, at(60)), None);
        assert_eq!(g.step(Heat::Cool, at(96)), Some(Level::Off));
        assert_eq!(g.step(Heat::Cool, at(200)), None);
        assert_eq!(g.fps_cap(), None);
    }

    #[test]
    fn heating_up_again_restarts_the_wait() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut g = HeatGuard::default();
        g.step(Heat::Serious, at(0));
        g.step(Heat::Cool, at(2));
        g.step(Heat::Serious, at(40));
        assert_eq!(g.step(Heat::Cool, at(50)), None);
        assert_eq!(g.step(Heat::Cool, at(94)), None);
        assert_eq!(g.step(Heat::Cool, at(96)), Some(Level::Off));
    }

    #[test]
    fn the_caps_never_raise_what_the_player_chose() {
        let mut g = HeatGuard::default();
        assert_eq!((g.scale(85), g.distance(12)), (85, 12));
        g.step(Heat::Serious, Instant::now());
        assert_eq!((g.scale(100), g.distance(12), g.fps_cap()), (80, 8, Some(60)));
        assert_eq!((g.scale(55), g.distance(4)), (50, 4));
        assert_eq!(g.scale(50), 50);
        g.step(Heat::Critical, Instant::now());
        assert_eq!((g.scale(100), g.distance(12)), (65, 6));
        assert!(g.clear());
        assert_eq!(g.scale(100), 100);
        assert!(!g.clear());
    }

    #[test]
    fn it_reads_every_two_seconds() {
        let start = Instant::now();
        let mut g = HeatGuard::default();
        assert!(g.due(start));
        assert!(!g.due(start + Duration::from_secs(1)));
        assert!(g.due(start + Duration::from_secs(2)));
    }
}
