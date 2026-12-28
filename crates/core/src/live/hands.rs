//! Mouse, keyboard and eyes for live mode. Nothing is decided here: every action gets a check
//! from the caller, and runs it on what is really there right before it acts.

use super::guard::Target;
use anyhow::{bail, Result};
#[cfg(windows)]
use anyhow::Context;
use parking_lot::Mutex;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub type Check = Box<dyn Fn(&Target) -> Result<()> + Send>;
type Job = Box<dyn FnOnce(&mut Hand) + Send>;

/// Windows wants one thread to talk to it about what is on the screen. This is its door.
#[derive(Default)]
pub struct Hands {
    door: Mutex<Option<Sender<Job>>>,
}

impl Hands {
    pub async fn with<T: Send + 'static>(
        &self,
        cancel: &CancellationToken,
        limit: Duration,
        f: impl FnOnce(&mut Hand, &CancellationToken) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        if !cfg!(windows) {
            bail!("this only works on Windows");
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        // Ends with the wait, so something that was given up does not click later on.
        let own = cancel.child_token();
        let _end = own.clone().drop_guard();
        let job: Job = Box::new(move |h| {
            let _ = tx.send(if own.is_cancelled() { Err(anyhow::anyhow!("stopped")) } else { f(h, &own) });
        });
        {
            let mut door = self.door.lock();
            let job = match door.as_ref() {
                Some(d) => d.send(job).err().map(|e| e.0),
                None => Some(job),
            };
            if let Some(job) = job {
                let (d, jobs) = channel::<Job>();
                std::thread::Builder::new().name("hands".into()).spawn(move || {
                    let Ok(mut h) = Hand::new().map_err(|e| tracing::error!("no access to the screen: {e:#}")) else { return };
                    for j in jobs {
                        j(&mut h);
                    }
                })?;
                let _ = d.send(job);
                *door = Some(d);
            }
        }
        tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            r = tokio::time::timeout(limit, rx) => match r {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => bail!("Windows does not let Lumus look at the screen right now"),
                Err(_) => {
                    // That thread may hang in a program that does not answer. The next one starts fresh.
                    *self.door.lock() = None;
                    bail!("the program in front does not answer")
                }
            }
        }
    }
}

/// The installed app that fits a spoken name best.
pub fn best(want: &str, all: &[(String, String)]) -> Option<(String, String)> {
    let flat = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let words = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (w, ws) = (flat(want), words(want));
    if w.is_empty() {
        return None;
    }
    let score = |name: &str| {
        let (n, ns) = (flat(name), words(name));
        let base = if n == w {
            100
        } else if n.starts_with(&w) {
            80
        } else if ws.iter().all(|x| ns.contains(x)) {
            70
        } else if n.contains(&w) && w.len() > 3 {
            50
        } else if w.starts_with(&n) && n.len() > 3 {
            40
        } else {
            return 0;
        };
        // "Spotify" must not end in "Uninstall Spotify".
        if ns.iter().any(|x| x.starts_with("uninstall") || x == "setup") && !w.contains("install") && !w.contains("setup") {
            return 0;
        }
        base * 100 - name.len().min(99) as i32
    };
    all.iter().map(|a| (score(&a.0), a)).filter(|a| a.0 > 0).max_by_key(|a| a.0).map(|a| a.1.clone())
}

