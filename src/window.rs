use std::{
    cell::RefCell,
    io,
    mem::size_of,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
        Input::KeyboardAndMouse::SetFocus,
        Shell::*,
        WindowsAndMessaging::*,
    },
};

use crate::{
    engine::{self, Engine},
    ink::Ink,
};

const TITLE: &str = "DSDPİ";
const CLASS: &str = "dsdpi.MainWindow";
const MUTEX: &str = "Global\\dsdpi.Application";
const TRAY_EVENT: u32 = WM_APP + 1;
const SHOW_WINDOW: u32 = WM_APP + 2;
const PRIMARY: usize = 101;
const STARTUP: usize = 102;
const EXIT: usize = 103;
const OPEN: usize = 104;
const WIDTH: i32 = 526;
const HEIGHT: i32 = 560;
const BG: u32 = rgb(9, 9, 9);
const ENGINE_TIMER: usize = 1;
const INK_TIMER: usize = 2;
const CARD: u32 = rgb(22, 29, 42);
const BORDER: u32 = rgb(42, 56, 75);
const TEXT: u32 = rgb(241, 245, 249);
const MUTED: u32 = rgb(164, 178, 197);
const MINT: u32 = rgb(103, 232, 190);
const RED: u32 = rgb(251, 152, 158);

struct State {
    engine: Option<Engine>,
    started: Option<Instant>,
    startup: bool,
    error: Option<String>,
    primary: HWND,
    startup_button: HWND,
    icon: HICON,
    dpi: u32,
    tray: bool,
    taskbar_created: u32,
    ink: Ink,
}

thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(|state| f(state.as_mut().expect("window state")))
}

impl State {
    fn start(&mut self) {
        self.error = None;
        match Engine::start() {
            Ok(engine) => {
                self.engine = Some(engine);
                self.started = Some(Instant::now());
            }
            Err(error) => self.error = Some(format!("GoodbyeDPI başlatılamadı. {error}")),
        }
    }

    fn toggle(&mut self) {
        if self.engine.take().is_some() {
            self.started = None;
            self.error = None;
        } else {
            self.start();
        }
    }

    fn poll(&mut self) -> bool {
        if let Some(engine) = self.engine.as_mut() {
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
                    self.engine = None;
                    self.started = None;
                    self.error = Some(match result {
                        Err(error) => format!("Motor durumu okunamadı. {error}"),
                        _ => "GoodbyeDPI kapandı. Sürücü veya güvenlik yazılımı ayarlarını kontrol edin.".into(),
                    });
                    return true;
                }
            }
        }
        false
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | green << 8 | blue << 16
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

pub fn run(startup: bool) {
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide(MUTEX).as_ptr());
        let status = GetLastError();
        if mutex.is_null() || status == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(wide(CLASS).as_ptr(), null());
            if !startup && !existing.is_null() {
                PostMessageW(existing, SHOW_WINDOW, 0, 0);
            }
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            return;
        }
        if let Err(error) = run_window(startup) {
            MessageBoxW(
                null_mut(),
                wide(&format!("DSDPİ açılamadı. {error}")).as_ptr(),
                wide(TITLE).as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
        CloseHandle(mutex);
    }
}

unsafe fn run_window(startup: bool) -> io::Result<()> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let icon = LoadIconW(instance, 1 as _);
        let screen_dc = GetDC(null_mut());
        let dpi = if screen_dc.is_null() {
            96
        } else {
            let dpi = GetDeviceCaps(screen_dc, LOGPIXELSX as i32).max(1) as u32;
            ReleaseDC(null_mut(), screen_dc);
            dpi
        };
        let class_name = wide(CLASS);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        STATE.with_borrow_mut(|state| {
            *state = Some(State {
                engine: None,
                started: None,
                startup: engine::startup_enabled(),
                error: None,
                primary: null_mut(),
                startup_button: null_mut(),
                icon,
                dpi,
                tray: false,
                taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                ink: Ink::new(),
            })
        });
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: scale(WIDTH, dpi),
            bottom: scale(HEIGHT, dpi),
        };
        AdjustWindowRectEx(&mut bounds, style, 0, 0);
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide(TITLE).as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        let dark = 1i32;
        DwmSetWindowAttribute(
            window,
            20,
            (&dark as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let primary = button(
            window,
            PRIMARY,
            "Bağlantıyı başlat",
            [44, 290, 438, 49],
            dpi,
        );
        let startup_button = button(
            window,
            STARTUP,
            "Windows açılışında başlat",
            [382, 394, 100, 33],
            dpi,
        );
        if primary.is_null() || startup_button.is_null() {
            let error = io::Error::last_os_error();
            DestroyWindow(window);
            return Err(error);
        }
        let tray = add_tray(window, icon);
        with_state(|state| {
            state.primary = primary;
            state.startup_button = startup_button;
            state.tray = tray;
            if startup {
                state.start();
            }
        });
        refresh(window);
        if !startup || !tray {
            ShowWindow(window, SW_SHOW);
            SetFocus(primary);
        }
        SetTimer(window, ENGINE_TIMER, 300, None);
        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 => break,
                _ if IsDialogMessageW(window, &message) != 0 => (),
                _ => {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        Ok(())
    }
}

unsafe fn button(window: HWND, id: usize, text: &str, area: [i32; 4], dpi: u32) -> HWND {
    let [x, y, w, h] = area.map(|value| scale(value, dpi));
    unsafe {
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(text).as_ptr(),
            WS_VISIBLE | WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
            x,
            y,
            w,
            h,
            window,
            id as _,
            GetModuleHandleW(null()),
            null(),
        )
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
    let title = wide(TITLE);
    data.szTip[..title.len()].copy_from_slice(&title);
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 }
}

