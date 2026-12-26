use std::{
    cell::{Cell, RefCell},
    f32::consts::TAU,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt as _, Background, Bounds, BoxShadow, ColorSpace, Context, Entity,
    FocusHandle, FontWeight, ImageSource, IntoElement, KeyDownEvent, ObjectFit, PathBuilder,
    Pixels, Render, RenderImage, Rgba, Role, Toggled, Window, canvas, div, img, linear_color_stop,
    linear_gradient, point, prelude::*, px, quad, relative, rgb, rgba,
};
use smallvec::SmallVec;

use crate::{
    address::Address,
    controller::Controller,
    engine::{Level, Motor, Profile},
    install_update::PreparedUpdate,
    probe,
    profile_test::{self, Outcome},
    update::{self, Release},
};

const LOGO_PNG: &[u8] = include_bytes!("../assets/dsdpi-logo.png");
const TEXT_HEX: u32 = 0xf2f5fa;
const MUTED_HEX: u32 = 0xa4aebb;
const MINT_HEX: u32 = 0x83e8d4;
const RED_HEX: u32 = 0xffa4af;
const BORDER: u32 = 0xffffff1d;
const FOCUS: u32 = 0x9cecdf;
const TRANSITION: Duration = Duration::from_millis(240);
const INK_CYCLE: Duration = Duration::from_secs(32);
const INK_MAX_FPS: f32 = 24.0;
const INK_STATIC_DELTA: f32 = 0.14;

// Retarget from the current interpolated value so rapid clicks never snap.
struct Transition {
    from: f32,
    to: f32,
    changed: Instant,
}

impl Transition {
    fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            changed: Instant::now(),
        }
    }

    fn read(&mut self, target: bool, now: Instant, reduced: bool, animating: &mut bool) -> f32 {
        let target = if target { 1.0 } else { 0.0 };
        let sample = |state: &Self| {
            let time = (now.duration_since(state.changed).as_secs_f32() / TRANSITION.as_secs_f32())
                .min(1.0);
            let eased = time * time * (3.0 - 2.0 * time);
            state.from + (state.to - state.from) * eased
        };
        if reduced {
            self.from = target;
            self.to = target;
            return target;
        }
        if self.to != target {
            self.from = sample(self);
            self.to = target;
            self.changed = now;
        }
        *animating |= self.from != self.to && now.duration_since(self.changed) < TRANSITION;
        sample(self)
    }
}

fn mix(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    Rgba {
        r: from.r + (to.r - from.r) * amount,
        g: from.g + (to.g - from.g) * amount,
        b: from.b + (to.b - from.b) * amount,
        a: from.a + (to.a - from.a) * amount,
    }
}

fn gradient(top: Rgba, bottom: Rgba) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(top, 0.0),
        linear_color_stop(bottom, 1.0),
    )
    .color_space(ColorSpace::Oklab)
}

fn glass_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(7.), rgba(0x00000046).into()).blur_radius(px(20.)),
        BoxShadow::new(px(0.), px(1.), rgba(0xffffff28).into())
            .blur_radius(px(1.))
            .inset(),
        BoxShadow::new(px(0.), px(-1.), rgba(0x00000044).into())
            .blur_radius(px(2.))
            .inset(),
    ]
}

fn glass_panel() -> gpui::Div {
    div()
        .flex_shrink_0()
        .rounded(px(25.))
        .border_1()
        .border_color(rgba(BORDER))
        .bg(gradient(rgba(0x27272791), rgba(0x101010b5)))
        .shadow(glass_shadow())
}
fn logo_image() -> Option<Arc<RenderImage>> {
    static LOGO: OnceLock<Option<Arc<RenderImage>>> = OnceLock::new();
    LOGO.get_or_init(|| {
        let mut rgba_image = image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
            .ok()?
            .into_rgba8();
        for pixel in rgba_image.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new(SmallVec::from_elem(
            image::Frame::new(rgba_image),
            1,
        ))))
    })
    .clone()
}

pub struct Dashboard {
    controller: Rc<RefCell<Controller>>,
    logo: Option<Arc<RenderImage>>,
    goodbye_tab_focus: FocusHandle,
    zapret_tab_focus: FocusHandle,
    profile_focus: [FocusHandle; 3],
    primary_focus: FocusHandle,
    startup_focus: FocusHandle,
    update_focus: FocusHandle,
    profile_test_focus: FocusHandle,
    recommendation_focus: FocusHandle,
    profile_address: Entity<Address>,
    profile_test_cancel: Option<Rc<Cell<bool>>>,
    profile_test_status: String,
    recommended: Option<Profile>,
    update_status: UpdateStatus,
    tab_slide: Transition,
    power_glow: Transition,
    startup_slide: Transition,
    action_hover: Transition,
    switch_hover: Transition,
    tab_hover: [Transition; 2],
    hovering_action: bool,
    hovering_switch: bool,
    hovering_tab: [bool; 2],
}

enum UpdateStatus {
    Checking,
    Current,
    Available(Release),
    Downloading,
    Failed(String),
}

