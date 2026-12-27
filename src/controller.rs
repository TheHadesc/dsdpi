use std::time::{Duration, Instant};

use crate::engine::{self, Engine, Level, Motor, Profile};

pub struct Controller {
    engine: Option<Engine>,
    pub selected: Motor,
    pub started: Option<Instant>,
    pub startup: Option<Profile>,
    goodbye_level: Level,
    zapret_level: Level,
    pub error: Option<String>,
    pub stop_failed: bool,
    pub testing: bool,
    pub dns: crate::dns::Dns,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_levels_are_independent_and_switch_requires_an_explicit_action() {
        let active = Profile::new(Motor::GoodbyeDpi, Level::Full);
        let mut controller = Controller {
            engine: Some(Engine::mock_profile(active)),
            selected: Motor::GoodbyeDpi,
            started: None,
            startup: None,
            goodbye_level: Level::Full,
            zapret_level: Level::Full,
            error: None,
            stop_failed: false,
            testing: false,
            dns: Default::default(),
        };
        assert_eq!(controller.connection_label(), "Bağlantıyı durdur");
        controller.select_level(Level::Balanced);
        assert_eq!(controller.connection_label(), "Bu profile geç");
        assert_eq!(controller.active_profile(), Some(active));
        assert!(controller.engine.as_ref().unwrap().running().unwrap());
        controller.select(Motor::Zapret);
        controller.select_level(Level::Light);
        assert_eq!(controller.connection_label(), "Bu motora geç");
        controller.select(Motor::GoodbyeDpi);
        assert_eq!(controller.selected_profile().level, Level::Balanced);
        controller.select(Motor::Zapret);
        assert_eq!(controller.selected_profile().level, Level::Light);
        assert!(controller.stop());
        assert_eq!(controller.active_profile(), None);
    }

    #[test]
    fn poll_ignores_engine_while_testing() {
        let active = Profile::new(Motor::GoodbyeDpi, Level::Full);
        let mut controller = Controller {
            engine: Some(Engine::mock_profile(active)),
            selected: Motor::GoodbyeDpi,
            started: Instant::now().checked_sub(Duration::from_secs(2)),
            startup: None,
            goodbye_level: Level::Full,
            zapret_level: Level::Full,
            error: None,
            stop_failed: false,
            testing: true,
            dns: Default::default(),
        };
        assert!(!controller.poll());
        assert!(controller.started.is_some());
        assert_eq!(controller.active_profile(), Some(active));
        assert_eq!(controller.error, None);

        controller.testing = false;
        assert!(controller.poll());
        assert!(controller.started.is_none());
        assert!(controller.stop());
    }

    #[test]
    fn stop_failed_keeps_retry_label_and_toggle_does_not_start_other_profile() {
        let active = Profile::new(Motor::GoodbyeDpi, Level::Full);
        let mut controller = Controller {
            engine: Some(Engine::mock_profile(active)),
            selected: Motor::GoodbyeDpi,
            started: None,
            startup: None,
            goodbye_level: Level::Full,
            zapret_level: Level::Full,
            error: Some("stop failed".into()),
            stop_failed: true,
            testing: false,
            dns: Default::default(),
        };
        controller.select_level(Level::Balanced);
        assert_eq!(controller.connection_label(), "Durdurmayı yeniden dene");
        controller.select(Motor::Zapret);
        assert_eq!(controller.connection_label(), "Durdurmayı yeniden dene");

        controller.toggle();
        assert!(!controller.stop_failed);
        assert_eq!(controller.active_profile(), None);
        assert_eq!(controller.error, None);
    }
}

impl Controller {
    pub fn new(profile: Profile, prefer_launch_level: bool) -> Self {
        let mut controller = Self {
            engine: None,
            selected: profile.motor,
            started: None,
            startup: engine::startup_profile(),
            goodbye_level: Level::Full,
            zapret_level: Level::Full,
            error: None,
            stop_failed: false,
            testing: false,
            dns: Default::default(),
        };
        controller.dns.refresh();
        if let Some(startup) = controller.startup {
            controller.set_level(startup.motor, startup.level);
        }
        if prefer_launch_level {
            controller.set_level(profile.motor, profile.level);
        }
        controller
    }

