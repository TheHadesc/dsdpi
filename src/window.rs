use std::{
    cell::RefCell,
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
    time::Duration,
};

use gpui::{
    App, AppContext as _, AsyncApp, Bounds, QuitMode, TitlebarOptions, WeakEntity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions, WindowVisibility, px,
    size,
};
use gpui_platform_windows::WindowsPlatform;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT,
        WPARAM,
    },
    Graphics::Dwm::DwmSetWindowAttribute,
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW,
            DefWindowProcW, DestroyMenu, DestroyWindow, FindWindowW, GetCursorPos,
            GetSystemMetrics, HICON, ICON_BIG, ICON_SMALL, IMAGE_ICON, IsIconic, IsWindowVisible,
            LR_SHARED, LoadIconW, LoadImageW, MB_ICONERROR, MB_OK, MF_SEPARATOR, MF_STRING,
            MSGFLT_ALLOW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW,
            RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SW_HIDE, SW_RESTORE, SW_SHOW,
            SendMessageW, SetForegroundWindow, ShowWindow, TPM_RIGHTBUTTON, TrackPopupMenu,
            UnregisterClassW, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY,
            WM_ENDSESSION, WM_LBUTTONUP, WM_NULL, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETICON,
            WNDCLASSW, WS_EX_TOOLWINDOW,
        },
    },
};

use crate::{
    controller::Controller, engine::Profile, install_update::PreparedUpdate, ui::Dashboard,
};
use windows_sys::Win32::UI::WindowsAndMessaging::MF_GRAYED;

const TITLE: &str = "DSDPİ";
const CLASS: &str = "dsdpi.MainWindow";
const MUTEX: &str = "Global\\dsdpi.Application";
const TRAY_EVENT: u32 = WM_APP + 1;
const SHOW_WINDOW: u32 = WM_APP + 2;
const HIDE_WINDOW: u32 = WM_APP + 3;
const SYNC_TRAY: u32 = WM_APP + 4;
const EXIT: usize = 103;
const OPEN: usize = 104;
const TRAY_TOGGLE: usize = 107;
const WIDTH: f32 = 540.0;
const HEIGHT: f32 = 690.0;
const POLL_INTERVAL: Duration = Duration::from_millis(300);

struct SingleInstanceMutex(HANDLE);

impl Drop for SingleInstanceMutex {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

struct Bridge {
    controller: Rc<RefCell<Controller>>,
    host_hwnd: HWND,
    gpui_hwnd: HWND,
    window_handle: Option<WindowHandle<Dashboard>>,
    dashboard: Option<WeakEntity<Dashboard>>,
    async_app: Option<AsyncApp>,
    window_icon: HICON,
    tray_icon: HICON,
    tray: bool,
    quitting: bool,
    shown_once: bool,
    pending_show: bool,
    taskbar_created: u32,
    last_tip: String,
    class_registered: bool,
}

thread_local! {
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    static PENDING_UPDATE: RefCell<Option<PreparedUpdate>> = const { RefCell::new(None) };
}

pub fn queue_update(update: PreparedUpdate) -> bool {
    let accepted = with_bridge(|bridge| {
        if bridge.quitting {
            return false;
        }
        bridge.quitting = true;
        true
    })
    .unwrap_or(false);
    if !accepted {
        return false;
    }
    PENDING_UPDATE.with_borrow_mut(|pending| *pending = Some(update));
    true
}

pub fn accepting_actions() -> bool {
    with_bridge(|bridge| !bridge.quitting).unwrap_or(false)
}

fn begin_exit() {
    with_bridge(|bridge| bridge.quitting = true);
    // A user exit or Windows session shutdown cancels a pending update handoff.
    PENDING_UPDATE.with_borrow_mut(Option::take);
}

fn with_bridge<R>(f: impl FnOnce(&mut Bridge) -> R) -> Option<R> {
    BRIDGE.with_borrow_mut(|slot| slot.as_mut().map(f))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn write_tip(dest: &mut [u16], text: &str) {
    let encoded: Vec<u16> = text.encode_utf16().collect();
    let len = encoded.len().min(dest.len().saturating_sub(1));
    dest[..len].copy_from_slice(&encoded[..len]);
    if len < dest.len() {
        dest[len] = 0;
    }
}

fn raw_hwnd(window: &Window) -> Option<HWND> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as HWND),
        _ => None,
    }
}