impl Dashboard {
    pub fn new(
        controller: Rc<RefCell<Controller>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let goodbye_tab_focus = cx.focus_handle().tab_index(1).tab_stop(true);
        let zapret_tab_focus = cx.focus_handle().tab_index(2).tab_stop(true);
        let profile_focus =
            [3, 4, 5].map(|index| cx.focus_handle().tab_index(index).tab_stop(true));
        let address_focus = cx.focus_handle().tab_index(6).tab_stop(true);
        let profile_address = cx.new(|_| Address::new(address_focus));
        let profile_test_focus = cx.focus_handle().tab_index(7).tab_stop(true);
        let recommendation_focus = cx.focus_handle().tab_index(8).tab_stop(true);
        let primary_focus = cx.focus_handle().tab_index(9).tab_stop(true);
        let startup_focus = cx.focus_handle().tab_index(10).tab_stop(true);
        let update_focus = cx.focus_handle().tab_index(11).tab_stop(true);
        let selected = controller.borrow().selected;
        let startup = controller.borrow().startup == Some(controller.borrow().selected_profile());
        window.focus(
            if selected == Motor::Zapret {
                &zapret_tab_focus
            } else {
                &goodbye_tab_focus
            },
            cx,
        );

        let this = cx.entity().downgrade();
        window
            .observe_window_visibility(move |_visibility, _window, cx| {
                if let Some(dashboard) = this.upgrade() {
                    dashboard.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();

        let mut dashboard = Self {
            controller,
            logo: logo_image(),
            goodbye_tab_focus,
            zapret_tab_focus,
            profile_focus,
            primary_focus,
            startup_focus,
            update_focus,
            profile_test_focus,
            recommendation_focus,
            profile_address,
            profile_test_cancel: None,
            profile_test_status: String::new(),
            recommended: None,
            update_status: UpdateStatus::Checking,
            tab_slide: Transition::new(if selected == Motor::Zapret { 1. } else { 0. }),
            power_glow: Transition::new(0.),
            startup_slide: Transition::new(if startup { 1. } else { 0. }),
            action_hover: Transition::new(0.),
            switch_hover: Transition::new(0.),
            tab_hover: [Transition::new(0.), Transition::new(0.)],
            hovering_action: false,
            hovering_switch: false,
            hovering_tab: [false; 2],
        };
        dashboard.check_updates(cx);
        dashboard
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.update_status = UpdateStatus::Checking;
        let task = cx
            .background_executor()
            .spawn(async { update::check(env!("CARGO_PKG_VERSION")) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |dashboard, cx| {
                dashboard.update_status = match result {
                    Ok(Some(release)) => UpdateStatus::Available(release),
                    Ok(None) => UpdateStatus::Current,
                    Err(error) => UpdateStatus::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update_action(&mut self, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() || self.controller.borrow().testing {
            return;
        }
        match &self.update_status {
            UpdateStatus::Available(release) => {
                let release = release.clone();
                self.update_status = UpdateStatus::Downloading;
                let task = cx.background_executor().spawn(async move {
                    let bytes = update::download(&release)?;
                    PreparedUpdate::prepare(&bytes).map_err(|error| error.to_string())
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |dashboard, cx| {
                        match result {
                            Ok(prepared) if dashboard.controller.borrow_mut().stop() => {
                                if crate::window::queue_update(prepared) {
                                    cx.quit();
                                }
                            }
                            Ok(_) => {
                                dashboard.update_status = UpdateStatus::Failed(
                                    "Motor durdurulamadı. Güncelleme iptal edildi.".to_owned(),
                                )
                            }
                            Err(error) => dashboard.update_status = UpdateStatus::Failed(error),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            UpdateStatus::Current | UpdateStatus::Failed(_) => self.check_updates(cx),
            UpdateStatus::Checking | UpdateStatus::Downloading => (),
        }
    }

    fn start_profile_test(&mut self, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions()
            || self.controller.borrow().testing
            || matches!(self.update_status, UpdateStatus::Downloading)
        {
            return;
        }
        self.recommended = None;
        let url = match probe::target(&self.profile_address.read(cx).text) {
            Ok(url) => url,
            Err(error) => {
                self.profile_test_status = error;
                cx.notify();
                return;
            }
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let motor = self.controller.borrow().selected;
        let controller = self.controller.clone();
        controller.borrow_mut().testing = true;
        let cancel = Rc::new(Cell::new(false));
        self.profile_test_cancel = Some(cancel.clone());
        self.profile_test_status = format!("{} · {} test ediliyor…", motor.name(), host);
        cx.spawn(async move |this, cx| {
            let result = profile_test::run(cx, controller.clone(), url, motor, cancel).await;
            controller.borrow_mut().testing = false;
            let _ = this.update(cx, |dashboard, cx| {
                dashboard.profile_test_cancel = None;
                dashboard.profile_test_status = match result {
                    Ok(Outcome::AlreadyReachable) => format!("{host}: motorsuz HTTPS erişimi var."),
                    Ok(Outcome::Found(profile)) => {
                        dashboard.recommended = Some(profile);
                        format!(
                            "{host}: {} · {} öneriliyor.",
                            profile.motor.name(),
                            profile.level.name()
                        )
                    }
                    Ok(Outcome::NoMatch) => format!("{host}: çalışan profil bulunamadı."),
                    Ok(Outcome::Cancelled) => "Profil testi iptal edildi.".into(),
                    Err(error) => error,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn profile_test_action(&mut self, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() {
            return;
        }
        if let Some(cancel) = &self.profile_test_cancel {
            cancel.set(true);
            self.profile_test_status = "Profil testi durduruluyor…".into();
        } else {
            self.start_profile_test(cx);
        }
        cx.notify();
    }

    fn select_recommendation(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.recommended.take() {
            let mut controller = self.controller.borrow_mut();
            controller.select(profile.motor);
            controller.select_level(profile.level);
            self.profile_test_status =
                "Profil seçildi. Bağlantı düğmesiyle uygulayabilirsiniz.".into();
        }
        cx.notify();
    }

    fn render_profile_test(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.profile_test_cancel.is_some() {
            "İptal"
        } else {
            "Uygun profili bul"
        };
        let status = if self.profile_test_status.is_empty() {
            "Test sırasında bağlantı kısa süreli kesilebilir.".to_owned()
        } else {
            self.profile_test_status.clone()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                                if event.keystroke.key == "enter"
                                    && is_activate_key(event)
                                    && this.profile_address.read(cx).focus.is_focused(window)
                                {
                                    this.start_profile_test(cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(self.profile_address.clone()),
                    )
                    .child(
                        div()
                            .id("profile-test")
                            .role(Role::Button)
                            .track_focus(&self.profile_test_focus)
                            .flex_shrink_0()
                            .h(px(32.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(BORDER))
                            .bg(gradient(rgba(0xffffff19), rgba(0x00000022)))
                            .text_size(px(12.))
                            .aria_label(label)
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(0xffffff28)))
                            .focus_visible(|style| style.border_color(rgb(FOCUS)))
                            .on_click(cx.listener(|this, _, _, cx| this.profile_test_action(cx)))
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                if is_activate_key(event) {
                                    this.profile_test_action(cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(rgb(MUTED_HEX))
                            .line_clamp(2)
                            .child(status),
                    )
                    .when(self.recommended.is_some(), |row| {
                        row.child(
                            div()
                                .id("recommended-profile")
                                .role(Role::Button)
                                .aria_label("Profili seç")
                                .track_focus(&self.recommendation_focus)
                                .flex_shrink_0()
                                .cursor_pointer()
                                .border_1()
                                .border_color(rgba(BORDER))
                                .rounded_full()
                                .px(px(7.))
                                .text_size(px(11.))
                                .text_color(rgb(MINT_HEX))
                                .focus_visible(|style| style.border_color(rgb(FOCUS)))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.select_recommendation(cx)),
                                )
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if is_activate_key(event) {
                                        this.select_recommendation(cx);
                                        cx.stop_propagation();
                                    }
                                }))
                                .child("Profili seç"),
                        )
                    }),
            )
    }

    fn render_update(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, detail, action) = match &self.update_status {
            UpdateStatus::Checking => ("Güncelleme kontrol ediliyor…".to_owned(), None, None),
            UpdateStatus::Current => (
                format!("DSDPİ {} · Güncel", env!("CARGO_PKG_VERSION")),
                None,
                Some("Kontrol et"),
            ),
            UpdateStatus::Available(release) => (
                format!("Yeni sürüm · {}", release.version),
                Some("Kurulum bağlantıyı durdurur.".to_owned()),
                Some("İndir ve kur"),
            ),
            UpdateStatus::Downloading => (
                "Güncelleme indiriliyor…".to_owned(),
                Some("Kurulum dosyası doğrulanıyor.".to_owned()),
                None,
            ),
            UpdateStatus::Failed(error) => (
                "Güncelleme tamamlanamadı".to_owned(),
                Some(error.clone()),
                Some("Tekrar dene"),
            ),
        };
        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(
                                if matches!(self.update_status, UpdateStatus::Available(_)) {
                                    MINT_HEX
                                } else {
                                    MUTED_HEX
                                },
                            ))
                            .child(label),
                    )
                    .when_some(detail, |style, detail| {
                        style.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(rgb(MUTED_HEX))
                                .line_clamp(2)
                                .child(detail),
                        )
                    }),
            )
            .when_some(action, |style, action| {
                style.child(
                    div()
                        .id("update-action")
                        .role(Role::Button)
                        .aria_label(action)
                        .track_focus(&self.update_focus)
                        .flex_shrink_0()
                        .rounded_full()
                        .border_1()
                        .border_color(rgba(BORDER))
                        .px(px(12.))
                        .py(px(6.))
                        .bg(gradient(rgba(0x617c9375), rgba(0x2c4257b8)))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|style| style.bg(rgba(0x617c93aa)))
                        .focus_visible(|style| style.border_color(rgb(FOCUS)))
                        .on_click(cx.listener(|this, _, _, cx| this.update_action(cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if is_activate_key(event) {
                                this.update_action(cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(action),
                )
            })
    }

    fn select_motor(&mut self, motor: Motor, cx: &mut Context<Self>) {
        self.controller.borrow_mut().select(motor);
        cx.notify();
    }

    fn select_level(&mut self, level: Level, cx: &mut Context<Self>) {
        self.controller.borrow_mut().select_level(level);
        cx.notify();
    }

    fn render_profiles(&self, selected: Profile, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = div().flex().gap(px(5.)).w_full();
        for (index, level) in Level::ALL.into_iter().enumerate() {
            let profile = Profile::new(selected.motor, level);
            let is_selected = profile == selected;
            row = row.child(
                div()
                    .id(("profile", index))
                    .role(Role::Tab)
                    .aria_label(format!("{}: {}", level.name(), profile.detail()))
                    .aria_selected(is_selected)
                    .track_focus(&self.profile_focus[index])
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .h(px(39.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if is_selected {
                        rgba(0x9ee5d65a)
                    } else {
                        rgba(0xffffff16)
                    })
                    .bg(if is_selected {
                        gradient(rgba(0x53726fbd), rgba(0x243c3ab8))
                    } else {
                        gradient(rgba(0xffffff0d), rgba(0x00000025))
                    })
                    .cursor_pointer()
                    .hover(|style| style.border_color(rgba(0xffffff55)))
                    .active(|style| style.bg(rgba(0xffffff1c)))
                    .focus_visible(|style| style.border_color(rgb(FOCUS)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_level(level, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if is_activate_key(event) {
                            this.select_level(level, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if is_selected { TEXT_HEX } else { MUTED_HEX }))
                            .child(level.name()),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(MUTED_HEX))
                            .child(profile.detail()),
                    ),
            );
        }
        div()
            .id("connection-profiles")
            .role(Role::TabList)
            .aria_label("Bağlantı profili")
            .flex()
            .flex_col()
            .gap(px(5.))
            .w_full()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED_HEX))
                    .child("Bağlantı profili"),
            )
            .child(row)
    }

    fn toggle_connection(&mut self, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() || self.controller.borrow().testing {
            return;
        }
        self.controller.borrow_mut().toggle();
        cx.notify();
    }

    fn toggle_startup(&mut self, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() || self.controller.borrow().testing {
            return;
        }
        self.controller.borrow_mut().toggle_startup();
        cx.notify();
    }

    fn engine_tab(
        &self,
        motor: Motor,
        snapshot: &Snapshot,
        highlight: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = snapshot.selected.motor == motor;
        let running = snapshot
            .active
            .is_some_and(|profile| profile.motor == motor);
        let (id, index, focus) = match motor {
            Motor::GoodbyeDpi => ("tab-goodbyedpi", 0, &self.goodbye_tab_focus),
            Motor::Zapret => ("tab-zapret", 1, &self.zapret_tab_focus),
        };
        div()
            .id(id)
            .role(Role::Tab)
            .aria_label(if running {
                format!("{} (etkin)", motor.name())
            } else {
                motor.name().to_owned()
            })
            .aria_selected(selected)
            .track_focus(focus)
            .relative()
            .flex_1()
            .h(px(40.))
            .rounded_full()
            .border_1()
            .border_color(rgba(0x00000000))
            .bg(rgba(0x00000000))
            .when(highlight > 0., |style| {
                style.bg(rgba(0xffffff12).opacity(highlight))
            })
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .cursor_pointer()
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if selected { TEXT_HEX } else { MUTED_HEX }))
            .active(|style| style.bg(rgba(0x00000024)))
            .focus_visible(|style| style.border_color(rgb(FOCUS)))
            .on_hover(cx.listener(move |this, hovered, _, cx| {
                this.hovering_tab[index] = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.select_motor(motor, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if is_activate_key(event) {
                    this.select_motor(motor, cx);
                    cx.stop_propagation();
                }
            }))
            .child(motor.name())
            .when(running, |style| {
                style.child(div().size(px(7.)).rounded_full().bg(rgb(MINT_HEX)))
            })
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = {
            let controller = self.controller.borrow();
            Snapshot {
                selected: controller.selected_profile(),
                active: controller.active_profile(),
                starting: controller.started.is_some(),
                startup: controller.startup,
                error: controller.error.clone(),
                stop_failed: controller.stop_failed,
                action_label: if controller.testing {
                    "Profil testi sürüyor…"
                } else {
                    controller.connection_label()
                },
            }
        };
        let (heading, description, status_color) = status_presentation(&snapshot);
        let running = snapshot.active == Some(snapshot.selected);
        let startup_on = snapshot.startup == Some(snapshot.selected);
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        let visible = window.is_visible();
        let animate_bg = visible && !reduced;
        let has_active_engine = snapshot.active.is_some();
        let mut animating = false;
        let tab = self.tab_slide.read(
            snapshot.selected.motor == Motor::Zapret,
            now,
            reduced,
            &mut animating,
        );
        let glow = self.power_glow.read(running, now, reduced, &mut animating);
        let switch = self
            .startup_slide
            .read(startup_on, now, reduced, &mut animating);
        let hover = self
            .action_hover
            .read(self.hovering_action, now, reduced, &mut animating);
        let switch_hover =
            self.switch_hover
                .read(self.hovering_switch, now, reduced, &mut animating);
        let tabs = [
            self.tab_hover[0].read(self.hovering_tab[0], now, reduced, &mut animating),
            self.tab_hover[1].read(self.hovering_tab[1], now, reduced, &mut animating),
        ];
        if animating && visible {
            window.request_animation_frame();
        }
        let startup_description = match snapshot.startup {
            Some(profile) => format!(
                "Oturum açınca {} · {} başlar.",
                profile.motor.name(),
                profile.level.name()
            ),
            None => "Seçili profil otomatik başlatılır.".to_owned(),
        };
        let button_top = mix(
            mix(rgb(0xa5f2e3), rgb(0x394b5c), glow),
            rgb(0xffffff),
            hover * 0.16,
        );
        let button_bottom = mix(
            mix(rgb(0x54c5bb), rgb(0x1b2838), glow),
            rgb(0x91ffff),
            hover * 0.12,
        );
        let button_text = mix(rgb(0x102724), rgb(TEXT_HEX), glow);

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x030303))
            .font_family("Segoe UI")
            .text_color(rgb(TEXT_HEX))
            .on_key_down(cx.listener(|_this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "tab"
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.platform
                {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .child(ink_ocean_background(has_active_engine, animate_bg))
            .child(
                div()
                    .id("dashboard-content")
                    .relative()
                    .size_full()

                    .flex()
                    .flex_col()
                    .px(px(26.))
                    .pt(px(14.))
                    .pb(px(12.))
                    .gap(px(9.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(
                                div()
                                    .size(px(48.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgba(0xffffff2c))
                                    .bg(rgb(0x070707))
                                    .shadow(glass_shadow())
                                    .when_some(self.logo.clone(), |style, logo| {
                                        style.child(
                                            img(ImageSource::Render(logo))
                                                .size_full()
                                                .rounded_full()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(25.))
                                            .line_height(px(30.))
                                            .font_weight(FontWeight::BOLD)
                                            .child("DSDPİ"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(rgb(MUTED_HEX))
                                            .child("DPI bağlantı yöneticisi"),
                                    ),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED_HEX))
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(
                                        if snapshot.active.is_some() {
                                            MINT_HEX
                                        } else {
                                            0x8591a0
                                        },
                                    )))
                                    .child(if snapshot.active.is_some() {
                                        "Motor etkin"
                                    } else {
                                        "Motor kapalı"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("engine-tabs")
                            .flex_shrink_0()
                            .role(Role::TabList)
                            .relative()
                            .w_full()
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(BORDER))
                            .bg(rgba(0x09090994))
                            .p(px(4.))
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .flex()
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left(relative(tab * 0.5))
                                            .w(relative(0.5))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(0xffffff35))
                                            .bg(gradient(rgba(0x617c93bf), rgba(0x2c4257b8)))
                                            .shadow(glass_shadow()),
                                    )
                                    .child(self.engine_tab(
                                        Motor::GoodbyeDpi,
                                        &snapshot,
                                        tabs[0],
                                        cx,
                                    ))
                                    .child(self.engine_tab(Motor::Zapret, &snapshot, tabs[1], cx)),
                            ),
                    )
                    .child(
                        glass_panel()
                            .w_full()
                            .p(px(13.))
                            .flex()
                            .flex_col()
                            .gap(px(9.))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(MUTED_HEX))
                                            .child("Bağlantı durumu"),
                                    )
                                    .child(
                                        div()
                                            .rounded_full()
                                            .px(px(11.))
                                            .py(px(4.))
                                            .border_1()
                                            .border_color(rgba(BORDER))
                                            .bg(rgba(0x070d1699))
                                            .text_size(px(12.))
                                            .text_color(rgb(MUTED_HEX))
                                            .child(snapshot.selected.motor.version()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(power_orb(glow, status_color))
                                    .child(
                                        div()
                                            .text_size(px(30.))
                                            .line_height(px(36.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(heading),
                                    )
                                    .child(
                                        div()
                                            .text_center()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .text_color(rgb(MUTED_HEX))
                                            .child(description),
                                    ),
                            )
                            .child(self.render_profiles(snapshot.selected, cx))
                            .child(self.render_profile_test(cx))
                            .child(
                                div()
                                    .id("primary-action")
                                    .role(Role::Button)
                                    .aria_label(snapshot.action_label)
                                    .track_focus(&self.primary_focus)
                                    .w_full()
                                    .h(px(43.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(mix(rgba(0xffffff95), rgba(0xffffff33), glow))
                                    .bg(gradient(button_top, button_bottom))
                                    .shadow(glass_shadow())
                                    .flex()
                                    .justify_center()
                                    .items_center()
                                    .cursor_pointer()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.))
                                    .text_color(button_text)
                                    .active(|style| style.bg(gradient(button_bottom, button_top)))
                                    .focus_visible(|style| {
                                        style.border_2().border_color(rgb(FOCUS))
                                    })
                                    .on_hover(cx.listener(|this, hovered, _, cx| {
                                        this.hovering_action = *hovered;
                                        cx.notify();
                                    }))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.toggle_connection(cx)),
                                    )
                                    .on_key_down(cx.listener(
                                        |this, event: &KeyDownEvent, _, cx| {
                                            if is_activate_key(event) {
                                                this.toggle_connection(cx);
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .child(snapshot.action_label),
                            ),
                    )
                    .child(
                        glass_panel()
                            .w_full()
                            .px(px(17.))
                            .py(px(9.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Windows açılışında başlat"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(17.))
                                            .text_color(rgb(MUTED_HEX))
                                            .child(startup_description),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(if startup_on { MINT_HEX } else { MUTED_HEX }))
                                    .child(if startup_on { "Açık" } else { "Kapalı" }),
                            )
                            .child(
                                div()
                                    .id("startup-switch")
                                    .role(Role::Switch)
                                    .aria_label("Windows açılışında başlat")
                                    .aria_toggled(if startup_on {
                                        Toggled::True
                                    } else {
                                        Toggled::False
                                    })
                                    .track_focus(&self.startup_focus)
                                    .relative()
                                    .w(px(57.))
                                    .h(px(32.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(mix(rgba(0xffffff29), rgba(0xaaffef91), switch))
                                    .bg(gradient(
                                        mix(
                                            mix(rgb(0x394554), rgb(0x70d9c4), switch),
                                            rgb(0xffffff),
                                            switch_hover * 0.12,
                                        ),
                                        mix(rgb(0x1b2432), rgb(0x257f76), switch),
                                    ))
                                    .cursor_pointer()
                                    .focus_visible(|style| style.border_color(rgb(FOCUS)))
                                    .on_hover(cx.listener(|this, hovered, _, cx| {
                                        this.hovering_switch = *hovered;
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_startup(cx)))
                                    .on_key_down(cx.listener(
                                        |this, event: &KeyDownEvent, _, cx| {
                                            if is_activate_key(event) {
                                                this.toggle_startup(cx);
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(3.))
                                            .left(px(3. + switch * 25.))
                                            .size(px(24.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(0xffffff8c))
                                            .bg(gradient(rgb(0xf4fbff), rgb(0xaebdcd)))
                                            .shadow(glass_shadow()),
                                    ),
                            ),
                    )
                    .child(self.render_update(cx))
                    .child(if let Some(error) = snapshot.error {
                        div()
                            .w_full()
                            .rounded(px(13.))
                            .px(px(12.))
                            .py(px(8.))
                            .border_1()
                            .border_color(rgba(0xfca5ad47))
                            .bg(rgba(0x512a3999))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(RED_HEX))
                            .line_clamp(2)
                            .child(error)
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(rgb(MUTED_HEX))
                            .child(
                                "Pencereyi kapatınca tepside çalışır. Çıkış için tepsi menüsünü kullanın.",
                            )
                            .into_any_element()
                    }),
            )
    }
}

fn power_orb(glow: f32, status: Rgba) -> impl IntoElement {
    let highlight = mix(rgb(0x6b839d), status, glow);
    let rim = mix(rgba(0xffffff22), highlight, glow * 0.42);
    div()
        .size(px(70.))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rim)
        .bg(gradient(rgba(0x8cacc820), rgba(0x0e172663)))
        .shadow(vec![
            BoxShadow::new(px(0.), px(0.), highlight.opacity(0.10 + glow * 0.20).into())
                .blur_radius(px(25.)),
        ])
        .child(
            div()
                .size(px(58.))
                .rounded_full()
                .border_1()
                .border_color(rim)
                .bg(gradient(
                    mix(rgb(0x344759), rgb(0x2d6664), glow),
                    mix(rgb(0x121e2c), rgb(0x123735), glow),
                ))
                .shadow(glass_shadow())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            let center = bounds.center();
                            let at = |x, y| point(center.x + px(x), center.y + px(y));
                            let mut arc = PathBuilder::stroke(px(3.5));
                            arc.move_to(at(-10., -12.));
                            arc.arc_to(point(px(16.), px(16.)), px(0.), true, false, at(10., -12.));
                            if let Ok(path) = arc.build() {
                                window.paint_path(path, highlight);
                            }
                            let mut stem = PathBuilder::stroke(px(3.5));
                            stem.move_to(at(0., -19.));
                            stem.line_to(at(0., -2.));
                            if let Ok(path) = stem.build() {
                                window.paint_path(path, highlight);
                            }
                        },
                    )
                    .size(px(45.)),
                ),
        )
}
struct Snapshot {
    selected: Profile,
    active: Option<Profile>,
    starting: bool,
    startup: Option<Profile>,
    error: Option<String>,
    stop_failed: bool,
    action_label: &'static str,
}

fn status_presentation(snapshot: &Snapshot) -> (&'static str, String, Rgba) {
    if snapshot.stop_failed {
        (
            "Durdurulamadı",
            "Motor açık kalmış olabilir. Tekrar deneyin.".to_owned(),
            rgb(RED_HEX),
        )
    } else if snapshot.active == Some(snapshot.selected) {
        if snapshot.starting {
            (
                "Başlatılıyor",
                format!(
                    "{} · {} hazırlanıyor.",
                    snapshot.selected.motor.name(),
                    snapshot.selected.level.name()
                ),
                rgb(MINT_HEX),
            )
        } else {
            (
                "Etkin",
                format!(
                    "{} · {} arka planda çalışıyor.",
                    snapshot.selected.motor.name(),
                    snapshot.selected.level.name()
                ),
                rgb(MINT_HEX),
            )
        }
    } else if snapshot.error.is_some() {
        (
            "Dikkat gerekiyor",
            "Ayrıntıları aşağıda görebilirsiniz.".to_owned(),
            rgb(RED_HEX),
        )
    } else if let Some(active) = snapshot.active {
        (
            "Kapalı",
            format!(
                "{} · {} etkin. Seçili profile geçebilirsiniz.",
                active.motor.name(),
                active.level.name()
            ),
            rgb(MUTED_HEX),
        )
    } else {
        (
            "Kapalı",
            "Bağlantıyı başlatarak profili etkinleştirin.".to_owned(),
            rgb(MUTED_HEX),
        )
    }
}

fn is_activate_key(event: &KeyDownEvent) -> bool {
    !event.is_held
        && !event.keystroke.modifiers.control
        && !event.keystroke.modifiers.alt
        && !event.keystroke.modifiers.platform
        && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

fn ink_ocean_background(has_active_engine: bool, animate: bool) -> impl IntoElement {
    let container = div().absolute().inset_0().overflow_hidden();
    if animate {
        container
            .with_animation(
                "ink-ocean",
                Animation::new(INK_CYCLE).repeat().with_max_fps(INK_MAX_FPS),
                move |container, delta| {
                    container.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                paint_ink_ocean(bounds, delta, has_active_engine, window);
                            },
                        )
                        .size_full(),
                    )
                },
            )
            .into_any_element()
    } else {
        container
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_ink_ocean(bounds, INK_STATIC_DELTA, has_active_engine, window);
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

fn paint_ink_ocean(
    bounds: Bounds<Pixels>,
    delta: f32,
    has_active_engine: bool,
    window: &mut Window,
) {
    let phase = delta * TAU;
    let drift_a = phase.sin();
    let drift_b = (phase + 1.85).cos();
    let drift_c = (phase * 2.0 - 0.75).sin();
    let drift_d = (phase - 1.15).sin();

    // Deep black base with a slow, calm diagonal luminance shift.
    let base_angle = 152.0 + drift_a * 11.0;
    let base_top = if has_active_engine {
        rgb(0x101010)
    } else {
        rgb(0x0c0c0c)
    };
    let base_bottom = rgb(0x030303);
    window.paint_quad(quad(
        bounds,
        px(0.0),
        linear_gradient(
            base_angle,
            linear_color_stop(base_top, 0.0),
            linear_color_stop(base_bottom, 1.0),
        )
        .color_space(ColorSpace::Oklab),
        px(0.0),
        gpui::transparent_black(),
        Default::default(),
    ));

    let x0 = bounds.origin.x;
    let y0 = bounds.origin.y;
    let w = bounds.size.width;
    let h = bounds.size.height;
    let pt = |nx: f32, ny: f32| point(x0 + w * nx, y0 + h * ny);

    // Layer 1: Upper charcoal ink swell.
    let mut swell = PathBuilder::fill();
    swell.move_to(pt(-0.08, 0.25 + drift_a * 0.04));
    swell.cubic_bezier_to(
        pt(0.54 + drift_b * 0.06, 0.16 + drift_c * 0.03),
        pt(0.18, 0.05 + drift_b * 0.05),
        pt(0.36, 0.30 - drift_a * 0.04),
    );
    swell.cubic_bezier_to(
        pt(1.08, 0.23 - drift_a * 0.04),
        pt(0.74, 0.03 + drift_a * 0.05),
        pt(0.92, 0.31 + drift_b * 0.04),
    );
    swell.line_to(pt(1.08, -0.05));
    swell.line_to(pt(-0.08, -0.05));
    swell.close();
    if let Ok(path) = swell.build() {
        let top_tint = if has_active_engine {
            rgba(0xa0a0a044)
        } else {
            rgba(0x85858538)
        };
        window.paint_path(
            path,
            linear_gradient(
                186.0 + drift_b * 12.0,
                linear_color_stop(top_tint, 0.0),
                linear_color_stop(rgba(0x05050500), 1.0),
            )
            .color_space(ColorSpace::Oklab),
        );
    }

    // Layer 2: Mid-canvas flowing silver ink ribbon behind the main glass card.
    let mut ribbon = PathBuilder::fill();
    ribbon.move_to(pt(-0.08, 0.44 + drift_b * 0.05));
    ribbon.cubic_bezier_to(
        pt(0.52 + drift_a * 0.05, 0.38 - drift_b * 0.04),
        pt(0.16, 0.26 + drift_a * 0.05),
        pt(0.36, 0.52 + drift_c * 0.04),
    );
    ribbon.cubic_bezier_to(
        pt(1.08, 0.35 + drift_a * 0.05),
        pt(0.72, 0.22 - drift_a * 0.05),
        pt(0.90, 0.48 - drift_b * 0.04),
    );
    ribbon.line_to(pt(1.08, 0.69 + drift_b * 0.04));
    ribbon.cubic_bezier_to(
        pt(0.48 - drift_a * 0.05, 0.74 + drift_a * 0.04),
        pt(0.84, 0.82 - drift_c * 0.04),
        pt(0.66, 0.60 + drift_b * 0.05),
    );
    ribbon.cubic_bezier_to(
        pt(-0.08, 0.71 - drift_a * 0.04),
        pt(0.28, 0.86 + drift_b * 0.04),
        pt(0.10, 0.62 - drift_a * 0.05),
    );
    ribbon.close();
    if let Ok(path) = ribbon.build() {
        let mid_tint = if has_active_engine {
            rgba(0xd0d0d056)
        } else {
            rgba(0xbababa43)
        };
        window.paint_path(
            path,
            linear_gradient(
                118.0 + drift_a * 14.0,
                linear_color_stop(mid_tint, 0.0),
                linear_color_stop(rgba(0x08080800), 1.0),
            )
            .color_space(ColorSpace::Oklab),
        );
    }

    // Layer 3: Soft counter-flowing pale ink plume for layered depth.
    let mut plume = PathBuilder::fill();
    plume.move_to(pt(-0.08, 0.62 - drift_d * 0.04));
    plume.cubic_bezier_to(
        pt(0.56 - drift_b * 0.05, 0.54 + drift_a * 0.04),
        pt(0.20, 0.46 - drift_c * 0.04),
        pt(0.38, 0.68 + drift_d * 0.04),
    );
    plume.cubic_bezier_to(
        pt(1.08, 0.56 + drift_d * 0.04),
        pt(0.76, 0.44 + drift_b * 0.04),
        pt(0.92, 0.66 - drift_a * 0.04),
    );
    plume.line_to(pt(1.08, 0.86 - drift_a * 0.03));
    plume.cubic_bezier_to(
        pt(0.46 + drift_d * 0.05, 0.88 - drift_b * 0.04),
        pt(0.82, 0.94 + drift_a * 0.03),
        pt(0.64, 0.76 - drift_c * 0.04),
    );
    plume.cubic_bezier_to(
        pt(-0.08, 0.84 + drift_b * 0.04),
        pt(0.26, 0.94 - drift_d * 0.03),
        pt(0.12, 0.78 + drift_a * 0.04),
    );
    plume.close();
    if let Ok(path) = plume.build() {
        let plume_tint = if has_active_engine {
            rgba(0xb8b8b832)
        } else {
            rgba(0x9c9c9c27)
        };
        window.paint_path(
            path,
            linear_gradient(
                244.0 + drift_d * 14.0,
                linear_color_stop(plume_tint, 0.0),
                linear_color_stop(rgba(0x07070700), 1.0),
            )
            .color_space(ColorSpace::Oklab),
        );
    }

    // Layer 4: Lower monochrome undertow anchoring the bottom of the window.
    let mut undertow = PathBuilder::fill();
    undertow.move_to(pt(-0.08, 0.79 - drift_b * 0.04));
    undertow.cubic_bezier_to(
        pt(0.50 - drift_a * 0.06, 0.84 + drift_c * 0.03),
        pt(0.20, 0.70 + drift_a * 0.05),
        pt(0.34, 0.92 - drift_b * 0.04),
    );
    undertow.cubic_bezier_to(
        pt(1.08, 0.75 + drift_b * 0.04),
        pt(0.70, 0.73 + drift_b * 0.05),
        pt(0.88, 0.90 - drift_a * 0.04),
    );
    undertow.line_to(pt(1.08, 1.06));
    undertow.line_to(pt(-0.08, 1.06));
    undertow.close();
    if let Ok(path) = undertow.build() {
        let bottom_tint = if has_active_engine {
            rgba(0xa0a0a04b)
        } else {
            rgba(0x8585853b)
        };
        window.paint_path(
            path,
            linear_gradient(
                14.0 + drift_c * 10.0,
                linear_color_stop(bottom_tint, 0.0),
                linear_color_stop(rgba(0x03030300), 1.0),
            )
            .color_space(ColorSpace::Oklab),
        );
    }
}
