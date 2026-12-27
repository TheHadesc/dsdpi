mod tools;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tools::{Page, Tools};

use gpui::{
    Background, BoxShadow, ColorSpace, Context, Entity, FocusHandle, FontWeight, ImageSource,
    IntoElement, KeyDownEvent, ObjectFit, PathBuilder, Render, RenderImage, Rgba, Role, Toggled,
    Window, WindowControlArea, canvas, div, img, linear_color_stop, linear_gradient, point,
    prelude::*, px, relative, rgb, rgba,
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
const TEXT_HEX: u32 = 0xf1f0ee;
const MUTED_HEX: u32 = 0xa9a9ad;
const ACCENT: u32 = 0xd97757;
const ON_ACCENT: u32 = 0x190e0b;
const RED_HEX: u32 = 0xffa4af;
const BORDER: u32 = 0xffffff1d;
const FOCUS: u32 = 0xffb59c;
const TRANSITION: Duration = Duration::from_millis(240);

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

fn panel() -> gpui::Div {
    div()
        .flex_shrink_0()
        .rounded(px(14.))
        .border_1()
        .border_color(rgba(BORDER))
        .bg(rgb(0x141517))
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
    tools: Tools,
    controller: Rc<RefCell<Controller>>,
    logo: Option<Arc<RenderImage>>,
    goodbye_tab_focus: FocusHandle,
    zapret_tab_focus: FocusHandle,
    profile_focus: [FocusHandle; 3],
    primary_focus: FocusHandle,
    startup_focus: FocusHandle,
    dns_focus: FocusHandle,
    caption_focus: [FocusHandle; 2],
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
        let goodbye_tab_focus = cx.focus_handle().tab_index(4).tab_stop(true);
        let zapret_tab_focus = cx.focus_handle().tab_index(5).tab_stop(true);
        let profile_focus =
            [6, 7, 8].map(|index| cx.focus_handle().tab_index(index).tab_stop(true));
        let address_focus = cx.focus_handle().tab_index(9).tab_stop(true);
        let profile_address = cx.new(|_| Address::new(address_focus));
        let profile_test_focus = cx.focus_handle().tab_index(10).tab_stop(true);
        let recommendation_focus = cx.focus_handle().tab_index(11).tab_stop(true);
        let startup_focus = cx.focus_handle().tab_index(12).tab_stop(true);
        let dns_focus = cx.focus_handle().tab_index(13).tab_stop(true);
        let update_focus = cx.focus_handle().tab_index(14).tab_stop(true);
        let primary_focus = cx.focus_handle().tab_index(15).tab_stop(true);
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
            tools: Tools::new(cx),
            controller,
            logo: logo_image(),
            goodbye_tab_focus,
            zapret_tab_focus,
            profile_focus,
            primary_focus,
            startup_focus,
            dns_focus,
            caption_focus: [2, 3].map(|index| cx.focus_handle().tab_index(index).tab_stop(true)),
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

    fn update_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() || self.controller.borrow().testing {
            return;
        }
        match &self.update_status {
            UpdateStatus::Available(release) => {
                let release = release.clone();
                self.update_status = UpdateStatus::Downloading;
                if self.update_focus.is_focused(window) {
                    window.focus(&self.primary_focus, cx);
                }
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
            UpdateStatus::Current | UpdateStatus::Failed(_) => {
                if self.update_focus.is_focused(window) {
                    window.focus(&self.primary_focus, cx);
                }
                self.check_updates(cx);
            }
            UpdateStatus::Checking | UpdateStatus::Downloading => (),
        }
    }

    fn start_profile_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tools.busy {
            return;
        }
        if !crate::window::accepting_actions()
            || self.controller.borrow().testing
            || matches!(self.update_status, UpdateStatus::Downloading)
        {
            return;
        }
        self.recommended = None;
        if self.recommendation_focus.is_focused(window) {
            window.focus(&self.profile_test_focus, cx);
        }
        let url = match probe::target(&self.profile_address.read(cx).text) {
            Ok(url) => url,
            Err(error) => {
                self.profile_test_status = error;
                cx.notify();
                return;
            }
        };
        let host = url
            .host_str()
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_owned();
        let motor = self.controller.borrow().selected;
        if motor == Motor::Zapret && !self.tools.lists.applies(&host) {
            self.profile_test_status = "Bu site Zapret 2 listelerinin dışında.".into();
            cx.notify();
            return;
        }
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
                        if let Err(err) = dashboard.tools.working.remember(&[profile], &host, false)
                        {
                            dashboard.profile_test_status = err;
                            cx.notify();
                            return;
                        }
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

    fn profile_test_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() {
            return;
        }
        if let Some(cancel) = &self.profile_test_cancel {
            cancel.set(true);
            self.profile_test_status = "Profil testi durduruluyor…".into();
        } else {
            self.start_profile_test(window, cx);
        }
        cx.notify();
    }

    fn select_recommendation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() || self.controller.borrow().testing {
            return;
        }
        if let Some(profile) = self.recommended.take() {
            let active = {
                let mut controller = self.controller.borrow_mut();
                controller.select(profile.motor);
                controller.select_level(profile.level);
                controller.active_profile() == Some(profile)
            };
            self.profile_test_status = recommendation_status(active).into();
            window.focus(&self.primary_focus, cx);
        }
        cx.notify();
    }

    fn motor_focus(&self, motor: Motor) -> &FocusHandle {
        match motor {
            Motor::GoodbyeDpi => &self.goodbye_tab_focus,
            Motor::Zapret => &self.zapret_tab_focus,
        }
    }

    fn selected_motor_focus(&self) -> &FocusHandle {
        let selected = self.controller.borrow().selected;
        self.motor_focus(selected)
    }

    fn window_controls(&self) -> impl IntoElement {
        div().flex().gap(px(4.)).flex_shrink_0().children(
            [
                (
                    "minimize-window",
                    "Simge durumuna küçült",
                    WindowControlArea::Min,
                ),
                ("close-window", "Tepsiye küçült", WindowControlArea::Close),
            ]
            .into_iter()
            .zip(&self.caption_focus)
            .map(|((id, label, control), focus)| {
                let close = id == "close-window";
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .track_focus(focus)
                    .window_control_area(control)
                    .size(px(36.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(rgba(0x00000000))
                    .hover(move |style| style.bg(rgb(if close { 0x4e242b } else { 0x292b30 })))
                    .focus_visible(|style| style.border_color(rgb(FOCUS)))
                    .on_key_down(move |event, window, cx| {
                        if is_activate_key(event) {
                            if close {
                                crate::window::request_window_close();
                            } else {
                                window.minimize_window();
                            }
                            cx.stop_propagation();
                        }
                    })
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let center = bounds.center();
                                let at = |x, y| point(center.x + px(x), center.y + px(y));
                                let mut icon = PathBuilder::stroke(px(1.4));
                                if close {
                                    icon.move_to(at(-4.5, -4.5));
                                    icon.line_to(at(4.5, 4.5));
                                    icon.move_to(at(-4.5, 4.5));
                                    icon.line_to(at(4.5, -4.5));
                                } else {
                                    icon.move_to(at(-5.5, 0.));
                                    icon.line_to(at(5.5, 0.));
                                }
                                if let Ok(path) = icon.build() {
                                    window.paint_path(path, rgb(TEXT_HEX));
                                }
                            },
                        )
                        .size(px(16.)),
                    )
            }),
        )
    }

    fn render_profile_test(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.profile_test_cancel.is_some() {
            "İptal"
        } else {
            "Uygun profili bul"
        };
        let current = self.current_test_status();
        let status = if current.is_empty() {
            "Test sırasında bağlantı kısa süreli kesilebilir.".to_owned()
        } else {
            current
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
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
                                    this.start_profile_test(window, cx);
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
                            .h(px(38.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(BORDER))
                            .bg(rgb(ACCENT))
                            .text_color(rgb(ON_ACCENT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .aria_label(label)
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(0xeb9072)))
                            .focus_visible(|style| style.border_color(rgb(FOCUS)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.profile_test_action(window, cx)
                            }))
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                                if is_activate_key(event) {
                                    this.profile_test_action(window, cx);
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
                                .px(px(10.))
                                .py(px(4.))
                                .line_height(px(16.))
                                .text_size(px(12.))
                                .text_color(rgb(ACCENT))
                                .focus_visible(|style| style.border_color(rgb(FOCUS)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.select_recommendation(window, cx)
                                }))
                                .on_key_down(cx.listener(
                                    |this, event: &KeyDownEvent, window, cx| {
                                        if is_activate_key(event) {
                                            this.select_recommendation(window, cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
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
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(
                                if matches!(self.update_status, UpdateStatus::Available(_)) {
                                    ACCENT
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
                        .px(px(14.))
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .bg(rgb(ACCENT))
                        .text_color(rgb(ON_ACCENT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0xeb9072)))
                        .focus_visible(|style| style.border_color(rgb(FOCUS)))
                        .on_click(cx.listener(|this, _, window, cx| this.update_action(window, cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if is_activate_key(event) {
                                this.update_action(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(action),
                )
            })
    }

    fn select_motor(&mut self, motor: Motor, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() {
            return;
        }
        self.controller.borrow_mut().select(motor);
        cx.notify();
    }

    fn select_level(&mut self, level: Level, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() {
            return;
        }
        self.controller.borrow_mut().select_level(level);
        cx.notify();
    }

    fn render_profiles(&self, selected: Profile, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = div().flex().gap(px(7.)).w_full();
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
                    .gap(px(3.))
                    .h(px(56.))
                    .flex_shrink_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if is_selected {
                        rgba(0xd97757cc)
                    } else {
                        rgba(0xffffff16)
                    })
                    .bg(if is_selected {
                        gradient(rgba(0xd9775750), rgba(0xd9775728))
                    } else {
                        gradient(rgba(0xffffff0d), rgba(0x00000025))
                    })
                    .cursor_pointer()
                    .hover(|style| style.border_color(rgba(0xffffff55)))
                    .active(|style| style.bg(rgba(0xffffff1c)))
                    .focus_visible(|style| style.border_color(rgb(FOCUS)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_level(level, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if is_activate_key(event) {
                            this.select_level(level, cx);
                            cx.stop_propagation();
                        } else if let Some(next) = arrow_tab_index(index, Level::ALL.len(), event) {
                            this.select_level(Level::ALL[next], cx);
                            window.focus(&this.profile_focus[next], cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if is_selected { TEXT_HEX } else { MUTED_HEX }))
                            .child(level.name()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(15.))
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
            .gap(px(7.))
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

    fn toggle_dns(&mut self, cx: &mut Context<Self>) {
        if self.tools.busy {
            return;
        }
        let mut ctrl = self.controller.borrow_mut();
        if crate::window::accepting_actions() && !ctrl.testing && !ctrl.dns.pending() {
            ctrl.dns.toggle();
            cx.notify();
        }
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
        slide: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = snapshot.selected.motor == motor;
        let on_accent = (slide >= 0.5) == (motor == Motor::Zapret);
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
            .h(px(42.))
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
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if on_accent { ON_ACCENT } else { MUTED_HEX }))
            .active(|style| style.bg(rgba(0x00000024)))
            .focus_visible(|style| style.border_color(rgb(FOCUS)))
            .on_hover(cx.listener(move |this, hovered, _, cx| {
                this.hovering_tab[index] = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.select_motor(motor, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if is_activate_key(event) {
                    this.select_motor(motor, cx);
                    cx.stop_propagation();
                } else if arrow_tab_index(index, 2, event).is_some() {
                    let other = match motor {
                        Motor::GoodbyeDpi => Motor::Zapret,
                        Motor::Zapret => Motor::GoodbyeDpi,
                    };
                    this.select_motor(other, cx);
                    window.focus(this.motor_focus(other), cx);
                    cx.stop_propagation();
                }
            }))
            .child(motor.name())
            .when(running, |style| {
                style.child(div().size(px(7.)).rounded_full().bg(rgb(if on_accent {
                    ON_ACCENT
                } else {
                    ACCENT
                })))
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
                testing: controller.testing,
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
        let mut animating = false;
        let tab = self.tab_slide.read(
            snapshot.selected.motor == Motor::Zapret,
            now,
            reduced,
            &mut animating,
        );
        let glow = self
            .power_glow
            .read(running || snapshot.testing, now, reduced, &mut animating);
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
        let dns_label = self.controller.borrow().dns.label();
        let button_color = mix(rgb(ACCENT), rgb(0xeb9072), hover);

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(gradient(rgb(0x111214), rgb(0x08090a)))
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
            .child(
                div()
                    .w_full()
                    .h(px(10.))
                    .flex_shrink_0()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .id("dashboard-content")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(px(22.))
                    .pb(px(10.))
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .window_control_area(WindowControlArea::Drag)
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
                                                    ACCENT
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
                            .child(self.tools_link(cx))
                            .child(self.window_controls()),
                    )
                    .when(self.tools.page != Page::Home, |root| root.child(self.render_tools(cx)))
                    .when(self.tools.page == Page::Home, |root| root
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
                                            .bg(rgb(ACCENT)),
                                    )
                                    .child(self.engine_tab(
                                        Motor::GoodbyeDpi,
                                        &snapshot,
                                        tabs[0],
                                        tab,
                                        cx,
                                    ))
                                    .child(self.engine_tab(Motor::Zapret, &snapshot, tabs[1], tab, cx)),
                            ),
                    )
                    .child(
                        panel()
                            .w_full()
                            .p(px(13.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(power_orb(glow, status_color))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .text_size(px(25.))
                                                    .line_height(px(30.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(heading),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .line_height(px(18.))
                                                    .line_clamp(2)
                                                    .text_color(rgb(MUTED_HEX))
                                                    .child(description),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .px(px(9.))
                                            .py(px(3.))
                                            .border_1()
                                            .border_color(rgba(BORDER))
                                            .text_size(px(11.))
                                            .text_color(rgb(MUTED_HEX))
                                            .child(snapshot.selected.motor.version()),
                                    ),
                            )
                            .child(self.render_profiles(snapshot.selected, cx))
                            .child(self.render_profile_test(cx)),
                    )
                    .child(
                        panel()
                            .w_full()
                            .px(px(17.))
                            .py(px(9.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .min_w_0()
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
                                    .text_color(rgb(if startup_on { ACCENT } else { MUTED_HEX }))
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
                                    .border_color(mix(rgba(0xffffff29), rgba(0xffb59c91), switch))
                                    .bg(gradient(
                                        mix(
                                            mix(rgb(0x37393e), rgb(ACCENT), switch),
                                            rgb(0xffffff),
                                            switch_hover * 0.12,
                                        ),
                                        mix(rgb(0x25262a), rgb(ACCENT), switch),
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
                                            .bg(gradient(rgb(0xf4fbff), rgb(0xaebdcd))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("cloudflare-dns")
                            .track_focus(&self.dns_focus)
                            .role(Role::Button)
                            .aria_label(dns_label)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(40.))
                            .px(px(15.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgba(BORDER))
                            .bg(rgb(0x141517))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(|style| style.border_color(rgb(ACCENT)))
                            .focus_visible(|style| style.border_color(rgb(FOCUS)))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_dns(cx)))
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                if is_activate_key(event) {
                                    this.toggle_dns(cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child("Windows DNS")
                            .child(div().text_color(rgb(FOCUS)).child(dns_label)),
                    )
                    .child(self.render_update(cx))
                    .child(div().flex_1().min_h_0())
                    .child(
                        div()
                            .id("primary-action")
                            .role(Role::Button)
                            .aria_label(snapshot.action_label)
                            .track_focus(&self.primary_focus)
                            .flex_shrink_0()
                            .w_full()
                            .h(px(46.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0xffffff30))
                            .bg(button_color)
                            .flex()
                            .justify_center()
                            .items_center()
                            .cursor_pointer()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .text_color(rgb(ON_ACCENT))
                            .active(|style| style.bg(rgb(0xc86b4e)))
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
                    )
                    .child(if let Some(error) = snapshot.error {
                        div()
                            .flex_shrink_0()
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
                            .flex_shrink_0()
                            .w_full()
                            .text_center()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(rgb(MUTED_HEX))
                            .child(
                                "Pencereyi kapatınca tepside çalışır. Çıkış için tepsi menüsünü kullanın.",
                            )
                            .into_any_element()
                    })),
            )
    }
}

fn power_orb(glow: f32, status: Rgba) -> impl IntoElement {
    let highlight = mix(rgb(0x999ca4), status, glow);
    let rim = mix(rgba(0xffffff22), highlight, glow * 0.42);
    div()
        .flex_shrink_0()
        .size(px(64.))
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
                    mix(rgb(0x33353b), rgb(0x713a2a), glow),
                    mix(rgb(0x191a1e), rgb(0x40241c), glow),
                ))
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
    testing: bool,
    startup: Option<Profile>,
    error: Option<String>,
    stop_failed: bool,
    action_label: &'static str,
}

fn recommendation_status(already_active: bool) -> &'static str {
    if already_active {
        "Seçilen profil zaten etkin."
    } else {
        "Profil seçildi. Bağlantı düğmesiyle uygulayabilirsiniz."
    }
}

fn status_presentation(snapshot: &Snapshot) -> (&'static str, String, Rgba) {
    if snapshot.stop_failed {
        (
            "Durdurulamadı",
            "Motor açık kalmış olabilir. Tekrar deneyin.".to_owned(),
            rgb(RED_HEX),
        )
    } else if snapshot.testing {
        (
            "Test ediliyor",
            "Profil testi sırasında motorlar geçici olarak denenir.".to_owned(),
            rgb(ACCENT),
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
                rgb(ACCENT),
            )
        } else {
            (
                "Etkin",
                format!(
                    "{} · {} arka planda çalışıyor.",
                    snapshot.selected.motor.name(),
                    snapshot.selected.level.name()
                ),
                rgb(ACCENT),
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

fn is_unmodified_key(event: &KeyDownEvent) -> bool {
    !event.is_held
        && !event.keystroke.modifiers.control
        && !event.keystroke.modifiers.alt
        && !event.keystroke.modifiers.platform
        && !event.keystroke.modifiers.shift
}

fn is_activate_key(event: &KeyDownEvent) -> bool {
    is_unmodified_key(event) && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

fn next_tab_index(index: usize, len: usize, key: &str) -> Option<usize> {
    match key {
        "left" => Some((index + len - 1) % len),
        "right" => Some((index + 1) % len),
        _ => None,
    }
}

fn arrow_tab_index(index: usize, len: usize, event: &KeyDownEvent) -> Option<usize> {
    if !is_unmodified_key(event) {
        return None;
    }
    next_tab_index(index, len, event.keystroke.key.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            selected: Profile::new(Motor::GoodbyeDpi, Level::Full),
            active: None,
            starting: false,
            testing: false,
            startup: None,
            error: None,
            stop_failed: false,
            action_label: "Bağlantıyı başlat",
        }
    }

    #[test]
    fn status_presentation_prioritizes_stop_failure_and_testing() {
        let mut s = snapshot();
        s.testing = true;
        s.active = Some(Profile::new(Motor::Zapret, Level::Light));
        s.error = Some("geçici".into());
        assert_eq!(status_presentation(&s).0, "Test ediliyor");

        s.stop_failed = true;
        assert_eq!(status_presentation(&s).0, "Durdurulamadı");
    }

    #[test]
    fn status_presentation_covers_active_switch_error_and_idle() {
        let mut s = snapshot();
        assert_eq!(status_presentation(&s).0, "Kapalı");

        s.active = Some(Profile::new(Motor::Zapret, Level::Balanced));
        let (heading, desc, _) = status_presentation(&s);
        assert_eq!(heading, "Kapalı");
        assert!(desc.contains("Zapret 2"));

        s.active = Some(s.selected);
        s.starting = true;
        assert_eq!(status_presentation(&s).0, "Başlatılıyor");

        s.starting = false;
        assert_eq!(status_presentation(&s).0, "Etkin");

        s.active = None;
        s.error = Some("hata".into());
        assert_eq!(status_presentation(&s).0, "Dikkat gerekiyor");
    }

    #[test]
    fn recommendation_status_distinguishes_active_profile() {
        assert_eq!(recommendation_status(true), "Seçilen profil zaten etkin.");
        assert_eq!(
            recommendation_status(false),
            "Profil seçildi. Bağlantı düğmesiyle uygulayabilirsiniz."
        );
    }

    #[test]
    fn horizontal_tab_navigation_wraps_cleanly() {
        assert_eq!(next_tab_index(0, 3, "left"), Some(2));
        assert_eq!(next_tab_index(2, 3, "right"), Some(0));
        assert_eq!(next_tab_index(0, 2, "right"), Some(1));
        assert_eq!(next_tab_index(1, 2, "left"), Some(0));
        assert_eq!(next_tab_index(0, 3, "up"), None);
    }
}
