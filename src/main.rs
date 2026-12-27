#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod address;

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod diagnostics;
#[cfg(windows)]
mod dns;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod install_update;
#[cfg(windows)]
mod preferences;
#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod profile_test;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args_os()
        .filter_map(|arg| arg.into_string().ok())
        .collect();
    let startup = args.iter().any(|arg| arg == "--startup");
    let explicit_level = args.iter().any(|arg| arg.starts_with("--profile="));
    let profile = engine::Profile::from_args(&args);
    window::run(startup, profile, explicit_level);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("DSDPİ, Windows 10 ve 11 (x64) için geliştirilmiştir.");
}
