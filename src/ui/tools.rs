use super::*;
use crate::preferences::{Lists, Working};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Home,
    Tests,
    Saved,
    Sites,
}

#[derive(Clone, Copy)]
enum Action {
    Page(Page),
    Diagnose,
    Scan,
    Toggle,
    Save,
    Clear,
    Select(Profile),
}

pub(super) struct Tools {
    pub page: Page,
    focus: Vec<FocusHandle>,
    pub working: Working,
    pub lists: Lists,
    draft_enabled: bool,
    include: Entity<Address>,
    exclude: Entity<Address>,
    message: String,
    load_error: String,
    pub busy: bool,
    progress: Option<Rc<Cell<usize>>>,
}

impl Tools {
    pub fn new(cx: &mut Context<Dashboard>) -> Self {
        let mut message = String::new();
        let lists = Lists::load().unwrap_or_else(|err| {
            message = err;
            Lists::default()
        });
        let working = Working::load().unwrap_or_else(|err| {
            message = err;
            Working::default()
        });
        let include_focus = cx.focus_handle().tab_index(25).tab_stop(true);
        let exclude_focus = cx.focus_handle().tab_index(26).tab_stop(true);
        Self {
            page: Page::Home,
            focus: (15..=24)
                .chain(27..=31)
                .map(|i| cx.focus_handle().tab_index(i).tab_stop(true))
                .collect(),
            working,
            draft_enabled: lists.enabled,
            include: cx.new(|_| Address::domains(include_focus, "Hostlist", &lists.include)),
            exclude: cx.new(|_| Address::domains(exclude_focus, "Excludelist", &lists.exclude)),
            lists,
            load_error: message,
            message: String::new(),
            busy: false,
            progress: None,
        }
    }
}