fn connection_label(state: &State) -> &'static str {
    if state.engine.is_some() {
        "Bağlantıyı durdur"
    } else {
        "Bağlantıyı başlat"
    }
}

fn refresh(window: HWND) {
    let (primary, startup, label, enabled, tray, tip) = with_state(|state| {
        (
            state.primary,
            state.startup_button,
            connection_label(state),
            state.startup,
            state.tray,
            if state.error.is_some() {
                "DSDPİ · Dikkat gerekiyor"
            } else if state.started.is_some() {
                "DSDPİ · Başlatılıyor"
            } else if state.engine.is_some() {
                "DSDPİ · Türkiye profili etkin"
            } else {
                "DSDPİ · Bağlantı kapalı"
            },
        )
    });
    unsafe {
        if tray {
            let mut data = tray_data(window);
            let tip = wide(tip);
            data.uFlags = NIF_TIP;
            data.szTip[..tip.len()].copy_from_slice(&tip);
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
        SetWindowTextW(primary, wide(label).as_ptr());
        let startup_label = if enabled {
            "Windows açılışında başlat: Açık"
        } else {
            "Windows açılışında başlat: Kapalı"
        };
        SetWindowTextW(startup, wide(startup_label).as_ptr());
        RedrawWindow(window, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

fn show(window: HWND) {
    unsafe {
        ShowWindow(window, SW_RESTORE);
        SetForegroundWindow(window);
        SetFocus(with_state(|state| state.primary));
    }
}

fn tray_menu(window: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let label = with_state(|state| connection_label(state));
        AppendMenuW(menu, MF_STRING, OPEN, wide("DSDPİ’yi aç").as_ptr());
        AppendMenuW(menu, MF_STRING, PRIMARY, wide(label).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, EXIT, wide("Çıkış").as_ptr());
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        SetForegroundWindow(window);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, cursor.x, cursor.y, 0, window, null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND => match w & 0xffff {
                PRIMARY => {
                    with_state(State::toggle);
                    refresh(window);
                }
                STARTUP => {
                    with_state(|state| match engine::set_startup(!state.startup) {
                        Ok(()) => {
                            state.startup = !state.startup;
                            state.error = None;
                        }
                        Err(error) => state.error = Some(error.to_string()),
                    });
                    refresh(window);
                }
                OPEN => show(window),
                EXIT => {
                    DestroyWindow(window);
                }
                _ => (),
            },
            SHOW_WINDOW => show(window),
            TRAY_EVENT => match l as u32 {
                WM_LBUTTONUP => show(window),
                WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(window),
                _ => (),
            },
            WM_CLOSE => {
                if with_state(|state| state.tray) {
                    ShowWindow(window, SW_HIDE);
                } else {
                    DestroyWindow(window);
                }
            }
            WM_DESTROY => {
                Shell_NotifyIconW(NIM_DELETE, &tray_data(window));
                with_state(|state| {
                    state.engine = None;
                });
                PostQuitMessage(0);
            }
            WM_SHOWWINDOW | WM_SIZE | WM_SETTINGCHANGE => {
                let visible = if message == WM_SHOWWINDOW {
                    w != 0
                } else {
                    IsWindowVisible(window) != 0
                };
                let minimized = if message == WM_SIZE {
                    w as u32 == SIZE_MINIMIZED
                } else {
                    IsIconic(window) != 0
                };
                update_ink_timer(window, visible && !minimized);
                return DefWindowProcW(window, message, w, l);
            }
            WM_TIMER if w == INK_TIMER => {
                if IsWindowVisible(window) != 0 && IsIconic(window) == 0 {
                    with_state(|state| state.ink.advance());
                    InvalidateRect(window, null(), 0);
                }
            }
            WM_TIMER if w == ENGINE_TIMER => {
                if with_state(State::poll) {
                    refresh(window);
                }
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                if !dc.is_null() {
                    with_state(|state| draw(window, dc, state));
                }
                EndPaint(window, &paint);
            }
            WM_DRAWITEM if w == PRIMARY || w == STARTUP => {
                let item = &*(l as *const DRAWITEMSTRUCT);
                with_state(|state| draw_button(item, state));
                return 1;
            }
            other => {
                let taskbar = with_state(|state| state.taskbar_created);
                if other == taskbar {
                    let icon = with_state(|state| state.icon);
                    let tray = add_tray(window, icon);
                    with_state(|state| state.tray = tray);
                    if tray {
                        refresh(window);
                    } else {
                        show(window);
                    }
                } else {
                    return DefWindowProcW(window, message, w, l);
                }
            }
        }
        0
    }
}

fn update_ink_timer(window: HWND, animate: bool) {
    unsafe {
        let mut system_animations = 0i32;
        if animate
            && SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut system_animations as *mut i32).cast(),
                0,
            ) != 0
            && system_animations != 0
        {
            SetTimer(window, INK_TIMER, 40, None);
        } else {
            KillTimer(window, INK_TIMER);
        }
    }
}