fn tray_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

fn add_tray(window: HWND, icon: HICON) -> bool {
    let mut data = tray_data(window);
    data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
    data.hIcon = icon;
    data.uCallbackMessage = TRAY_EVENT;
    write_tip(&mut data.szTip, TITLE);
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 }
}

fn set_tray_tip(window: HWND, tip: &str) -> bool {
    let mut data = tray_data(window);
    data.uFlags = NIF_TIP;
    write_tip(&mut data.szTip, tip);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
}

fn delete_tray(window: HWND) {
    if !window.is_null() {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &tray_data(window));
        }
    }
}

fn tray_tip(controller: &Controller) -> String {
    if controller.error.is_some() {
        "DSDPİ · Dikkat gerekiyor".to_owned()
    } else if controller.testing {
        "DSDPİ · Profil testi sürüyor".to_owned()
    } else if controller.started.is_some() {
        "DSDPİ · Başlatılıyor".to_owned()
    } else if let Some(profile) = controller.active_profile() {
        format!(
            "DSDPİ · {} · {}",
            profile.motor.name(),
            profile.level.name()
        )
    } else {
        "DSDPİ · Bağlantı kapalı".to_owned()
    }
}

fn post_sync_tray(force: bool) {
    let host_hwnd = with_bridge(|bridge| bridge.host_hwnd).unwrap_or(null_mut());
    if !host_hwnd.is_null() {
        unsafe {
            PostMessageW(host_hwnd, SYNC_TRAY, usize::from(force), 0);
        }
    }
}

fn post_show_window() {
    let host_hwnd = with_bridge(|bridge| bridge.host_hwnd).unwrap_or(null_mut());
    if !host_hwnd.is_null() {
        unsafe {
            PostMessageW(host_hwnd, SHOW_WINDOW, 0, 0);
        }
    }
}