    pub fn select(&mut self, motor: Motor) {
        self.selected = motor;
    }

    pub fn selected_profile(&self) -> Profile {
        Profile::new(
            self.selected,
            match self.selected {
                Motor::GoodbyeDpi => self.goodbye_level,
                Motor::Zapret => self.zapret_level,
            },
        )
    }

    pub fn select_level(&mut self, level: Level) {
        self.set_level(self.selected, level);
    }

    fn set_level(&mut self, motor: Motor, level: Level) {
        match motor {
            Motor::GoodbyeDpi => self.goodbye_level = level,
            Motor::Zapret => self.zapret_level = level,
        }
    }

    pub fn toggle_startup(&mut self) {
        let selected = self.selected_profile();
        let profile = (self.startup != Some(selected)).then_some(selected);
        match engine::set_startup(profile) {
            Ok(()) => {
                self.startup = profile;
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn connection_label(&self) -> &'static str {
        if self.stop_failed {
            "Durdurmayı yeniden dene"
        } else if self.active_profile() == Some(self.selected_profile()) {
            "Bağlantıyı durdur"
        } else if self.active() == Some(self.selected) {
            "Bu profile geç"
        } else if self.active().is_some() {
            "Bu motora geç"
        } else {
            "Bağlantıyı başlat"
        }
    }

    pub fn start(&mut self) {
        self.start_profile(self.selected_profile());
    }

    pub fn start_profile(&mut self, profile: Profile) {
        if self.engine.is_some() {
            return;
        }
        self.error = None;
        self.stop_failed = false;
        match Engine::start(profile) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.started = Some(Instant::now());
            }
            Err(error) => {
                self.error = Some(format!("{} başlatılamadı. {error}", profile.motor.name()))
            }
        }
    }

    pub fn toggle(&mut self) {
        let retry_stop = self.stop_failed;
        let was_selected = self.active_profile() == Some(self.selected_profile());
        if self.stop() && !was_selected && !retry_stop {
            self.start();
        }
    }

    pub fn active(&self) -> Option<Motor> {
        self.active_profile().map(|profile| profile.motor)
    }

    pub fn active_profile(&self) -> Option<Profile> {
        self.engine.as_ref().map(|engine| engine.profile)
    }

    pub fn profile_running(&self, profile: Profile) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| engine.profile == profile && engine.running().unwrap_or(false))
    }

    pub fn stop(&mut self) -> bool {
        let result = self
            .engine
            .as_ref()
            .map(|engine| (engine.profile.motor, engine.stop()));
        if let Some((motor, Err(error))) = result {
            self.started = None;
            self.stop_failed = true;
            self.error = Some(format!(
                "{} durdurulamadı. Tekrar deneyin. {error}",
                motor.name()
            ));
            return false;
        }
        self.engine = None;
        self.started = None;
        self.error = None;
        self.stop_failed = false;
        true
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = self.dns.poll();
        if self.testing || self.stop_failed {
            return changed;
        }
        if let Some(engine) = self.engine.as_ref() {
            match engine.running() {
                Ok(true) => {
                    if self
                        .started
                        .is_some_and(|time| time.elapsed() >= Duration::from_millis(900))
                    {
                        self.started = None;
                        changed = true;
                    }
                }
                result => {
                    let motor = engine.profile.motor;
                    let message = match result {
                        Err(error) => format!("Motor durumu okunamadı. {error}"),
                        _ => format!(
                            "{} kapandı. Sürücü veya güvenlik yazılımı ayarlarını kontrol edin.",
                            motor.name()
                        ),
                    };
                    if self.stop() {
                        self.error = Some(message);
                    }
                    changed = true;
                }
            }
        }
        changed
    }
}
