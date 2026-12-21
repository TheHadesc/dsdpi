use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use gpui::{
    Background, BoxShadow, ColorSpace, Context, FocusHandle, FontWeight, ImageSource, IntoElement,
    KeyDownEvent, ObjectFit, PathBuilder, Render, RenderImage, Rgba, Role, Toggled, Window, canvas,
    div, img, linear_color_stop, linear_gradient, point, prelude::*, px, relative, rgb, rgba,
};
use smallvec::SmallVec;

use crate::{
    controller::Controller,
    engine::Motor,
    install_update::PreparedUpdate,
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
        .bg(gradient(rgba(0x263342b8), rgba(0x151d2bd9)))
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
    primary_focus: FocusHandle,
    startup_focus: FocusHandle,
    update_focus: FocusHandle,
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
        let primary_focus = cx.focus_handle().tab_index(3).tab_stop(true);
        let startup_focus = cx.focus_handle().tab_index(4).tab_stop(true);
        let update_focus = cx.focus_handle().tab_index(5).tab_stop(true);
        let selected = controller.borrow().selected;
        let startup = controller.borrow().startup == Some(selected);
        window.focus(
            if selected == Motor::Zapret {
                &zapret_tab_focus
            } else {
                &goodbye_tab_focus
            },
            cx,
        );

        let mut dashboard = Self {
            controller,
            logo: logo_image(),
            goodbye_tab_focus,
            zapret_tab_focus,
            primary_focus,
            startup_focus,
            update_focus,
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
                                crate::window::queue_update(prepared);
                                cx.quit();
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
                                .whitespace_normal()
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

    fn toggle_connection(&mut self, cx: &mut Context<Self>) {
        self.controller.borrow_mut().toggle();
        cx.notify();
    }

    fn toggle_startup(&mut self, cx: &mut Context<Self>) {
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
        let selected = snapshot.selected == motor;
        let running = snapshot.active == Some(motor);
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
            .h(px(49.))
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
                selected: controller.selected,
                active: controller.active(),
                starting: controller.started.is_some(),
                startup: controller.startup,
                error: controller.error.clone(),
                stop_failed: controller.stop_failed,
                action_label: controller.connection_label(),
            }
        };
        let (heading, description, status_color) = status_presentation(&snapshot);
        let running = snapshot.active == Some(snapshot.selected);
        let startup_on = snapshot.startup == Some(snapshot.selected);
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        let mut animating = false;
        let tab = self.tab_slide.read(
            snapshot.selected == Motor::Zapret,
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
        if animating {
            window.request_animation_frame();
        }
        let startup_description = match snapshot.startup {
            Some(motor) => format!("Oturum açınca {} başlar.", motor.name()),
            None => "Seçili motor otomatik başlatılır.".to_owned(),
        };
        let profile = match snapshot.selected {
            Motor::GoodbyeDpi => "Genel (-9)",
            Motor::Zapret => "HTTP / TLS / QUIC",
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
            .bg(linear_gradient(
                145.,
                linear_color_stop(rgb(0x19283b), 0.),
                linear_color_stop(rgb(0x080d15), 1.),
            ))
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
                // Diffuse color behind the translucent surfaces.
                div()
                    .absolute()
                    .top(px(30.))
                    .right(px(-115.))
                    .size(px(370.))
                    .rounded_full()
                    .bg(rgba(0x256c7530))
                    .shadow(vec![
                        BoxShadow::new(px(0.), px(0.), rgba(0x30888c40).into())
                            .blur_radius(px(100.)),
                    ]),
            )
            .child(
                div()
                    .id("dashboard-content")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .px(px(26.))
                    .pt(px(23.))
                    .pb(px(16.))
                    .gap(px(15.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(13.))
                            .child(
                                div()
                                    .size(px(48.))
                                    .rounded(px(13.))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgba(BORDER))
                                    .when_some(self.logo.clone(), |style, logo| {
                                        style.child(
                                            img(ImageSource::Render(logo))
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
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
                            .bg(rgba(0x080e19a8))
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
                            .p(px(19.))
                            .flex()
                            .flex_col()
                            .gap(px(13.))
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
                                            .child(snapshot.selected.version()),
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
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .px(px(12.))
                                    .h(px(37.))
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(rgba(0xffffff12))
                                    .bg(rgba(0x09111d77))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(MUTED_HEX))
                                            .child("Bağlantı profili"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(profile),
                                    ),
                            )
                            .child(
                                div()
                                    .id("primary-action")
                                    .role(Role::Button)
                                    .aria_label(snapshot.action_label)
                                    .track_focus(&self.primary_focus)
                                    .w_full()
                                    .h(px(52.))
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
                            .py(px(14.))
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
                            .whitespace_normal()
                            .child(error)
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(rgb(MUTED_HEX))
                            .child("Küçültünce tepside çalışır. Kapatınca bağlantı durur.")
                            .into_any_element()
                    }),
            )
    }
}

fn power_orb(glow: f32, status: Rgba) -> impl IntoElement {
    let highlight = mix(rgb(0x6b839d), status, glow);
    let rim = mix(rgba(0xffffff22), highlight, glow * 0.42);
    div()
        .size(px(108.))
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
                .size(px(90.))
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
    selected: Motor,
    active: Option<Motor>,
    starting: bool,
    startup: Option<Motor>,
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
                format!("{} hazırlanıyor.", snapshot.selected.name()),
                rgb(MINT_HEX),
            )
        } else {
            (
                "Etkin",
                format!("{} arka planda çalışıyor.", snapshot.selected.name()),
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
            format!("{} etkin. Bu motora geçebilirsiniz.", active.name()),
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
