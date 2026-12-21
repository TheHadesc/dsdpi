use std::time::{Duration, Instant};

use crate::engine::{self, Engine, Motor};

pub struct Controller {
    engine: Option<Engine>,
    pub selected: Motor,
    pub started: Option<Instant>,
    pub startup: Option<Motor>,
    pub error: Option<String>,
    pub stop_failed: bool,
}

impl Controller {
    pub fn new(motor: Motor) -> Self {
        Self {
            engine: None,
            selected: motor,
            started: None,
            startup: engine::startup_motor(),
            error: None,
            stop_failed: false,
        }
    }

    pub fn select(&mut self, motor: Motor) {
        self.selected = motor;
    }

    pub fn toggle_startup(&mut self) {
        let motor = (self.startup != Some(self.selected)).then_some(self.selected);
        match engine::set_startup(motor) {
            Ok(()) => {
                self.startup = motor;
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn connection_label(&self) -> &'static str {
        if self.active() == Some(self.selected) {
            if self.stop_failed {
                "Durdurmayı yeniden dene"
            } else {
                "Bağlantıyı durdur"
            }
        } else if self.active().is_some() {
            "Bu motora geç"
        } else {
            "Bağlantıyı başlat"
        }
    }

    pub fn start(&mut self) {
        if self.engine.is_some() {
            return;
        }
        self.error = None;
        self.stop_failed = false;
        match Engine::start(self.selected) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.started = Some(Instant::now());
            }
            Err(error) => {
                self.error = Some(format!("{} başlatılamadı. {error}", self.selected.name()))
            }
        }
    }

    pub fn toggle(&mut self) {
        let was_selected = self.active() == Some(self.selected);
        if self.stop() && !was_selected {
            self.start();
        }
    }

    pub fn active(&self) -> Option<Motor> {
        self.engine.as_ref().map(|engine| engine.motor)
    }

    pub fn stop(&mut self) -> bool {
        let result = self
            .engine
            .as_ref()
            .map(|engine| (engine.motor, engine.stop()));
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
        if self.stop_failed {
            return false;
        }
        if let Some(engine) = self.engine.as_ref() {
            match engine.running() {
                Ok(true) => {
                    if self
                        .started
                        .is_some_and(|time| time.elapsed() >= Duration::from_millis(900))
                    {
                        self.started = None;
                        return true;
                    }
                }
                result => {
                    let motor = engine.motor;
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
                    return true;
                }
            }
        }
        false
    }
}
