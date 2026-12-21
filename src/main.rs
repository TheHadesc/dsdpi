#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod ink;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    window::run(std::env::args_os().any(|arg| arg == "--startup"));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("DSDPİ, Windows 10 ve 11 (x64) için geliştirilmiştir.");
}