fn notify_dashboard() {
    let info = with_bridge(|bridge| (bridge.async_app.clone(), bridge.dashboard.clone()));
    let Some((Some(async_app), Some(dashboard))) = info else {
        return;
    };
    async_app
        .spawn(async move |cx| {
            if let Some(dashboard) = dashboard.upgrade() {
                cx.update(|cx| {
                    dashboard.update(cx, |_, cx| cx.notify());
                });
            }
        })
        .detach();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShowAction {
    Skip,
    Defer,
    FirstShow,
    Restore,
}

fn show_action(quitting: bool, window_ready: bool, shown_once: bool) -> ShowAction {
    if quitting {
        ShowAction::Skip
    } else if !window_ready {
        ShowAction::Defer
    } else if !shown_once {
        ShowAction::FirstShow
    } else {
        ShowAction::Restore
    }
}

fn should_show_window_after_tray_loss(
    quitting: bool,
    hwnd_ready: bool,
    visible: bool,
    iconic: bool,
) -> bool {
    !quitting && (!hwnd_ready || !visible || iconic)
}

fn show_gpui_window() {
    let info = with_bridge(|bridge| {
        let window_ready = !bridge.gpui_hwnd.is_null() && bridge.window_handle.is_some();
        match show_action(bridge.quitting, window_ready, bridge.shown_once) {
            ShowAction::Skip => None,
            ShowAction::Defer => {
                bridge.pending_show = true;
                None
            }
            ShowAction::FirstShow => {
                bridge.shown_once = true;
                Some((
                    bridge.gpui_hwnd,
                    bridge.window_handle,
                    bridge.async_app.clone(),
                    true,
                ))
            }
            ShowAction::Restore => Some((
                bridge.gpui_hwnd,
                bridge.window_handle,
                bridge.async_app.clone(),
                false,
            )),
        }
    })
    .flatten();
    let Some((gpui_hwnd, window_handle, async_app, first_show)) = info else {
        return;
    };

    if first_show {
        if let (Some(async_app), Some(window_handle)) = (async_app, window_handle) {
            async_app
                .spawn(async move |cx| {
                    if !accepting_actions() {
                        return;
                    }
                    if window_handle
                        .update(cx, |_, window, _| {
                            window.activate_window();
                        })
                        .is_ok()
                        && accepting_actions()
                    {
                        // Ensure the previously hidden startup window is visible on first restore.
                        unsafe {
                            ShowWindow(gpui_hwnd, SW_RESTORE);
                            SetForegroundWindow(gpui_hwnd);
                        }
                    }
                })
                .detach();
        } else {
            unsafe {
                ShowWindow(gpui_hwnd, SW_SHOW);
                SetForegroundWindow(gpui_hwnd);
            }
        }
        return;
    }

    unsafe {
        if IsIconic(gpui_hwnd) != 0 || IsWindowVisible(gpui_hwnd) == 0 {
            ShowWindow(gpui_hwnd, SW_RESTORE);
        } else {
            ShowWindow(gpui_hwnd, SW_SHOW);
        }
        SetForegroundWindow(gpui_hwnd);
    }
    if let (Some(async_app), Some(window_handle)) = (async_app, window_handle) {
        async_app
            .spawn(async move |cx| {
                let _ = window_handle.update(cx, |_, window, _| {
                    window.refresh();
                });
            })
            .detach();
    }
}

pub fn request_window_close() {
    if let Some(hwnd) = with_bridge(|bridge| bridge.gpui_hwnd).filter(|hwnd| !hwnd.is_null()) {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

fn handle_hide_window(close_requested: bool) {
    let (tray, gpui_hwnd) =
        with_bridge(|bridge| (!bridge.quitting && bridge.tray, bridge.gpui_hwnd))
            .unwrap_or((false, null_mut()));
    if tray
        && !gpui_hwnd.is_null()
        && unsafe {
            IsWindowVisible(gpui_hwnd) != 0 && (close_requested || IsIconic(gpui_hwnd) != 0)
        }
    {
        unsafe {
            ShowWindow(gpui_hwnd, SW_HIDE);
        }
    }
}

fn sync_tray_tip(host_hwnd: HWND, force: bool) {
    let info = with_bridge(|bridge| {
        if bridge.quitting {
            return None;
        }
        let tip = tray_tip(&bridge.controller.borrow());
        Some((
            bridge.tray,
            bridge.tray_icon,
            bridge.gpui_hwnd,
            tip,
            bridge.last_tip.clone(),
        ))
    })
    .flatten();
    let Some((tray, icon, gpui_hwnd, tip, last_tip)) = info else {
        return;
    };
    if !tray {
        return;
    }
    if !force && tip == last_tip {
        return;
    }

    if set_tray_tip(host_hwnd, &tip) {
        let _ = with_bridge(|bridge| bridge.last_tip = tip);
        return;
    }

    let restored = add_tray(host_hwnd, icon);
    let _ = with_bridge(|bridge| {
        bridge.tray = restored;
        bridge.last_tip.clear();
    });
    if restored {
        if set_tray_tip(host_hwnd, &tip) {
            let _ = with_bridge(|bridge| bridge.last_tip = tip);
        }
    } else {
        let (hwnd_ready, visible, iconic) = if gpui_hwnd.is_null() {
            (false, false, false)
        } else {
            unsafe {
                (
                    true,
                    IsWindowVisible(gpui_hwnd) != 0,
                    IsIconic(gpui_hwnd) != 0,
                )
            }
        };
        if should_show_window_after_tray_loss(!accepting_actions(), hwnd_ready, visible, iconic) {
            show_gpui_window();
        }
    }
}

fn handle_taskbar_created(host_hwnd: HWND) {
    let Some(icon) = with_bridge(|bridge| (!bridge.quitting).then_some(bridge.tray_icon)).flatten()
    else {
        return;
    };
    let restored = add_tray(host_hwnd, icon);
    let _ = with_bridge(|bridge| {
        bridge.tray = restored;
        bridge.last_tip.clear();
    });
    if restored {
        sync_tray_tip(host_hwnd, true);
    } else {
        show_gpui_window();
    }
}

fn tray_menu(host_hwnd: HWND) {
    let label = with_bridge(|bridge| {
        if bridge.quitting {
            return None;
        }
        let ctrl = bridge.controller.borrow();
        if ctrl.testing {
            return Some(("Profil testi sürüyor".into(), MF_GRAYED));
        }
        let label = match ctrl.active_profile() {
            Some(profile) => format!("{} · {} durdur", profile.motor.name(), profile.level.name()),
            None => {
                let profile = ctrl.selected_profile();
                format!("{} · {} başlat", profile.motor.name(), profile.level.name())
            }
        };
        Some((label, 0))
    })
    .flatten();
    let Some((label, flags)) = label else {
        return;
    };
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        AppendMenuW(menu, MF_STRING, OPEN, wide("DSDPİ’yi aç").as_ptr());
        AppendMenuW(menu, MF_STRING | flags, TRAY_TOGGLE, wide(&label).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, EXIT, wide("Çıkış").as_ptr());
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        SetForegroundWindow(host_hwnd);
        TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            host_hwnd,
            null(),
        );
        PostMessageW(host_hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

fn handle_tray_toggle(host_hwnd: HWND) {
    let Some(controller) =
        with_bridge(|bridge| (!bridge.quitting).then(|| bridge.controller.clone())).flatten()
    else {
        return;
    };
    let succeeded = {
        let mut ctrl = controller.borrow_mut();
        if ctrl.testing {
            return;
        }
        if ctrl.active().is_some() {
            ctrl.stop()
        } else {
            ctrl.start();
            ctrl.active().is_some()
        }
    };
    if !succeeded {
        show_gpui_window();
    }
    notify_dashboard();
    sync_tray_tip(host_hwnd, true);
}

fn handle_tray_exit(host_hwnd: HWND) {
    let info = with_bridge(|bridge| (bridge.controller.clone(), bridge.async_app.clone()));
    let Some((controller, async_app)) = info else {
        return;
    };
    let stopped = controller.borrow_mut().stop();
    if stopped {
        begin_exit();
        delete_tray(host_hwnd);
        let _ = with_bridge(|bridge| {
            bridge.tray = false;
            bridge.last_tip.clear();
        });
        if let Some(async_app) = async_app {
            async_app
                .spawn(async move |cx| {
                    cx.update(|cx| cx.quit());
                })
                .detach();
        } else {
            unsafe {
                PostQuitMessage(0);
            }
        }
    } else {
        show_gpui_window();
        notify_dashboard();
        sync_tray_tip(host_hwnd, true);
    }
}

fn handle_session_end(host_hwnd: HWND) {
    begin_exit();
    delete_tray(host_hwnd);
    cleanup_bridge();
    unsafe {
        PostQuitMessage(0);
    }
}

fn cleanup_bridge() {
    let Some(bridge) = BRIDGE.with_borrow_mut(|slot| slot.take()) else {
        return;
    };
    delete_tray(bridge.host_hwnd);
    let _ = bridge.controller.borrow_mut().stop();
    if !bridge.host_hwnd.is_null() {
        unsafe {
            DestroyWindow(bridge.host_hwnd);
        }
    }
    if bridge.class_registered {
        unsafe {
            let instance = GetModuleHandleW(null());
            UnregisterClassW(wide(CLASS).as_ptr(), instance);
        }
    }
}

fn create_host_window() -> std::io::Result<(HWND, HICON, HICON, u32)> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let window_icon = LoadIconW(instance, 1 as _);
        let tray_icon = LoadImageW(
            instance,
            1 as _,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        ) as HICON;
        let tray_icon = if tray_icon.is_null() {
            window_icon
        } else {
            tray_icon
        };
        let class_name = wide(CLASS);
        let class = WNDCLASSW {
            lpfnWndProc: Some(host_window_proc),
            hInstance: instance,
            hIcon: window_icon,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // Hidden top-level window so FindWindowW, TaskbarCreated, and WM_ENDSESSION reach it.
        let host_hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            wide(TITLE).as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if host_hwnd.is_null() {
            let error = std::io::Error::last_os_error();
            UnregisterClassW(class_name.as_ptr(), instance);
            return Err(error);
        }
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        if taskbar_created != 0 {
            ChangeWindowMessageFilterEx(host_hwnd, taskbar_created, MSGFLT_ALLOW, null_mut());
        }
        ChangeWindowMessageFilterEx(host_hwnd, SHOW_WINDOW, MSGFLT_ALLOW, null_mut());
        Ok((host_hwnd, window_icon, tray_icon, taskbar_created))
    }
}

unsafe extern "system" fn host_window_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND => match w & 0xffff {
                OPEN => show_gpui_window(),
                TRAY_TOGGLE => handle_tray_toggle(window),
                EXIT => handle_tray_exit(window),
                _ => (),
            },
            SHOW_WINDOW => show_gpui_window(),
            HIDE_WINDOW => handle_hide_window(w != 0),
            SYNC_TRAY => sync_tray_tip(window, w != 0),
            TRAY_EVENT => match l as u32 {
                WM_LBUTTONUP => show_gpui_window(),
                WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(window),
                _ => (),
            },
            WM_CLOSE => handle_tray_exit(window),
            WM_QUERYENDSESSION => return 1,
            WM_ENDSESSION => {
                if w != 0 {
                    handle_session_end(window);
                }
            }
            WM_DESTROY => {
                delete_tray(window);
                let _ = with_bridge(|bridge| {
                    if bridge.host_hwnd == window {
                        bridge.host_hwnd = null_mut();
                        bridge.tray = false;
                        bridge.last_tip.clear();
                    }
                });
            }
            other => {
                let taskbar = with_bridge(|bridge| bridge.taskbar_created).unwrap_or(0);
                if taskbar != 0 && other == taskbar {
                    handle_taskbar_created(window);
                } else {
                    return DefWindowProcW(window, message, w, l);
                }
            }
        }
        0
    }
}

