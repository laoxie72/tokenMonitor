//! Windows desktop overlay. Window handles and GDI objects stay on the UI thread.
use crate::data::{View, now};
use std::{
    fs,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicPtr, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::*},
    UI::{Accessibility::*, HiDpi::*, Shell::*, WindowsAndMessaging::*},
};

const TRAY: u32 = WM_APP + 1;
const ACTION: u32 = WM_APP + 2;
const FOLLOW: u32 = WM_APP + 3;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn compact(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1000000 => format!("{:.1}K", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}
fn percent(v: Option<f64>) -> String {
    v.map_or("—".into(), |x| format!("{:.1}%", x * 100.))
}
fn color(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
fn settings() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("TokenMonitor/desktop.txt")
}
static VIEW: LazyLock<Mutex<View>> = LazyLock::new(|| Mutex::new(View::default()));
static BAR: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(null_mut());
fn bar_handle() -> HWND {
    BAR.load(Ordering::Relaxed)
}
fn rows(v: &View, detail: bool) -> Vec<(String, String)> {
    let Some(s) = &v.stats else {
        return vec![(
            String::new(),
            if v.active.is_some() {
                "等待用量记录"
            } else if !v.pinned.is_empty() {
                "锁定会话不可用"
            } else {
                match v.route {
                    crate::route::Route::Local(_) => "等待会话日志",
                    crate::route::Route::Other => "请选择本地会话",
                    crate::route::Route::Unavailable => "无法识别会话",
                }
            }
            .into(),
        )];
    };
    let t = now();
    let rates = s.rates(t);
    let all = rates.map_or("—".into(), |(a, _)| format!("{a:.1} t/s"));
    let out = rates.map_or("—".into(), |(_, o)| format!("{o:.1} t/s"));
    let ttft = s.ttft.map_or("—".into(), |n| {
        if detail || n < 1000 {
            format!("{n} ms")
        } else {
            format!("{:.2}s", n as f64 / 1000.)
        }
    });
    if !detail {
        return vec![
            ("All".into(), all),
            ("Out".into(), out),
            ("TTFT".into(), ttft),
            ("Σ".into(), compact(s.total)),
            ("Cache".into(), percent(s.cache())),
            ("Ctx".into(), percent(s.context)),
        ];
    }
    let mut r = vec![
        (
            "TOKEN MONITOR".into(),
            if v.pinned.is_empty() {
                "跟随选中会话"
            } else {
                "已锁定"
            }
            .into(),
        ),
        ("总消耗 / 秒（估算）".into(), all),
        ("输出 / 秒（估算）".into(), out),
        ("首 Token · 最近完成回合".into(), ttft),
        ("累计 Token".into(), s.total.to_string()),
        ("输入".into(), s.input.to_string()),
        ("输出".into(), s.output.to_string()),
        ("缓存输入".into(), s.cached.to_string()),
        ("缓存命中".into(), percent(s.cache())),
        ("上下文（估算）".into(), percent(s.context)),
        (
            "用量更新".into(),
            format!("{} 秒前", (t - s.timestamp.unwrap_or(t)).max(0) / 1000),
        ),
    ];
    if let Some(a) = &v.active {
        r.push((a.id.clone(), String::new()));
        r.push((a.cwd.clone(), String::new()))
    }
    r.push(("单击收起   ·   右键切换会话或位置".into(), String::new()));
    r
}

// All Win32 calls below run on the thread that created these windows.
fn paint(h: HWND, detail: bool, v: &View) {
    unsafe {
        let mut ps = zeroed();
        let dest = BeginPaint(h, &mut ps);
        let mut r: RECT = zeroed();
        GetClientRect(h, &mut r);
        let (w, height) = (r.right, r.bottom);
        let dc = CreateCompatibleDC(dest);
        let bmp = CreateCompatibleBitmap(dest, w, height);
        let old = SelectObject(dc, bmp);
        let mut light = 1u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut light as *mut u32).cast(),
            &mut 4,
        );
        let (bg, fg, muted, accent, line) = if light == 1 {
            (
                color(248, 250, 252),
                color(23, 33, 49),
                color(76, 89, 109),
                color(0, 125, 116),
                color(201, 212, 225),
            )
        } else {
            (
                color(29, 33, 40),
                color(245, 248, 252),
                color(179, 190, 206),
                color(78, 225, 200),
                color(72, 82, 99),
            )
        };
        let brush = CreateSolidBrush(bg);
        FillRect(dc, &r, brush);
        DeleteObject(brush);
        let border = CreateSolidBrush(line);
        FrameRect(dc, &r, border);
        DeleteObject(border);
        let scale = |x: i32| x * GetDpiForWindow(h) as i32 / 96;
        let font = CreateFontW(
            -scale(13),
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let prev = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        let rows = rows(v, detail);
        let vertical = w < height;
        let bounds = [0, 21, 40, 56, 69, 86, 100];
        let gap = scale(10);
        for (i, (name, val)) in rows.iter().enumerate() {
            let mut area = if detail || vertical {
                let y = |j: usize| scale(4) + (height - scale(8)) * j as i32 / rows.len() as i32;
                RECT {
                    left: gap,
                    top: y(i),
                    right: w - gap,
                    bottom: y(i + 1),
                }
            } else {
                RECT {
                    left: gap + (w - 2 * gap) * bounds[i] / 100,
                    top: 0,
                    right: if rows.len() == 1 {
                        w - gap
                    } else {
                        gap + (w - 2 * gap) * bounds[i + 1] / 100
                    },
                    bottom: height,
                }
            };
            let flags = DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
            let ctx = v.stats.as_ref().and_then(|s| s.context).unwrap_or(0.);
            let ink = if name == "Ctx" || name.starts_with("上下文") {
                if ctx >= 0.9 {
                    color(224, 68, 68)
                } else if ctx >= 0.7 {
                    color(222, 147, 30)
                } else {
                    accent
                }
            } else if name == "Out" || name.starts_with("输出 /") || name == "TOKEN MONITOR" {
                accent
            } else {
                fg
            };
            if detail {
                SetTextColor(dc, if i == 0 { accent } else { muted });
                DrawTextW(dc, wide(name).as_ptr(), -1, &mut area, flags);
                SetTextColor(dc, ink);
                DrawTextW(dc, wide(val).as_ptr(), -1, &mut area, flags | DT_RIGHT);
            } else {
                SetTextColor(dc, ink);
                DrawTextW(
                    dc,
                    wide(&format!("{name} {val}")).as_ptr(),
                    -1,
                    &mut area,
                    flags,
                );
            }
        }
        BitBlt(dest, 0, 0, w, height, dc, 0, 0, SRCCOPY);
        SelectObject(dc, prev);
        DeleteObject(font);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        EndPaint(h, &ps);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let snapshot = VIEW.lock().unwrap().clone();
                paint(h, h != bar_handle(), &snapshot)
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                PostMessageW(bar_handle(), ACTION, msg as usize, 0);
            }
            TRAY if l as u32 == WM_RBUTTONUP || l as u32 == WM_LBUTTONUP => {
                PostMessageW(bar_handle(), ACTION, WM_RBUTTONUP as usize, 0);
            }
            WM_CLOSE => PostQuitMessage(0),
            _ => return DefWindowProcW(h, msg, w, l),
        }
        0
    }
}
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    unsafe {
        PostMessageW(bar_handle(), FOLLOW, 0, 0);
    }
}
fn desktop(h: HWND) -> bool {
    unsafe {
        if h.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(p);
        if ok == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
        path.ends_with("\\chatgpt.exe") || path.ends_with("\\codex.exe")
    }
}
fn tray(h: HWND, op: u32) -> bool {
    unsafe {
        let mut info: NOTIFYICONDATAW = zeroed();
        info.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        info.hWnd = h;
        info.uID = 1;
        info.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        info.uCallbackMessage = TRAY;
        info.hIcon = LoadIconW(null_mut(), IDI_INFORMATION);
        let title = wide("Codex Token Monitor · Rust");
        info.szTip[..title.len()].copy_from_slice(&title);
        Shell_NotifyIconW(op, &info) != 0
    }
}
#[derive(Default)]
struct Overlay {
    bar: HWND,
    card: HWND,
    focus: HWND,
    host: HWND,
    expanded: bool,
    paused: bool,
    side: bool,
    pin: String,
    preview: bool,
    last: Option<[i32; 9]>,
}
impl Overlay {
    fn follow(&mut self) {
        unsafe {
            let f = GetForegroundWindow();
            if f != self.focus {
                self.focus = f;
                self.host = if desktop(f) { f } else { null_mut() };
            }
            let h = self.host;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN) - 60,
            };
            if !self.preview && (h.is_null() || IsIconic(h) != 0 || IsWindowVisible(h) == 0)
                || self.paused
            {
                if self.last.take().is_some() {
                    ShowWindow(self.bar, SW_HIDE);
                    ShowWindow(self.card, SW_HIDE);
                    self.expanded = false
                }
                return;
            }
            let dpi = if self.preview {
                GetDpiForSystem()
            } else {
                GetDpiForWindow(h)
            } as i32;
            if !self.preview {
                if DwmGetWindowAttribute(
                    h,
                    DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                    (&mut r as *mut RECT).cast(),
                    size_of::<RECT>() as u32,
                ) != 0
                {
                    GetWindowRect(h, &mut r);
                }
                let mut m: MONITORINFO = zeroed();
                m.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) != 0 {
                    r.left = r.left.max(m.rcWork.left);
                    r.top = r.top.max(m.rcWork.top);
                    r.right = r.right.min(m.rcWork.right);
                    r.bottom = r.bottom.min(m.rcWork.bottom);
                }
            }
            let px = |x| x * dpi / 96;
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            let vertical = self.side || width < px(650);
            let bw = if vertical {
                px(136)
            } else {
                px(740).min(width - px(20))
            };
            let bh = px(if vertical { 200 } else { 34 });
            let x = r.right - px(10) - bw;
            let y = if vertical {
                r.top + (height - bh) / 2
            } else {
                r.bottom - px(8) - bh
            };
            let cw = px(344).min(width - px(12));
            let ch = px(364).min(height - px(8));
            let cx = if vertical {
                (x - px(6) - cw).max(r.left)
            } else {
                r.right - px(10) - cw
            };
            let cy = if vertical {
                r.top + (height - ch) / 2
            } else {
                (y - px(5) - ch).max(r.top)
            };
            let key = [x, y, bw, bh, cx, cy, cw, ch, self.expanded as i32];
            if self.last == Some(key) {
                return;
            }
            self.last = Some(key);
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(self.bar, HWND_TOPMOST, x, y, bw, bh, flags);
            if self.expanded {
                SetWindowPos(self.card, HWND_TOPMOST, cx, cy, cw, ch, flags);
            } else {
                ShowWindow(self.card, SW_HIDE);
            }
        }
    }
    fn menu(&mut self, tx: &mpsc::Sender<String>) {
        unsafe {
            let menu = CreatePopupMenu();
            let list = CreatePopupMenu();
            let add = |m, id, s: &str, checked| {
                AppendMenuW(
                    m,
                    if checked { MF_CHECKED } else { MF_STRING },
                    id,
                    wide(s).as_ptr(),
                );
            };
            add(
                menu,
                1,
                if self.side {
                    "停靠到底部"
                } else {
                    "停靠到右侧"
                },
                false,
            );
            add(
                menu,
                2,
                if self.paused {
                    "恢复显示"
                } else {
                    "暂停显示"
                },
                false,
            );
            add(list, 10, "自动 · 跟随桌面选中会话", self.pin.is_empty());
            let choices = VIEW.lock().unwrap().choices.clone();
            for (i, c) in choices.iter().enumerate() {
                let short = c.id.chars().take(8).collect::<String>();
                add(
                    list,
                    i + 11,
                    &format!("{}   {}", short, c.cwd.replace('&', "&&")),
                    self.pin == c.id,
                );
            }
            AppendMenuW(
                menu,
                MF_POPUP,
                list as usize,
                wide("会话 · 最近 30 条").as_ptr(),
            );
            add(menu, 3, "退出 Token Monitor", false);
            let mut pt = zeroed();
            GetCursorPos(&mut pt);
            let old = GetForegroundWindow();
            SetForegroundWindow(self.bar);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.bar,
                null(),
            );
            DestroyMenu(menu);
            if GetForegroundWindow() == self.bar {
                SetForegroundWindow(old);
            }
            match cmd {
                1 => {
                    self.side = !self.side;
                    self.expanded = false
                }
                2 => self.paused = !self.paused,
                3 => PostQuitMessage(0),
                10..=40 => {
                    self.pin = if cmd == 10 {
                        String::new()
                    } else {
                        choices[(cmd - 11) as usize].id.clone()
                    };
                    let _ = tx.send(self.pin.clone());
                }
                _ => return,
            }
            if self.preview {
                return;
            }
            let file = settings();
            let _ = fs::create_dir_all(file.parent().unwrap());
            let _ = fs::write(
                file,
                format!(
                    "{}\n{}",
                    if self.side { "right" } else { "bottom" },
                    self.pin
                ),
            );
        }
    }
}