/// A PNG of a picture with three bytes per dot.
pub fn png(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
    for row in rgb.chunks_exact(w as usize * 3) {
        let _ = z.write_all(&[0]).and_then(|_| z.write_all(row));
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut add = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend(kind);
        out.extend(data);
        out.extend(crc.sum().to_be_bytes());
    };
    let mut head = vec![];
    head.extend(w.to_be_bytes());
    head.extend(h.to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    add(b"IHDR", &head);
    add(b"IDAT", &z.finish().unwrap_or_default());
    add(b"IEND", &[]);
    out
}

pub use system::*;

#[cfg(windows)]
mod system {
    use super::*;
    use crate::live::guard;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, Ordering};
    use std::sync::Arc;
    use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, SHFileOperationW, SHGetKnownFolderItem, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI,
        FOF_WANTNUKEWARNING, FO_DELETE, KF_FLAG_DEFAULT, SHFILEOPSTRUCTW, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// The window of live mode itself, kept out of what the model sees.
    static VEIL: AtomicIsize = AtomicIsize::new(0);
    /// When Lumus last pressed Escape itself, so it does not stop itself.
    static OWN_ESCAPE: AtomicI64 = AtomicI64::new(0);

    fn millis() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
    }

    fn pause(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// Remembers the overlay, and makes sure it never takes the keyboard from the user's app.
    pub fn veil(window: isize) {
        VEIL.store(window, Ordering::Relaxed);
        if window != 0 {
            unsafe {
                let w = HWND(window as *mut _);
                let now = GetWindowLongPtrW(w, GWL_EXSTYLE);
                SetWindowLongPtrW(w, GWL_EXSTYLE, now | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
            }
        }
    }

    pub struct Hand {
        auto: IUIAutomation,
        window: HWND,
        seen: Vec<IUIAutomationElement>,
    }

    fn process_name(pid: u32) -> String {
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return String::new();
            };
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
            let _ = CloseHandle(h);
            if r.is_err() {
                return String::new();
            }
            let p = String::from_utf16_lossy(&b[..n as usize]).to_lowercase();
            let f = p.rsplit('\\').next().unwrap_or("");
            f.strip_suffix(".exe").unwrap_or(f).to_string()
        }
    }

    fn pid_of(w: HWND) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
        pid
    }

    /// What Windows says about a window, without any of its parts.
    fn window_target(w: HWND) -> Target {
        let (mut title, mut class) = ([0u16; 300], [0u16; 200]);
        let (t, c) = unsafe { (GetWindowTextW(w, &mut title), GetClassNameW(w, &mut class)) };
        let pid = pid_of(w);
        let process = process_name(pid);
        Target {
            kind: "window".into(),
            own: pid == std::process::id() || process == "lumus",
            process,
            class: String::from_utf16_lossy(&class[..c.max(0) as usize]),
            window: String::from_utf16_lossy(&title[..t.max(0) as usize]),
            ..Default::default()
        }
    }

    fn kind_name(id: i32) -> &'static str {
        match id {
            50000 => "button",
            50002 => "checkbox",
            50003 => "combobox",
            50004 => "edit",
            50005 => "link",
            50006 => "image",
            50007 => "listitem",
            50011 => "menuitem",
            50013 => "radio",
            50015 => "slider",
            50016 => "spinner",
            50019 => "tab",
            50020 => "text",
            50024 => "treeitem",
            50025 => "custom",
            50026 => "group",
            50029 => "dataitem",
            50030 => "document",
            50031 => "button",
            _ => "other",
        }
    }

    fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) {
        let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
        unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
    }

    fn move_to(p: POINT) {
        unsafe {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2), GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2));
            let to = |v: i32, from: i32, size: i32| (((v - from) as i64 * 65536 + size as i64 / 2) / size as i64) as i32;
            mouse(to(p.x, x, w), to(p.y, y, h), 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK);
        }
    }

    /// Moves in a short curve that the eye can follow.
    fn glide(to: POINT, cancel: &CancellationToken) -> Result<()> {
        let mut from = POINT::default();
        unsafe { GetCursorPos(&mut from) }?;
        for n in 1..=18 {
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            let t = n as f32 / 18.0;
            let e = 1.0 - (1.0 - t).powi(3);
            move_to(POINT { x: from.x + ((to.x - from.x) as f32 * e) as i32, y: from.y + ((to.y - from.y) as f32 * e) as i32 });
            pause(11);
        }
        move_to(to);
        Ok(())
    }

    fn stroke(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) {
        let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
        unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
    }

    fn press(vk: VIRTUAL_KEY) {
        let more = if matches!(vk.0, 0x21..=0x28 | 0x2d | 0x2e | 0x5b | 0xad..=0xb3) { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
        stroke(vk, 0, more);
        stroke(vk, 0, more | KEYEVENTF_KEYUP);
    }

    fn key_code(k: &str) -> Option<VIRTUAL_KEY> {
        Some(match k {
            "tab" => VK_TAB,
            "escape" => VK_ESCAPE,
            "enter" => VK_RETURN,
            "space" => VK_SPACE,
            "up" => VK_UP,
            "down" => VK_DOWN,
            "left" => VK_LEFT,
            "right" => VK_RIGHT,
            "pageup" => VK_PRIOR,
            "pagedown" => VK_NEXT,
            "home" => VK_HOME,
            "end" => VK_END,
            "backspace" => VK_BACK,
            "delete" => VK_DELETE,
            "plus" => VK_OEM_PLUS,
            "minus" => VK_OEM_MINUS,
            "f4" => VK_F4,
            "f5" => VK_F5,
            "f11" => VK_F11,
            k if k.len() == 1 && k.is_ascii() => VIRTUAL_KEY(k.to_ascii_uppercase().as_bytes()[0] as u16),
            _ => return None,
        })
    }

    fn center(r: &RECT) -> POINT {
        POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }
    }

    impl Hand {
        pub fn new() -> Result<Self> {
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let a: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
                let _ = a.SetConnectionTimeout(2000);
                let _ = a.SetTransactionTimeout(4000);
                Ok(Self { auto: a.cast()?, window: HWND::default(), seen: vec![] })
            }
        }

        fn front() -> Result<HWND> {
            let w = unsafe { GetForegroundWindow() };
            if w.is_invalid() {
                bail!("no window is in front");
            }
            Ok(unsafe { GetAncestor(w, GA_ROOT) })
        }

        /// The window in front.
        pub fn window(&self) -> Result<Target> {
            Ok(window_target(Self::front()?))
        }

        fn about(&self, e: &IUIAutomationElement, window: HWND) -> Result<Target> {
            let mut t = window_target(window);
            unsafe {
                let pid = e.CurrentProcessId()? as u32;
                if pid != pid_of(window) {
                    let p = process_name(pid);
                    // Store apps live in a window of Windows, and a terminal can be part of another program.
                    if t.process == "applicationframehost" || p.is_empty() || guard::is_off_limits(&p) {
                        t.process = p;
                    }
                    t.own |= pid == std::process::id();
                }
                t.kind = kind_name(e.CurrentControlType()?.0).into();
                t.name = e.CurrentName().map(|n| n.to_string()).unwrap_or_default().trim().to_string();
                // Not knowing counts as a password.
                t.password = e.CurrentIsPassword().map_or(true, |b| b.as_bool());
                let class = e.CurrentClassName().map(|n| n.to_string()).unwrap_or_default();
                if class == "TermControl" || class == "ConsoleWindowClass" {
                    t.class = "ConsoleWindowClass".into();
                }
                let value = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok();
                let writes = value.as_ref().map(|v| v.CurrentIsReadOnly().is_ok_and(|r| !r.as_bool()));
                t.editable = match t.kind.as_str() {
                    "edit" => writes.unwrap_or(true),
                    "combobox" | "spinner" => writes == Some(true),
                    "document" => writes.unwrap_or_else(|| e.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).is_ok()),
                    _ => false,
                };
                if let (false, Some(v)) = (t.password, value) {
                    t.value = v.CurrentValue().map(|v| v.to_string()).unwrap_or_default().chars().take(3000).collect();
                }
            }
            Ok(t)
        }

        /// The window in front as text, with a number for everything that can be used.
        pub fn look(&mut self) -> Result<String> {
            let w = Self::front()?;
            let t = window_target(w);
            self.seen.clear();
            self.window = w;
            if t.own {
                return Ok("Lumus itself is in front. Open or pick another app first.".into());
            }
            if guard::is_private(&t.process) {
                bail!("password managers are off limits");
            }
            let mut out = format!("Window: {} ({})\n", t.window, t.process);
            let (mut words, mut things) = (String::new(), String::new());
            unsafe {
                let ask = self.auto.CreateCacheRequest()?;
                for p in [UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsOffscreenPropertyId, UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId] {
                    ask.AddProperty(p)?;
                }
                let all = self.auto.ElementFromHandle(w)?.FindAllBuildCache(TreeScope_Descendants, &self.auto.ControlViewCondition()?, &ask)?;
                for i in 0..all.Length()?.min(6000) {
                    let Ok(e) = all.GetElement(i) else { continue };
                    if e.CachedIsOffscreen().map_or(true, |b| b.as_bool()) {
                        continue;
                    }
                    let r = e.CachedBoundingRectangle().unwrap_or_default();
                    if r.right - r.left < 2 || r.bottom - r.top < 2 {
                        continue;
                    }
                    let kind = kind_name(e.CachedControlType().map_or(0, |c| c.0));
                    let name = e.CachedName().map(|n| n.to_string()).unwrap_or_default();
                    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                    let name: String = name.chars().take(90).collect();
                    match kind {
                        "text" | "group" | "other" | "image" | "custom" => {
                            if kind == "text" && !name.is_empty() && words.len() < 2500 {
                                words.push_str(&name);
                                words.push('\n');
                            }
                        }
                        _ if self.seen.len() < 130 => {
                            if name.is_empty() && !matches!(kind, "edit" | "document" | "button") {
                                continue;
                            }
                            let more = if e.CachedIsPassword().is_ok_and(|b| b.as_bool()) {
                                " (password, only for the user)"
                            } else if e.CachedIsEnabled().is_ok_and(|b| !b.as_bool()) {
                                " (greyed out)"
                            } else {
                                ""
                            };
                            self.seen.push(e);
                            things.push_str(&format!("{}. {kind} \"{name}\"{more}\n", self.seen.len()));
                        }
                        _ => {}
                    }
                }
            }
            out.push_str(if things.is_empty() { "It has nothing that can be clicked by number.\n" } else { "Can be clicked, by number:\n" });
            out.push_str(&things);
            if !words.is_empty() {
                out.push_str("Text on it:\n");
                out.push_str(&words);
            }
            Ok(out)
        }

        fn thing(&self, n: usize) -> Result<&IUIAutomationElement> {
            n.checked_sub(1).and_then(|n| self.seen.get(n)).context("there is no such number. Use look first")
        }

        pub fn about_number(&self, n: usize) -> Result<Target> {
            self.about(self.thing(n)?, self.window)
        }

        /// Where the keyboard goes right now.
        pub fn focus(&self) -> Result<Target> {
            let w = Self::front()?;
            match unsafe { self.auto.GetFocusedElement() } {
                Ok(e) => self.about(&e, w),
                Err(_) => Ok(window_target(w)),
            }
        }

        pub fn click(&mut self, n: usize, expect: &Target, check: &Check, mark: &dyn Fn(i32, i32), cancel: &CancellationToken) -> Result<()> {
            let e = self.thing(n)?.clone();
            let look = |h: &Self| -> Result<POINT> {
                if Self::front()? != h.window {
                    bail!("another window came to the front. Use look again");
                }
                let t = h.about(&e, h.window)?;
                if (&t.kind, &t.name, &t.process) != (&expect.kind, &expect.name, &expect.process) {
                    bail!("the screen has changed. Use look again");
                }
                check(&t)?;
                let r = unsafe { e.CurrentBoundingRectangle() }?;
                if r.right - r.left < 2 || unsafe { e.CurrentIsOffscreen() }?.as_bool() {
                    bail!("it is not visible. Scroll to it and use look again");
                }
                let p = center(&r);
                let top = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
                if top != h.window && pid_of(top) != pid_of(h.window) {
                    bail!("another window covers it");
                }
                // A page can lay one button over another. What gets the click has to pass as well.
                if let Ok(hit) = unsafe { h.auto.ElementFromPoint(p) }.map_err(anyhow::Error::from).and_then(|x| h.about(&x, top)) {
                    let acts = matches!(hit.kind.as_str(), "button" | "link" | "menuitem" | "checkbox" | "radio" | "tab" | "listitem");
                    if acts && !hit.name.is_empty() && hit.name != t.name {
                        check(&hit)?;
                    }
                }
                Ok(p)
            };
            let p = look(self)?;
            mark(p.x, p.y);
            glide(p, cancel)?;
            pause(60);
            let again = look(self)?;
            if (again.x - p.x).abs() > 3 || (again.y - p.y).abs() > 3 {
                bail!("it moved. Use look again");
            }
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN);
            pause(30);
            mouse(0, 0, 0, MOUSEEVENTF_LEFTUP);
            pause(250);
            Ok(())
        }

        /// Types where the keyboard is, or into a text box by its number.
        pub fn type_text(&mut self, n: Option<usize>, text: &str, check: &Check, cancel: &CancellationToken) -> Result<()> {
            if let Some(n) = n {
                if Self::front()? != self.window {
                    bail!("another window came to the front. Use look again");
                }
                let e = self.thing(n)?;
                check(&self.about(e, self.window)?)?;
                unsafe { e.SetFocus() }?;
                pause(150);
            }
            let window = Self::front()?;
            let text = text.replace("\r\n", "\n").replace('\t', "    ");
            let all: Vec<char> = text.chars().collect();
            for part in all.chunks(24) {
                if cancel.is_cancelled() {
                    bail!("stopped");
                }
                if Self::front()? != window {
                    bail!("another window came to the front, so typing stopped");
                }
                // A page can move the keyboard to a password box halfway.
                check(&self.focus()?)?;
                for c in part {
                    if *c == '\n' {
                        press(VK_RETURN);
                        continue;
                    }
                    for u in c.encode_utf16(&mut [0; 2]) {
                        stroke(VIRTUAL_KEY(0), *u, KEYEVENTF_UNICODE);
                        stroke(VIRTUAL_KEY(0), *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
                    }
                }
                pause(25);
            }
            Ok(())
        }

        /// `keys` has to come from `guard::combo`.
        pub fn press_keys(&mut self, keys: &str, check: &Check, cancel: &CancellationToken) -> Result<()> {
            let mut parts: Vec<&str> = keys.split('+').collect();
            let key = parts.pop().and_then(key_code).context("this key is not known")?;
            let mods: Vec<VIRTUAL_KEY> = parts
                .iter()
                .filter_map(|m| match *m {
                    "ctrl" => Some(VK_CONTROL),
                    "shift" => Some(VK_SHIFT),
                    "alt" => Some(VK_MENU),
                    "win" => Some(VK_LWIN),
                    _ => None,
                })
                .collect();
            check(&self.focus()?)?;
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            if key == VK_ESCAPE {
                OWN_ESCAPE.store(millis(), Ordering::Relaxed);
            }
            for m in &mods {
                stroke(*m, 0, KEYBD_EVENT_FLAGS(0));
            }
            press(key);
            for m in mods.iter().rev() {
                stroke(*m, 0, KEYEVENTF_KEYUP);
            }
            pause(200);
            Ok(())
        }

        pub fn scroll(&mut self, down: bool, pages: u32, check: &Check, cancel: &CancellationToken) -> Result<()> {
            let w = Self::front()?;
            check(&window_target(w))?;
            let mut r = RECT::default();
            unsafe { GetWindowRect(w, &mut r) }?;
            let p = center(&r);
            if unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) } != w {
                bail!("another window covers it");
            }
            glide(p, cancel)?;
            for _ in 0..pages.clamp(1, 20) * 5 {
                if cancel.is_cancelled() {
                    bail!("stopped");
                }
                mouse(0, 0, if down { -120 } else { 120 }, MOUSEEVENTF_WHEEL);
                pause(22);
            }
            pause(200);
            Ok(())
        }

        /// The main screen as a PNG, small enough for a model to read quickly.
        pub fn picture(&self) -> Result<Vec<u8>> {
            if self.window().is_ok_and(|t| guard::is_private(&t.process)) {
                bail!("password managers are off limits");
            }
            let veil = HWND(VEIL.load(Ordering::Relaxed) as *mut _);
            let hide = |on: bool| {
                if !veil.is_invalid() {
                    let _ = unsafe { SetWindowDisplayAffinity(veil, if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) };
                }
            };
            hide(true);
            pause(60);
            let r = unsafe { Self::capture() };
            hide(false);
            r
        }

        unsafe fn capture() -> Result<Vec<u8>> {
            unsafe {
                let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
                anyhow::ensure!(sw > 0 && sh > 0, "there is no screen");
                let w = sw.min(1280);
                let h = (sh as i64 * w as i64 / sw as i64).max(1) as i32;
                let screen = GetDC(None);
                let dc = CreateCompatibleDC(Some(screen));
                let bmp = CreateCompatibleBitmap(screen, w, h);
                let old = SelectObject(dc, bmp.into());
                SetStretchBltMode(dc, HALFTONE);
                let drawn = StretchBlt(dc, 0, 0, w, h, Some(screen), 0, 0, sw, sh, SRCCOPY).as_bool();
                SelectObject(dc, old);
                let mut info = BITMAPINFO::default();
                info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = w;
                info.bmiHeader.biHeight = -h;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut b = vec![0u8; w as usize * h as usize * 4];
                let got = GetDIBits(dc, bmp, 0, h as u32, Some(b.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
                ReleaseDC(None, screen);
                anyhow::ensure!(drawn && got == h, "the screen could not be read");
                let rgb: Vec<u8> = b.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0]]).collect();
                Ok(png(w as u32, h as u32, &rgb))
            }
        }

        pub fn media(&self, what: &str) -> Result<()> {
            let (k, times) = match what {
                "louder" => (VK_VOLUME_UP, 5),
                "quieter" => (VK_VOLUME_DOWN, 5),
                "mute" => (VK_VOLUME_MUTE, 1),
                "play_pause" => (VK_MEDIA_PLAY_PAUSE, 1),
                "next" => (VK_MEDIA_NEXT_TRACK, 1),
                "previous" => (VK_MEDIA_PREV_TRACK, 1),
                _ => bail!("there is no such action"),
            };
            for _ in 0..times {
                press(k);
                pause(20);
            }
            Ok(())
        }

        /// Everything in the Start menu, with the name Windows starts it by.
        pub fn apps(&self) -> Result<Vec<(String, String)>> {
            let text = |i: &IShellItem, how: SIGDN| unsafe {
                let p = i.GetDisplayName(how).ok()?;
                let s = p.to_string().ok();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            };
            let mut v = vec![];
            unsafe {
                let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
                let all: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
                loop {
                    let mut one = [None];
                    let mut n = 0;
                    if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                        break;
                    }
                    if let Some(i) = one[0].take() {
                        if let (Some(name), Some(id)) = (text(&i, SIGDN_NORMALDISPLAY), text(&i, SIGDN_PARENTRELATIVEPARSING)) {
                            v.push((name, id));
                        }
                    }
                }
            }
            Ok(v)
        }
    }

    fn windows_dir() -> std::path::PathBuf {
        std::env::var_os("SystemRoot").map(Into::into).unwrap_or_else(|| "C:\\Windows".into())
    }

    /// Explorer starts it, so it goes on when Lumus is closed.
    pub fn start_app(id: &str) -> Result<()> {
        let mut c = std::process::Command::new(windows_dir().join("explorer.exe"));
        c.arg(format!("shell:AppsFolder\\{id}"));
        Ok(crate::proc::spawn_detached(&mut c)?)
    }

    pub fn open_path(p: &std::path::Path) -> Result<()> {
        let mut c = std::process::Command::new(windows_dir().join("explorer.exe"));
        c.arg(p);
        Ok(crate::proc::spawn_detached(&mut c)?)
    }

    /// `address` has to come from `guard::site`.
    pub fn open_site(address: &str) -> Result<()> {
        let mut c = std::process::Command::new(windows_dir().join("System32").join("rundll32.exe"));
        c.arg("url.dll,FileProtocolHandler").arg(address);
        Ok(crate::proc::spawn_detached(&mut c)?)
    }

    pub fn recycle(p: &std::path::Path) -> Result<()> {
        let drive: String = p.to_string_lossy().chars().take(3).collect();
        // 3 is a drive that is built in. The others have no Recycle Bin.
        if unsafe { GetDriveTypeW(&HSTRING::from(drive.as_str())) } != 3 {
            bail!("this drive has no Recycle Bin, so nothing is deleted on it");
        }
        use std::os::windows::ffi::OsStrExt;
        let from: Vec<u16> = p.as_os_str().encode_wide().chain([0, 0]).collect();
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            // If it does not fit into the bin, Windows asks the user instead of deleting it for good.
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_WANTNUKEWARNING).0 as u16,
            ..Default::default()
        };
        let r = unsafe { SHFileOperationW(&mut op) };
        if r != 0 || op.fAnyOperationsAborted.as_bool() || p.exists() {
            bail!("it could not be moved to the Recycle Bin");
        }
        Ok(())
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Key {
        /// Ctrl+Alt+L
        Call,
        Escape,
    }

    /// Waits for the shortcut, and for Escape while `busy` is set, until `on` is cleared.
    /// Tells whether the shortcut was free.
    pub fn watch_keys(on: Arc<AtomicBool>, busy: Arc<AtomicBool>, tell: impl Fn(Key) + Send + 'static) -> bool {
        let (tx, rx) = channel();
        std::thread::spawn(move || unsafe {
            let got = RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, b'L' as u32).is_ok();
            let _ = tx.send(got);
            let mut held = false;
            while on.load(Ordering::Relaxed) {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_HOTKEY {
                        tell(Key::Call);
                    }
                }
                // The lowest bit tells of a tap that was over before this look at it.
                let key = GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16;
                let down = key & 0x8000 != 0;
                if key & 0x8001 != 0 && !held && busy.load(Ordering::Relaxed) && millis() - OWN_ESCAPE.load(Ordering::Relaxed) > 400 {
                    tell(Key::Escape);
                }
                held = down;
                pause(25);
            }
            if got {
                let _ = UnregisterHotKey(None, 1);
            }
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }
}