struct Canvas {
    dc: HDC,
    dpi: u32,
}

impl Canvas {
    fn rect(&self, [x, y, w, h]: [i32; 4]) -> RECT {
        let s = |value| scale(value, self.dpi);
        RECT {
            left: s(x),
            top: s(y),
            right: s(x + w),
            bottom: s(y + h),
        }
    }

    fn fill(&self, rectangle: RECT, color: u32) {
        unsafe {
            let brush = CreateSolidBrush(color);
            FillRect(self.dc, &rectangle, brush);
            DeleteObject(brush);
        }
    }

    fn rounded(&self, area: [i32; 4], radius: i32, fill: u32, border: u32) {
        let rectangle = self.rect(area);
        unsafe { self.rounded_pixels(rectangle, radius, fill, border) };
    }

    unsafe fn rounded_pixels(&self, bounds: RECT, radius: i32, fill: u32, border: u32) {
        unsafe {
            let brush = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, 1, border);
            let previous_brush = SelectObject(self.dc, brush);
            let previous_pen = SelectObject(self.dc, pen);
            let diameter = scale(radius * 2, self.dpi);
            RoundRect(
                self.dc,
                bounds.left,
                bounds.top,
                bounds.right,
                bounds.bottom,
                diameter,
                diameter,
            );
            SelectObject(self.dc, previous_pen);
            SelectObject(self.dc, previous_brush);
            DeleteObject(pen);
            DeleteObject(brush);
        }
    }

    fn text(&self, area: [i32; 4], content: &str, size: i32, weight: i32, color: u32, flags: u32) {
        self.text_pixels(self.rect(area), content, size, weight, color, flags);
    }

    fn text_pixels(
        &self,
        mut bounds: RECT,
        content: &str,
        size: i32,
        weight: i32,
        color: u32,
        flags: u32,
    ) {
        let content = wide(content);
        unsafe {
            let font = CreateFontW(
                -scale(size, self.dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                wide("Segoe UI").as_ptr(),
            );
            let previous = SelectObject(self.dc, font);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                content.as_ptr(),
                content.len() as i32 - 1,
                &mut bounds,
                flags | DT_NOPREFIX,
            );
            SelectObject(self.dc, previous);
            DeleteObject(font);
        }
    }
}

fn draw(window: HWND, dc: HDC, state: &State) {
    unsafe {
        let mut bounds = RECT::default();
        GetClientRect(window, &mut bounds);
        let buffer = CreateCompatibleDC(dc);
        if buffer.is_null() {
            return;
        }
        let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
        if bitmap.is_null() {
            DeleteDC(buffer);
            return;
        }
        let original = SelectObject(buffer, bitmap);
        let canvas = Canvas {
            dc: buffer,
            dpi: state.dpi,
        };
        if !state.ink.draw(buffer, bounds) {
            canvas.fill(bounds, BG);
        }
        draw_content(&canvas, state);
        BitBlt(dc, 0, 0, bounds.right, bounds.bottom, buffer, 0, 0, SRCCOPY);
        SelectObject(buffer, original);
        DeleteObject(bitmap);
        DeleteDC(buffer);
    }
}