pub fn run(preview: bool, smoke: bool) {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = wide("TokenMonitorRust");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            ..zeroed()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let create = |title: &str| {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                wide(title).as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        let title = if preview {
            "Token Monitor Preview"
        } else {
            "Codex Token Monitor Rust"
        };
        if !preview && !FindWindowW(class.as_ptr(), wide(title).as_ptr()).is_null() {
            return;
        }
        let mut app = Overlay {
            bar: create(title),
            card: create("Token Monitor Details"),
            preview,
            ..Default::default()
        };
        assert!(!app.bar.is_null() && !app.card.is_null());
        BAR.store(app.bar, Ordering::Relaxed);
        let prefs = fs::read_to_string(settings()).unwrap_or_default();
        let mut lines = prefs.trim_start_matches('\u{feff}').lines();
        app.side = lines.next() == Some("right");
        app.pin = lines.next().unwrap_or_default().into();
        let (send, recv) = mpsc::sync_channel(1);
        let (tx, rx) = mpsc::channel();
        if smoke {
            app.pin.clear();
        }
        let mut pin = app.pin.clone();
        std::thread::spawn(move || {
            let mut monitor = crate::data::Monitor::default();
            let dir = crate::data::root();
            use crate::route::{self, Route};
            use std::time::{Duration, Instant};
            let db = dir.with_file_name(".codex-global-state.sqlite");
            let mut last = None;
            let mut refresh = Instant::now();
            let mut scan = refresh;
            loop {
                let route = if pin.is_empty() {
                    route::read(&db)
                } else {
                    Route::Unavailable
                };
                let changed = last.as_ref() != Some(&route);
                let now = Instant::now();
                if changed || now >= refresh {
                    let rescan = changed || now >= scan;
                    if rescan {
                        scan = now + Duration::from_secs(5);
                    }
                    refresh = now + Duration::from_secs(1);
                    last = Some(route.clone());
                    let data = monitor.select(&dir, &pin, rescan, route);
                    if send.send(data).is_err() {
                        break;
                    }
                }
                match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(id) => {
                        pin = id;
                        last = None;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
            }
        });
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let tray_ok = tray(app.bar, NIM_ADD);
        if smoke {
            let view = recv
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            println!(
                "Route {:?}, selected {:?}, tokens {:?}",
                view.route,
                view.active.as_ref().map(|a| &a.id),
                view.stats.as_ref().map(|s| s.total)
            );
            assert!(view.stats.is_some() && tray_ok);
            *VIEW.lock().unwrap() = view;
            app.side = false;
            app.follow();
            assert_ne!(IsWindowVisible(app.bar), 0);
            app.expanded = true;
            app.follow();
            assert_ne!(IsWindowVisible(app.card), 0);
            UpdateWindow(app.bar);
            UpdateWindow(app.card);
            app.side = true;
            app.follow();
            assert!(app.last.unwrap()[2] < app.last.unwrap()[3]);
            app.paused = true;
            app.follow();
            assert_eq!(IsWindowVisible(app.bar), 0);
            println!("PASS: tray, live data, bar, details, side, pause");
        } else {
            SetTimer(app.bar, 1, 150, None);
            app.follow();
            let mut msg = zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                match msg.message {
                    ACTION => {
                        if msg.wParam == WM_LBUTTONUP as usize {
                            app.expanded = !app.expanded
                        } else {
                            app.menu(&tx)
                        }
                        app.follow()
                    }
                    WM_TIMER | FOLLOW => {
                        if let Some(view) = recv.try_iter().last() {
                            *VIEW.lock().unwrap() = view;
                            InvalidateRect(app.bar, null(), 0);
                            InvalidateRect(app.card, null(), 0);
                        }
                        app.follow()
                    }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
        if !hook.is_null() {
            UnhookWinEvent(hook);
        }
        tray(app.bar, NIM_DELETE);
        DestroyWindow(app.card);
        DestroyWindow(app.bar);
    }
}