#[cfg(not(windows))]
mod system {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    pub struct Hand;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Key {
        Call,
        Escape,
    }
    macro_rules! no {
        () => {
            bail!("this only works on Windows")
        };
    }
    #[allow(unused_variables)]
    impl Hand {
        pub fn new() -> Result<Self> {
            no!()
        }
        pub fn window(&self) -> Result<Target> {
            no!()
        }
        pub fn look(&mut self) -> Result<String> {
            no!()
        }
        pub fn about_number(&self, n: usize) -> Result<Target> {
            no!()
        }
        pub fn focus(&self) -> Result<Target> {
            no!()
        }
        pub fn click(&mut self, n: usize, expect: &Target, check: &Check, mark: &dyn Fn(i32, i32), cancel: &CancellationToken) -> Result<()> {
            no!()
        }
        pub fn type_text(&mut self, n: Option<usize>, text: &str, check: &Check, cancel: &CancellationToken) -> Result<()> {
            no!()
        }
        pub fn press_keys(&mut self, keys: &str, check: &Check, cancel: &CancellationToken) -> Result<()> {
            no!()
        }
        pub fn scroll(&mut self, down: bool, pages: u32, check: &Check, cancel: &CancellationToken) -> Result<()> {
            no!()
        }
        pub fn picture(&self) -> Result<Vec<u8>> {
            no!()
        }
        pub fn media(&self, what: &str) -> Result<()> {
            no!()
        }
        pub fn apps(&self) -> Result<Vec<(String, String)>> {
            no!()
        }
    }
    pub fn veil(_: isize) {}
    pub fn start_app(_: &str) -> Result<()> {
        no!()
    }
    pub fn open_path(_: &Path) -> Result<()> {
        no!()
    }
    pub fn open_site(_: &str) -> Result<()> {
        no!()
    }
    pub fn recycle(_: &Path) -> Result<()> {
        no!()
    }
    pub fn watch_keys(_: Arc<AtomicBool>, _: Arc<AtomicBool>, _: impl Fn(Key) + Send + 'static) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_that_was_meant() {
        let all: Vec<(String, String)> = ["Uninstall Spotify", "Spotify", "Google Chrome", "Visual Studio Code", "Notepad", "Notepad++", "Steam", "Discord"]
            .iter()
            .map(|n| (n.to_string(), format!("id-{n}")))
            .collect();
        let hit = |w: &str| best(w, &all).map(|a| a.0);
        assert_eq!(hit("spotify").as_deref(), Some("Spotify"));
        assert_eq!(hit("Chrome").as_deref(), Some("Google Chrome"));
        assert_eq!(hit("notepad").as_deref(), Some("Notepad"));
        assert_eq!(hit("studio code").as_deref(), Some("Visual Studio Code"));
        assert_eq!(hit("uninstall spotify").as_deref(), Some("Uninstall Spotify"));
        assert_eq!(hit("photoshop"), None);
        assert_eq!(hit(""), None);
    }

    #[test]
    fn writes_a_picture() {
        let p = png(2, 1, &[255, 0, 0, 0, 0, 255]);
        assert!(p.starts_with(b"\x89PNG") && p.ends_with(&[0xae, 0x42, 0x60, 0x82]));
        assert_eq!(p[16..24], [0, 0, 0, 2, 0, 0, 0, 1]);
    }
}