impl Dashboard {
    fn tool_button(
        &self,
        index: usize,
        label: &str,
        action: Action,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(("tool", index))
            .role(Role::Button)
            .aria_label(label.to_owned())
            .track_focus(&self.tools.focus[index])
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .h(px(36.))
            .px(px(13.))
            .rounded_full()
            .border_1()
            .border_color(rgba(BORDER))
            .bg(rgb(if active { ACCENT } else { 0x202125 }))
            .text_color(rgb(if active { ON_ACCENT } else { TEXT_HEX }))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(12.))
            .line_height(px(18.))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(FOCUS)))
            .focus_visible(|s| s.border_color(rgb(FOCUS)))
            .on_click(cx.listener(move |this, _, _, cx| this.tool_action(action, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if is_activate_key(event) {
                    this.tool_action(action, cx);
                    cx.stop_propagation();
                }
            }))
            .child(label.to_owned())
    }

    pub(super) fn tools_link(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, page) = if self.tools.page == Page::Home {
            ("Araçlar", Page::Tests)
        } else {
            ("‹ Ana ekran", Page::Home)
        };
        self.tool_button(0, label, Action::Page(page), false, cx)
    }

    fn tool_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if !crate::window::accepting_actions() {
            return;
        }
        match action {
            Action::Page(page) => {
                if self.tools.page != page {
                    self.tools.message.clear();
                }
                self.tools.page = page;
            }
            Action::Scan if self.profile_test_cancel.is_some() => self.profile_test_action(cx),
            _ if self.controller.borrow().testing || self.tools.busy => return,
            Action::Scan | Action::Diagnose => self.run_tool(matches!(action, Action::Scan), cx),
            Action::Toggle => {
                self.tools.draft_enabled = !self.tools.draft_enabled;
                self.tools.message = "Değişikliği uygulamak için kaydedin.".into();
            }
            Action::Save => {
                if self.controller.borrow().active() == Some(Motor::Zapret) {
                    self.tools.message = "Kaydetmeden önce Zapret 2’yi durdurun.".into();
                } else {
                    let result = if self.tools.draft_enabled {
                        Lists::new(
                            true,
                            &self.tools.include.read(cx).text,
                            &self.tools.exclude.read(cx).text,
                        )
                    } else {
                        Ok(Lists {
                            enabled: false,
                            ..self.tools.lists.clone()
                        })
                    }
                    .and_then(|lists| {
                        lists.save()?;
                        self.tools.lists = lists;
                        self.tools.load_error.clear();
                        Ok("Site ayarları kaydedildi.".to_owned())
                    });
                    self.tools.message = result.unwrap_or_else(|err| err);
                }
            }
            Action::Clear => {
                self.tools.message = self.tools.working.clear().err().unwrap_or_default();
            }
            Action::Select(profile) => {
                self.recommended = Some(profile);
                self.select_recommendation(cx);
                self.tools.page = Page::Home;
            }
        }
        cx.notify();
    }

    fn run_tool(&mut self, scan: bool, cx: &mut Context<Self>) {
        if matches!(self.update_status, UpdateStatus::Downloading) {
            return;
        }
        let url = match probe::target(&self.profile_address.read(cx).text) {
            Ok(url) => url,
            Err(err) => {
                self.profile_test_status = err;
                return;
            }
        };
        let host = url
            .host_str()
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_owned();
        self.recommended = None;
        if !scan {
            self.tools.busy = true;
            self.profile_test_status =
                "Windows DNS ve Cloudflare yanıtları karşılaştırılıyor…".into();
            let task = cx
                .background_executor()
                .spawn(async move { crate::diagnostics::check(&host) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |dashboard, cx| {
                    dashboard.tools.busy = false;
                    dashboard.profile_test_status = result.unwrap_or_else(|err| err);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if !self.tools.lists.applies(&host) {
            self.profile_test_status =
                "Site Zapret 2 filtresinin dışında. Önce site listesini düzenleyin.".into();
            return;
        }
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        self.tools.progress = Some(progress.clone());
        let watched = progress.clone();
        cx.spawn(async move |this, cx| {
            let mut last = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let running = this.update(cx, |dashboard, cx| {
                    if last != watched.get() {
                        last = watched.get();
                        cx.notify();
                    }
                    dashboard
                        .tools
                        .progress
                        .as_ref()
                        .is_some_and(|p| Rc::ptr_eq(p, &watched))
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        self.profile_test_cancel = Some(cancel.clone());
        self.profile_test_status = format!("{host} · Motorsuz erişim kontrol ediliyor…");
        let controller = self.controller.clone();
        controller.borrow_mut().testing = true;
        cx.spawn(async move |this, cx| {
            let result =
                profile_test::blockcheck(cx, controller.clone(), url, cancel, progress).await;
            controller.borrow_mut().testing = false;
            let _ = this.update(cx, |dashboard, cx| {
                dashboard.tools.progress = None;
                dashboard.profile_test_cancel = None;
                dashboard.profile_test_status = match result {
                    Err(err) => err,
                    Ok(found) => match dashboard.tools.working.remember(&found, &host, true) {
                        Err(err) => err,
                        Ok(()) if found.is_empty() => {
                            format!("{host} · Çalışan profil bulunamadı.")
                        }
                        Ok(()) => format!(
                            "{host} · {} profil kaydedildi. Çalışan profillerden seçebilirsiniz.",
                            found.len()
                        ),
                    },
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.tools.page;
        let mut tabs = div().flex().gap(px(7.));
        for (index, (label, target)) in [
            ("Testler", Page::Tests),
            ("Çalışan profiller", Page::Saved),
            ("Site listeleri", Page::Sites),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(div().flex_1().flex().flex_col().child(self.tool_button(
                index + 1,
                label,
                Action::Page(target),
                page == target,
                cx,
            )));
        }
        let mut body = panel()
            .flex()
            .flex_col()
            .p(px(18.))
            .gap(px(12.))
            .text_size(px(13.))
            .line_height(px(19.));
        let title = |text: &'static str| {
            div()
                .text_size(px(19.))
                .line_height(px(25.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let hint = |text: &'static str| div().text_color(rgb(MUTED_HEX)).child(text);
        match page {
            Page::Tests => {
                let mut status = self.profile_test_status.clone();
                if let Some(progress) = &self.tools.progress {
                    if progress.get() > 0
                        && !self.profile_test_cancel.as_ref().is_some_and(|c| c.get())
                    {
                        status = format!("Blockcheck · {}/6 profil deneniyor…", progress.get());
                    }
                }
                body = body.child(title("Bağlantı testleri"))
                    .child(self.profile_address.clone())
                    .child(self.tool_button(4, "DNS müdahalesini kontrol et", Action::Diagnose, false, cx))
                    .child(hint("Sadece alan adı Cloudflare’a gönderilir. Windows DNS ayarları değişmez. Farklı IP adresleri tek başına müdahale kanıtı değildir."))
                    .child(div().h(px(1.)).bg(rgba(BORDER)))
                    .child(title("Blockcheck"))
                    .child(hint("Önce motorsuz erişimi, ardından iki motorun altı profilini HTTPS üzerinden sınar. Test sırasında bağlantı kısa süreli kesilebilir."))
                    .child(self.tool_button(5, if self.profile_test_cancel.is_some() { "Testi iptal et" } else { "Tüm profilleri dene" }, Action::Scan, true, cx))
                    .child(div().text_color(rgb(FOCUS)).line_clamp(5).child(status));
            }
            Page::Saved => {
                body = body.child(title("Çalışan profiller")).child(hint("Her profilin son başarılı olduğu alan adı gösterilir. Seçtiğiniz profili ana ekrandan başlatabilirsiniz."));
                if self.tools.working.0.is_empty() {
                    body = body.child("Henüz kayıt yok. Hızlı test veya Blockcheck çalıştırın.");
                } else {
                    for (i, (profile, host)) in self.tools.working.0.iter().enumerate() {
                        body = body.child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(format!(
                                            "{} · {}",
                                            profile.motor.name(),
                                            profile.level.name()
                                        ))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(rgb(MUTED_HEX))
                                                .child(host.clone()),
                                        ),
                                )
                                .child(self.tool_button(
                                    6 + i,
                                    "Seç",
                                    Action::Select(*profile),
                                    false,
                                    cx,
                                )),
                        );
                    }
                    body = body.child(self.tool_button(
                        12,
                        "Kayıtları temizle",
                        Action::Clear,
                        false,
                        cx,
                    ));
                }
            }
            Page::Sites => {
                body = body.child(title("Zapret 2 site listeleri"))
                    .child(hint("Kapalıyken seçili profil tüm sitelerde çalışır. Bu ayar yalnızca Zapret 2 için geçerlidir."))
                    .child(self.tool_button(13, if self.tools.draft_enabled { "Site filtresi · Açık" } else { "Site filtresi · Kapalı" }, Action::Toggle, self.tools.draft_enabled, cx));
                if self.tools.draft_enabled {
                    body = body.child("Hostlist · Yalnızca bu siteler")
                        .child(self.tools.include.clone())
                        .child("Excludelist · Bu siteleri hariç tut")
                        .child(self.tools.exclude.clone())
                        .child(hint("Alan adlarını virgülle ayırın. Boş Hostlist tüm siteleri kapsar. Hariç tutulan alan adları ve alt alanları önceliklidir."));
                }
                body = body.child(self.tool_button(14, "Kaydet", Action::Save, true, cx));
            }
            Page::Home => unreachable!(),
        }
        if !self.tools.load_error.is_empty() {
            body = body.child(
                div()
                    .text_color(rgb(RED_HEX))
                    .child(self.tools.load_error.clone()),
            );
        }
        if page != Page::Tests && !self.tools.message.is_empty() {
            body = body.child(
                div()
                    .text_color(rgb(FOCUS))
                    .child(self.tools.message.clone()),
            );
        }
        div().flex().flex_col().gap(px(14.)).child(tabs).child(body)
    }
}
