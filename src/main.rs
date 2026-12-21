#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod install_update;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    let startup = std::env::args_os().any(|arg| arg == "--startup");
    let motor = if std::env::args_os().any(|arg| arg == "--engine=zapret") {
        engine::Motor::Zapret
    } else {
        engine::Motor::GoodbyeDpi
    };
    window::run(startup, motor);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("DSDPİ, Windows 10 ve 11 (x64) için geliştirilmiştir.");
}