pub fn run(startup: bool, profile: Profile, explicit_level: bool) {
    let mutex = unsafe { CreateMutexW(null(), 0, wide(MUTEX).as_ptr()) };
    let status = unsafe { GetLastError() };
    if mutex.is_null() || status == ERROR_ALREADY_EXISTS {
        unsafe {
            let existing = FindWindowW(wide(CLASS).as_ptr(), null());
            if !startup && !existing.is_null() {
                PostMessageW(existing, SHOW_WINDOW, 0, 0);
            }
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
        }
        return;
    }
    let _mutex = SingleInstanceMutex(mutex);

    let controller = Rc::new(RefCell::new(Controller::new(
        profile,
        startup || explicit_level,
    )));
    let run_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    let controller_for_app = controller.clone();
    let run_error_for_app = run_error.clone();

    let platform = match WindowsPlatform::new(false) {
        Ok(platform) => platform,
        Err(error) => {
            unsafe {
                MessageBoxW(
                    null_mut(),
                    wide(&format!("GPUI Windows arayüzü açılamadı. {error}")).as_ptr(),
                    wide(TITLE).as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
            return;
        }
    };
    gpui::Application::with_platform(Rc::new(platform))
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            let (host_hwnd, window_icon, tray_icon, taskbar_created) = match create_host_window() {
                Ok(host) => host,
                Err(error) => {
                    *run_error_for_app.borrow_mut() = Some(error.to_string());
                    cx.quit();
                    return;
                }
            };

            let tray = add_tray(host_hwnd, tray_icon);

            let show_initially = !startup || !tray;
            BRIDGE.with_borrow_mut(|slot| {
                *slot = Some(Bridge {
                    controller: controller_for_app.clone(),
                    host_hwnd,
                    gpui_hwnd: null_mut(),
                    window_handle: None,
                    dashboard: None,
                    async_app: Some(cx.to_async()),
                    window_icon,
                    tray_icon,
                    tray,
                    quitting: false,
                    shown_once: show_initially,
                    pending_show: false,
                    taskbar_created,
                    last_tip: String::new(),
                    class_registered: true,
                });
            });

            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            cx.on_app_quit(|_cx| {
                cleanup_bridge();
                async {}
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                focus: show_initially,
                show: show_initially,
                is_resizable: false,
                is_minimizable: true,
                window_background: WindowBackgroundAppearance::Opaque,
                ..Default::default()
            };

            let controller_for_window = controller_for_app.clone();
            let open_task = cx.open_window(options, move |window, cx| {
                let gpui_hwnd = raw_hwnd(window).unwrap_or(null_mut());
                let dashboard =
                    cx.new(|cx| Dashboard::new(controller_for_window.clone(), window, cx));
                let weak_dashboard = dashboard.downgrade();

                let _ = with_bridge(|bridge| {
                    bridge.gpui_hwnd = gpui_hwnd;
                    bridge.dashboard = Some(weak_dashboard.clone());
                });

                cx.observe(&dashboard, move |_, _| {
                    post_sync_tray(false);
                })
                .detach();

                let controller_for_close = controller_for_window.clone();
                let dashboard_for_close = weak_dashboard.clone();
                window.on_window_should_close(cx, move |_window, cx| {
                    if with_bridge(|bridge| bridge.quitting).unwrap_or(true) {
                        return true;
                    }
                    // Keep the GPUI window and engine alive while the tray can restore it.
                    // Post the hide to the host to avoid re-entering GPUI's close callback.
                    let hide_posted = with_bridge(|bridge| {
                        bridge.tray
                            && !bridge.host_hwnd.is_null()
                            && !bridge.gpui_hwnd.is_null()
                            && unsafe { PostMessageW(bridge.host_hwnd, HIDE_WINDOW, 1, 0) != 0 }
                    })
                    .unwrap_or(false);
                    if hide_posted {
                        return false;
                    }
                    // If the tray is unavailable, a normal close remains a safe exit.
                    let stopped = controller_for_close.borrow_mut().stop();
                    if stopped {
                        begin_exit();
                        true
                    } else {
                        if let Some(dashboard) = dashboard_for_close.upgrade() {
                            dashboard.update(cx, |_, cx| cx.notify());
                        }
                        post_show_window();
                        post_sync_tray(true);
                        false
                    }
                });

                window
                    .observe_window_visibility(move |visibility, _window, _cx| {
                        if visibility == WindowVisibility::Hidden {
                            let (host_hwnd, gpui_hwnd, tray) = with_bridge(|bridge| {
                                (bridge.host_hwnd, bridge.gpui_hwnd, bridge.tray)
                            })
                            .unwrap_or((null_mut(), null_mut(), false));
                            if tray
                                && !host_hwnd.is_null()
                                && !gpui_hwnd.is_null()
                                && unsafe {
                                    IsIconic(gpui_hwnd) != 0 && IsWindowVisible(gpui_hwnd) != 0
                                }
                            {
                                unsafe {
                                    PostMessageW(host_hwnd, HIDE_WINDOW, 0, 0);
                                }
                            }
                        }
                    })
                    .detach();

                dashboard
            });

            let run_error_for_open = run_error_for_app.clone();
            let controller_for_open = controller_for_app.clone();
            cx.spawn(async move |cx| {
                match open_task.await {
                    Ok(window_handle) => {
                        let setup = with_bridge(|bridge| {
                            bridge.window_handle = Some(window_handle);
                            let pending_show = bridge.pending_show;
                            bridge.pending_show = false;
                            (
                                bridge.gpui_hwnd,
                                bridge.window_icon,
                                bridge.tray_icon,
                                pending_show,
                            )
                        });
                        if let Some((gpui_hwnd, window_icon, tray_icon, pending_show)) = setup {
                            if gpui_hwnd.is_null() {
                                *run_error_for_open.borrow_mut() =
                                    Some("Windows pencere tanıtıcısı alınamadı.".into());
                                let _ = cx.update(|cx| cx.quit());
                                return;
                            }
                            {
                                unsafe {
                                    let dark = 1i32;
                                    DwmSetWindowAttribute(
                                        gpui_hwnd,
                                        20,
                                        (&dark as *const i32).cast(),
                                        size_of::<i32>() as u32,
                                    );
                                    if !tray_icon.is_null() {
                                        SendMessageW(
                                            gpui_hwnd,
                                            WM_SETICON,
                                            ICON_SMALL as WPARAM,
                                            tray_icon as LPARAM,
                                        );
                                    }
                                    if !window_icon.is_null() {
                                        SendMessageW(
                                            gpui_hwnd,
                                            WM_SETICON,
                                            ICON_BIG as WPARAM,
                                            window_icon as LPARAM,
                                        );
                                    }
                                }
                            }
                            if pending_show {
                                post_show_window();
                            }
                            // Start only after GPUI has successfully opened a controllable window.
                            if startup && accepting_actions() {
                                let started = {
                                    let mut controller = controller_for_open.borrow_mut();
                                    controller.start();
                                    controller.active().is_some()
                                };
                                if !started {
                                    post_show_window();
                                }
                                notify_dashboard();
                            }
                        }
                        post_sync_tray(true);
                    }
                    Err(error) => {
                        *run_error_for_open.borrow_mut() = Some(error.to_string());
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }

                loop {
                    cx.background_executor().timer(POLL_INTERVAL).await;
                    let Some((controller, dashboard, host_hwnd, last_tip)) =
                        with_bridge(|bridge| {
                            (!bridge.quitting).then(|| {
                                (
                                    bridge.controller.clone(),
                                    bridge.dashboard.clone(),
                                    bridge.host_hwnd,
                                    bridge.last_tip.clone(),
                                )
                            })
                        })
                        .flatten()
                    else {
                        break;
                    };
                    let (changed, tip) = {
                        let mut ctrl = controller.borrow_mut();
                        let changed = ctrl.poll();
                        let tip = tray_tip(&ctrl);
                        (changed, tip)
                    };
                    if changed {
                        if let Some(dashboard) = dashboard.and_then(|weak| weak.upgrade()) {
                            cx.update(|cx| {
                                dashboard.update(cx, |_, cx| cx.notify());
                            });
                        }
                        if !host_hwnd.is_null() {
                            unsafe {
                                PostMessageW(host_hwnd, SYNC_TRAY, 1, 0);
                            }
                        }
                    } else if tip != last_tip && !host_hwnd.is_null() {
                        unsafe {
                            PostMessageW(host_hwnd, SYNC_TRAY, 0, 0);
                        }
                    }
                }
            })
            .detach();
        });

    cleanup_bridge();
    // Ensure the engine/job handle is released even if the GPUI loop exits unexpectedly.
    let stopped = controller.borrow_mut().stop();
    drop(controller);

    if let Some(update) = PENDING_UPDATE.with_borrow_mut(Option::take) {
        let result = if stopped {
            update.launch()
        } else {
            Err(std::io::Error::other("DPI motoru durdurulamadı."))
        };
        if let Err(error) = result {
            unsafe {
                MessageBoxW(
                    null_mut(),
                    wide(&format!("Güncelleme kurulumu başlatılamadı. {error}")).as_ptr(),
                    wide(TITLE).as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }

    if let Some(error) = run_error.borrow_mut().take() {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(&format!("DSDPİ açılamadı. {error}")).as_ptr(),
                wide(TITLE).as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_tip_nul_terminates_and_truncates_safely() {
        let mut buf = [0xFFFFu16; 8];
        write_tip(&mut buf, "DSDPİ");
        assert_eq!(
            &buf[..6],
            &[
                b'D' as u16,
                b'S' as u16,
                b'D' as u16,
                b'P' as u16,
                'İ' as u16,
                0
            ]
        );

        let mut small = [0xFFFFu16; 4];
        write_tip(&mut small, "DSDPİ · Bağlantı");
        assert_eq!(small, [b'D' as u16, b'S' as u16, b'D' as u16, 0]);

        let mut empty = [];
        write_tip(&mut empty, "DSDPİ");
    }

    #[test]
    fn show_action_defers_until_window_handle_and_hwnd_are_ready() {
        assert_eq!(show_action(true, true, false), ShowAction::Skip);
        assert_eq!(show_action(true, false, false), ShowAction::Skip);
        assert_eq!(show_action(false, false, false), ShowAction::Defer);
        assert_eq!(show_action(false, false, true), ShowAction::Defer);
        assert_eq!(show_action(false, true, false), ShowAction::FirstShow);
        assert_eq!(show_action(false, true, true), ShowAction::Restore);
    }

    #[test]
    fn tray_loss_recovery_shows_hidden_iconic_or_unready_windows_only_while_running() {
        assert!(should_show_window_after_tray_loss(
            false, false, false, false
        ));
        assert!(should_show_window_after_tray_loss(
            false, true, false, false
        ));
        assert!(should_show_window_after_tray_loss(false, true, true, true));
        assert!(!should_show_window_after_tray_loss(
            false, true, true, false
        ));
        assert!(!should_show_window_after_tray_loss(
            true, false, false, false
        ));
        assert!(!should_show_window_after_tray_loss(true, true, false, true));
    }
}