fn draw_content(canvas: &Canvas, state: &State) {
    let line = DT_SINGLELINE | DT_VCENTER;
    let logo = canvas.rect([26, 25, 44, 44]);
    unsafe {
        DrawIconEx(
            canvas.dc,
            logo.left,
            logo.top,
            state.icon,
            logo.right - logo.left,
            logo.bottom - logo.top,
            0,
            null_mut(),
            DI_NORMAL,
        );
    }
    canvas.text([82, 24, 160, 28], TITLE, 25, 700, TEXT, line);
    canvas.text(
        [82, 51, 302, 20],
        "GoodbyeDPI bağlantı yöneticisi",
        13,
        400,
        MUTED,
        line,
    );

    canvas.rounded([26, 95, 474, 261], 18, CARD, BORDER);
    canvas.text([44, 115, 420, 20], "Bağlantı durumu", 14, 600, MUTED, line);
    let (heading, description, color) = if state.started.is_some() {
        ("Başlatılıyor", "GoodbyeDPI hazırlanıyor.", MINT)
    } else if state.engine.is_some() {
        ("Etkin", "GoodbyeDPI arka planda çalışıyor.", MINT)
    } else if state.error.is_some() {
        (
            "Dikkat gerekiyor",
            "Ayrıntıları aşağıda görebilirsiniz.",
            RED,
        )
    } else {
        (
            "Kapalı",
            "Bağlantıyı başlatarak Türkiye profilini etkinleştirin.",
            MUTED,
        )
    };
    canvas.rounded([44, 154, 10, 10], 5, color, color);
    canvas.text([65, 138, 411, 41], heading, 31, 650, TEXT, line);
    canvas.text([44, 184, 438, 24], description, 14, 400, MUTED, line);
    canvas.rounded([44, 225, 438, 48], 9, BG, BORDER);
    canvas.text([57, 225, 190, 48], "Bağlantı profili", 13, 500, MUTED, line);
    canvas.text(
        [263, 225, 205, 48],
        "Türkiye",
        14,
        650,
        TEXT,
        line | DT_RIGHT,
    );

    canvas.rounded([26, 373, 474, 76], 14, CARD, BORDER);
    canvas.text(
        [44, 387, 325, 23],
        "Windows açılışında başlat",
        15,
        650,
        TEXT,
        line,
    );
    canvas.text(
        [44, 415, 325, 17],
        "Oturum açınca Türkiye profili etkinleşir.",
        13,
        400,
        MUTED,
        line,
    );

    if let Some(error) = &state.error {
        canvas.rounded([26, 463, 474, 76], 12, rgb(45, 28, 38), rgb(99, 52, 68));
        canvas.text(
            [41, 475, 444, 53],
            error,
            13,
            500,
            RED,
            DT_WORDBREAK | DT_EDITCONTROL,
        );
    } else if state.tray {
        canvas.text(
            [26, 476, 474, 32],
            "Pencereyi kapattığınızda DSDPİ sistem tepsisinde çalışır.",
            13,
            400,
            MUTED,
            line | DT_CENTER,
        );
    }
}

fn draw_button(item: &DRAWITEMSTRUCT, state: &State) {
    let canvas = Canvas {
        dc: item.hDC,
        dpi: state.dpi,
    };
    let primary = item.CtlID as usize == PRIMARY;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let focus = item.itemState & ODS_FOCUS != 0;
    let (label, fill, color) = if primary && state.engine.is_none() {
        (
            connection_label(state),
            if pressed { rgb(76, 201, 156) } else { MINT },
            BG,
        )
    } else if primary {
        (
            connection_label(state),
            if pressed { BG } else { rgb(36, 48, 67) },
            TEXT,
        )
    } else if state.startup {
        ("Açık", if pressed { BG } else { rgb(22, 68, 64) }, MINT)
    } else {
        ("Kapalı", if pressed { BG } else { rgb(36, 48, 67) }, TEXT)
    };
    canvas.fill(item.rcItem, CARD);
    let mut bounds = item.rcItem;
    if focus {
        bounds.left += 3;
        bounds.top += 3;
        bounds.right -= 3;
        bounds.bottom -= 3;
        unsafe { DrawFocusRect(item.hDC, &item.rcItem) };
    }
    unsafe {
        canvas.rounded_pixels(
            bounds,
            9,
            fill,
            if primary && state.engine.is_none() {
                fill
            } else {
                BORDER
            },
        )
    };
    canvas.text_pixels(
        bounds,
        label,
        if primary { 15 } else { 13 },
        650,
        color,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );
}
