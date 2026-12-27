use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui::AsyncApp;
use reqwest::Url;

use crate::{
    controller::Controller,
    engine::{Level, Motor, Profile},
    probe, window,
};

pub enum Outcome {
    AlreadyReachable,
    Found(Profile),
    NoMatch,
    Cancelled,
}

fn interrupted(cancel: &Cell<bool>) -> bool {
    cancel.get() || !window::accepting_actions()
}

async fn reachable_twice(cx: &AsyncApp, url: &Url, cancel: &Cell<bool>) -> Result<bool, String> {
    for _ in 0..2 {
        if interrupted(cancel) {
            return Ok(false);
        }
        let url = url.clone();
        if !cx
            .background_executor()
            .spawn(async move { probe::reachable(&url) })
            .await?
        {
            return Ok(false);
        }
    }
    Ok(!interrupted(cancel))
}

async fn try_profiles(
    cx: &AsyncApp,
    controller: &RefCell<Controller>,
    url: &Url,
    motor: Motor,
    cancel: &Cell<bool>,
) -> Result<Outcome, String> {
    if reachable_twice(cx, url, cancel).await? {
        return Ok(Outcome::AlreadyReachable);
    }
    for level in Level::ALL.into_iter().rev() {
        if interrupted(cancel) {
            return Ok(Outcome::Cancelled);
        }
        let profile = Profile::new(motor, level);
        controller.borrow_mut().start_profile(profile);
        cx.background_executor()
            .timer(Duration::from_millis(600))
            .await;
        if interrupted(cancel) {
            return Ok(Outcome::Cancelled);
        }
        if !controller.borrow().profile_running(profile) {
            return Err("Test motoru başlatılamadı veya kapandı.".into());
        }
        while controller.borrow().dns.pending() {
            if interrupted(cancel) {
                return Ok(Outcome::Cancelled);
            }
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
        }
        if controller.borrow().dns.failure.is_some() || controller.borrow().dns.restore_failed {
            return Err("Cloudflare DoH kullanılamıyor. DNS ayarlarını kontrol edin.".into());
        }
        let reachable = reachable_twice(cx, url, cancel).await?;
        if interrupted(cancel) {
            return Ok(Outcome::Cancelled);
        }
        if reachable && controller.borrow().profile_running(profile) {
            return Ok(Outcome::Found(profile));
        }
        if !controller.borrow_mut().stop() {
            return Err("Test motoru durdurulamadı.".into());
        }
    }
    Ok(Outcome::NoMatch)
}

pub async fn run(
    cx: &AsyncApp,
    controller: Rc<RefCell<Controller>>,
    url: Url,
    motor: Motor,
    cancel: Rc<Cell<bool>>,
) -> Result<Outcome, String> {
    if interrupted(&cancel) {
        return Ok(Outcome::Cancelled);
    }
    let previous = controller.borrow().active_profile();
    if previous.is_some() && !controller.borrow_mut().stop() {
        return Err("Mevcut motor durdurulamadı.".into());
    }

    let result = try_profiles(cx, &controller, &url, motor, &cancel).await;
    if !window::accepting_actions() {
        return Ok(Outcome::Cancelled);
    }
    let mut controller = controller.borrow_mut();
    if controller.stop_failed || !controller.stop() {
        return Err("Test motoru durdurulamadı. Önceki bağlantı geri yüklenemedi.".into());
    }
    if let Some(previous) = previous {
        controller.start_profile(previous);
        if !controller.profile_running(previous) {
            return Err("Önceki bağlantı yeniden başlatılamadı.".into());
        }
    }
    result
}
