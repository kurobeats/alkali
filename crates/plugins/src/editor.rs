//! Native plug-in editor windows for CLAP and VST3 plug-ins.
//!
//! [`open_editor`] dispatches on file extension: `.vst3` bundles go to
//! vst3-host's `PluginWindow` (which owns the native window on every
//! platform), everything else is treated as CLAP and embedded into a
//! parent window we create ourselves — X11 on Linux, Win32 on Windows,
//! Cocoa on macOS — with a floating-window fallback for CLAP plug-ins
//! that do not support embedding with the platform API.
//!
//! Threading model:
//!
//! * Linux/Windows CLAP: the whole editor (plug-in instance, parent
//!   window, event pump) lives on a dedicated thread, which is the
//!   plug-in's main thread for its entire life. `open_editor` waits on a
//!   channel for the open to succeed or fail, then returns; the thread
//!   keeps servicing window events, host GUI requests, timers and (on
//!   Unix) posix fds until the window closes, then destroys the GUI and
//!   drops the instance.
//! * macOS CLAP: AppKit objects must live on the main thread, so the
//!   editor is created on the calling thread (which must be the main
//!   thread) and retained in a thread-local registry. A repeating
//!   `NSTimer` on the main run loop (driven by the application's own
//!   event loop) services the same requests/timers/fds. Sessions are
//!   removed and torn down when the window is closed or the plug-in
//!   reports its GUI closed; until then the registry is what keeps the
//!   window, view and instance alive.
//! * VST3 follows the same split: a dedicated servicing thread on
//!   Linux/Windows, the main-thread registry + `NSTimer` on macOS
//!   (where `PluginWindow::open` requires the main thread).
//!
//! The editor instance is a separate, GUI-only instance: it is not
//! activated for audio and shares no state with any processing instance
//! of the same plug-in. That matches the previous X11-only behaviour.

use crate::{AlkaliHost, AlkaliHostMainThread, AlkaliHostShared};
use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiSize, PluginGui, Window};
use clack_extensions::timer::{PluginTimer, TimerId};
use clack_host::prelude::PluginInstance as ClapPluginInstance;
use clack_host::prelude::*;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(unix)]
use clack_extensions::posix_fd::{FdFlags, PluginPosixFd};

/// Fallback editor size when a plug-in does not report one.
const DEFAULT_SIZE: GuiSize = GuiSize {
    width: 640,
    height: 480,
};

/// How often the Linux/Windows editor threads wake to service requests,
/// timers and fds when no window event arrives.
#[cfg(not(target_os = "macos"))]
const SERVICE_INTERVAL: Duration = Duration::from_millis(10);

/// Shortest timer period we will honour; plug-ins asking for less get
/// this instead of a busy loop (the timer extension allows the host to
/// adjust too-short periods).
const MIN_TIMER_PERIOD: Duration = Duration::from_millis(10);

/// Clamp a plug-in-reported GUI size to something a parent window can
/// actually be (0 or u32::MAX dimensions break native window calls).
fn sanitize_gui_size(size: GuiSize) -> GuiSize {
    GuiSize {
        width: size.width.clamp(1, 16_384),
        height: size.height.clamp(1, 16_384),
    }
}

/// One registered CLAP timer.
#[derive(Clone, Debug)]
struct TimerEntry {
    id: TimerId,
    period: Duration,
    next: Instant,
}

/// State shared between the host callbacks (which only record requests)
/// and the editor loop (which applies them on the editor's thread).
///
/// The same state type backs every CLAP instance Alkali creates, editor
/// or not; for non-editor instances nothing services it, which only
/// means GUI/timer/fd requests from a windowless instance go nowhere.
#[derive(Debug)]
pub(crate) struct EditorShared {
    /// Latest size the plug-in asked the parent window to become.
    pub(crate) resize_request: Option<GuiSize>,
    pub(crate) resize_hints_changed: bool,
    pub(crate) show_requested: bool,
    pub(crate) hide_requested: bool,
    /// The plug-in reported its GUI closed; `true` if it also destroyed
    /// it (the host must still call `destroy` to acknowledge).
    pub(crate) closed: Option<bool>,
    /// The plug-in asked for its `on_main_thread` callback.
    pub(crate) callback_requested: bool,
    timers: Vec<TimerEntry>,
    next_timer_id: u32,
    #[cfg(unix)]
    fds: Vec<(std::os::unix::io::RawFd, FdFlags)>,
}

impl Default for EditorShared {
    fn default() -> Self {
        Self {
            resize_request: None,
            resize_hints_changed: false,
            show_requested: false,
            hide_requested: false,
            closed: None,
            callback_requested: false,
            timers: Vec::new(),
            // Timer id 0 is valid, but starting at 1 keeps "no timer"
            // style bugs in plug-ins from aliasing a real timer.
            next_timer_id: 1,
            #[cfg(unix)]
            fds: Vec::new(),
        }
    }
}

impl EditorShared {
    /// Register a timer ticking every `period_ms` (clamped to
    /// [`MIN_TIMER_PERIOD`]), first tick one period after `now`.
    pub(crate) fn register_timer(&mut self, period_ms: u32, now: Instant) -> TimerId {
        // Cap at an hour: `now + period` for a u32::MAX-ms period can
        // overflow Instant on some platforms.
        let period = Duration::from_millis(u64::from(period_ms))
            .clamp(MIN_TIMER_PERIOD, Duration::from_secs(3_600));
        let id = TimerId(self.next_timer_id);
        self.next_timer_id = self.next_timer_id.wrapping_add(1).max(1);
        if self.timers.len() >= 1_024 {
            self.timers.remove(0);
        }
        self.timers.push(TimerEntry {
            id,
            period,
            next: now + period,
        });
        id
    }

    pub(crate) fn unregister_timer(&mut self, id: TimerId) {
        self.timers.retain(|timer| timer.id != id);
    }

    /// Ids of timers due at `now`, advancing each past `now`. Missed
    /// ticks are coalesced into one: a timer that fell behind fires
    /// once and reschedules from `now`, it does not burst.
    pub(crate) fn due_timers(&mut self, now: Instant) -> Vec<TimerId> {
        let mut due = Vec::new();
        for timer in &mut self.timers {
            if timer.next <= now {
                due.push(timer.id);
                timer.next = now + timer.period;
            }
        }
        due
    }

    #[cfg(unix)]
    pub(crate) fn register_fd(&mut self, fd: std::os::unix::io::RawFd, flags: FdFlags) {
        // Re-registering an fd replaces its flags, like modify_fd.
        self.modify_fd(fd, flags);
    }

    #[cfg(unix)]
    pub(crate) fn modify_fd(&mut self, fd: std::os::unix::io::RawFd, flags: FdFlags) {
        if let Some(entry) = self.fds.iter_mut().find(|(known, _)| *known == fd) {
            entry.1 = flags;
        } else {
            if self.fds.len() >= 1_024 {
                self.fds.remove(0);
            }
            self.fds.push((fd, flags));
        }
    }

    #[cfg(unix)]
    pub(crate) fn unregister_fd(&mut self, fd: std::os::unix::io::RawFd) {
        self.fds.retain(|(known, _)| *known != fd);
    }

    /// Snapshot of the registered fds, for one `poll(2)` round. Taken
    /// under the lock, polled outside it.
    #[cfg(unix)]
    fn fd_snapshot(&self) -> Vec<(std::os::unix::io::RawFd, FdFlags)> {
        self.fds.clone()
    }
}

/// The CLAP GUI API for an OS name (`std::env::consts::OS` values), or
/// `None` where we have no parent-window implementation.
fn api_for_os(os: &str) -> Option<GuiApiType<'static>> {
    match os {
        "windows" => Some(GuiApiType::WIN32),
        "macos" => Some(GuiApiType::COCOA),
        "linux" => Some(GuiApiType::X11),
        _ => None,
    }
}

/// The CLAP GUI API for the platform this build targets.
fn platform_api() -> Option<GuiApiType<'static>> {
    api_for_os(std::env::consts::OS)
}

/// Human-readable platform name for error messages.
fn platform_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

/// Something the parent window wants the editor loop to know about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParentEvent {
    /// Nothing pending.
    None,
    /// The user closed the window (or it was destroyed).
    Closed,
    /// The window's client area is now this size.
    Resized(GuiSize),
}

// ---------------------------------------------------------------------------
// Parent windows, one implementation per platform, same small interface:
// new(title, size) / clap_window() / resize(size) / show() / hide() /
// poll() -> ParentEvent, with Drop destroying the native window. The
// editor loop destroys the plug-in GUI before dropping the parent.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod parent {
    use super::{GuiSize, ParentEvent, Window};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::*;
    use x11rb::wrapper::ConnectionExt as _;

    /// An X11 top-level window the plug-in embeds into.
    pub(super) struct ParentWindow {
        conn: x11rb::rust_connection::RustConnection,
        win: Window_,
        wm_delete: Atom,
        last_size: GuiSize,
    }

    // x11rb's generated window id type, aliased to keep it distinct from
    // the CLAP `Window` above.
    type Window_ = u32;

    impl ParentWindow {
        pub(super) fn new(title: &str, size: GuiSize) -> Result<Self, String> {
            let (conn, screen_num) = x11rb::connect(None)
                .map_err(|e| format!("failed to connect to the X server: {e}"))?;
            let screen = &conn.setup().roots[screen_num];
            let win = conn.generate_id().map_err(|e| e.to_string())?;
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                win,
                screen.root,
                100,
                100,
                size.width.min(u32::from(u16::MAX)) as u16,
                size.height.min(u32::from(u16::MAX)) as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                screen.root_visual,
                &CreateWindowAux::new()
                    .background_pixel(screen.black_pixel)
                    .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
            )
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| e.to_string())?;
            conn.change_property8(
                PropMode::REPLACE,
                win,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                title.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
            // Ask the window manager to send WM_DELETE_WINDOW instead of
            // killing the connection, so the editor loop can destroy the
            // plug-in GUI before the window goes away.
            let wm_protocols = conn
                .intern_atom(false, b"WM_PROTOCOLS")
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?
                .atom;
            let wm_delete = conn
                .intern_atom(false, b"WM_DELETE_WINDOW")
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?
                .atom;
            conn.change_property32(
                PropMode::REPLACE,
                win,
                wm_protocols,
                AtomEnum::ATOM,
                &[wm_delete],
            )
            .map_err(|e| e.to_string())?;
            conn.map_window(win).map_err(|e| e.to_string())?;
            conn.flush().map_err(|e| e.to_string())?;
            Ok(Self {
                conn,
                win,
                wm_delete,
                last_size: size,
            })
        }

        pub(super) fn clap_window(&self) -> Window<'static, 'static> {
            Window::from_x11_handle(self.win as std::os::raw::c_ulong)
        }

        pub(super) fn resize(&mut self, size: GuiSize) {
            self.last_size = size;
            let _ = self.conn.configure_window(
                self.win,
                &ConfigureWindowAux::new()
                    .width(size.width)
                    .height(size.height),
            );
            let _ = self.conn.flush();
        }

        pub(super) fn show(&mut self) {
            let _ = self.conn.map_window(self.win);
            let _ = self.conn.flush();
        }

        pub(super) fn hide(&mut self) {
            let _ = self.conn.unmap_window(self.win);
            let _ = self.conn.flush();
        }

        pub(super) fn poll(&mut self) -> ParentEvent {
            loop {
                match self.conn.poll_for_event() {
                    Ok(Some(x11rb::protocol::Event::ClientMessage(event))) => {
                        if event.data.as_data32()[0] == self.wm_delete {
                            return ParentEvent::Closed;
                        }
                    }
                    Ok(Some(x11rb::protocol::Event::ConfigureNotify(event)))
                        if event.window == self.win =>
                    {
                        let size = GuiSize {
                            width: u32::from(event.width),
                            height: u32::from(event.height),
                        };
                        if size != self.last_size && size.width > 0 && size.height > 0 {
                            self.last_size = size;
                            return ParentEvent::Resized(size);
                        }
                    }
                    Ok(Some(x11rb::protocol::Event::DestroyNotify(event)))
                        if event.window == self.win =>
                    {
                        return ParentEvent::Closed;
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => return ParentEvent::None,
                    Err(_) => return ParentEvent::Closed,
                }
            }
        }
    }

    impl Drop for ParentWindow {
        fn drop(&mut self) {
            let _ = self.conn.destroy_window(self.win);
            let _ = self.conn.flush();
        }
    }
}

#[cfg(target_os = "windows")]
mod parent {
    use super::{GuiSize, ParentEvent, Window};
    use std::collections::HashMap;
    use std::sync::{Mutex, Once, OnceLock};
    use winapi::shared::minwindef::{LPARAM, LRESULT, UINT, WPARAM};
    use winapi::shared::windef::{HWND, RECT};
    use winapi::um::libloaderapi::GetModuleHandleW;
    use winapi::um::winuser::{
        AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        LoadCursorW, PeekMessageW, RegisterClassExW, SetWindowPos, ShowWindow, TranslateMessage,
        CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, IDC_ARROW, MSG, PM_REMOVE, SIZE_MINIMIZED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_SIZE,
        WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
    };

    /// Per-window state the window procedure records for `poll`, keyed by
    /// HWND as `usize` (HWND itself is a raw pointer). The procedure
    /// must not call into the plug-in — Windows dispatches it
    /// synchronously from inside other calls — so it only records.
    #[derive(Default)]
    struct WinState {
        closed: bool,
        size: Option<GuiSize>,
    }

    fn win_states() -> &'static Mutex<HashMap<usize, WinState>> {
        static STATES: OnceLock<Mutex<HashMap<usize, WinState>>> = OnceLock::new();
        STATES.get_or_init(Mutex::default)
    }

    /// # Safety
    /// Called by Windows with window-procedure arguments; forwards
    /// everything it does not record to `DefWindowProcW`.
    unsafe extern "system" fn editor_window_proc(
        hwnd: HWND,
        msg: UINT,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            // Record instead of destroying: the editor loop destroys the
            // plug-in GUI first, then the window.
            WM_CLOSE => {
                if let Ok(mut states) = win_states().lock() {
                    states.entry(hwnd as usize).or_default().closed = true;
                }
                0
            }
            WM_SIZE => {
                if wparam != SIZE_MINIMIZED {
                    let size = GuiSize {
                        width: (lparam & 0xffff) as u32,
                        height: ((lparam >> 16) & 0xffff) as u32,
                    };
                    if size.width > 0 && size.height > 0 {
                        if let Ok(mut states) = win_states().lock() {
                            states.entry(hwnd as usize).or_default().size = Some(size);
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DESTROY => {
                if let Ok(mut states) = win_states().lock() {
                    states.entry(hwnd as usize).or_default().closed = true;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Client size -> outer window size for our window style.
    fn outer_size(size: GuiSize) -> (i32, i32) {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: size.width as i32,
            bottom: size.height as i32,
        };
        // SAFETY: rect is a valid RECT; style matches the created window.
        unsafe { AdjustWindowRectEx(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0) };
        (rect.right - rect.left, rect.bottom - rect.top)
    }

    /// A Win32 top-level window the plug-in embeds into. Created and
    /// pumped on the editor thread, so its messages queue there.
    pub(super) struct ParentWindow {
        hwnd: usize,
        last_size: GuiSize,
    }

    impl ParentWindow {
        pub(super) fn new(title: &str, size: GuiSize) -> Result<Self, String> {
            static REGISTER: Once = Once::new();
            let class_name = wide("AlkaliPluginEditor");
            REGISTER.call_once(|| {
                let class_name = wide("AlkaliPluginEditor");
                // SAFETY: standard window-class registration; the class
                // name string is alive for the call and Windows copies it.
                unsafe {
                    let mut wc: WNDCLASSEXW = std::mem::zeroed();
                    wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as UINT;
                    wc.style = CS_HREDRAW | CS_VREDRAW;
                    wc.lpfnWndProc = Some(editor_window_proc);
                    wc.hInstance = GetModuleHandleW(std::ptr::null());
                    wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
                    wc.lpszClassName = class_name.as_ptr();
                    RegisterClassExW(&wc);
                }
            });
            let (width, height) = outer_size(size);
            let window_name = wide(title);
            // SAFETY: class registered above; name/title are NUL-
            // terminated wide strings alive for the call.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    window_name.as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    width,
                    height,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null_mut(),
                )
            };
            if hwnd.is_null() {
                return Err("failed to create the editor window".into());
            }
            if let Ok(mut states) = win_states().lock() {
                states.insert(
                    hwnd as usize,
                    WinState {
                        closed: false,
                        size: Some(size),
                    },
                );
            }
            // SAFETY: hwnd was just created and null-checked.
            unsafe {
                ShowWindow(hwnd, SW_SHOW);
            }
            Ok(Self {
                hwnd: hwnd as usize,
                last_size: size,
            })
        }

        pub(super) fn clap_window(&self) -> Window<'static, 'static> {
            // SAFETY: the HWND stays valid until this ParentWindow is
            // dropped, which the editor loop does after destroying the
            // plug-in GUI.
            unsafe { Window::from_win32_hwnd(self.hwnd as *mut std::ffi::c_void) }
        }

        pub(super) fn resize(&mut self, size: GuiSize) {
            self.last_size = size;
            let (width, height) = outer_size(size);
            // SAFETY: hwnd is our live window; resizing from the thread
            // that created it.
            unsafe {
                SetWindowPos(
                    self.hwnd as HWND,
                    std::ptr::null_mut(),
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }

        pub(super) fn show(&mut self) {
            // SAFETY: hwnd is our live window.
            unsafe {
                ShowWindow(self.hwnd as HWND, SW_SHOW);
            }
        }

        pub(super) fn hide(&mut self) {
            // SAFETY: hwnd is our live window.
            unsafe {
                ShowWindow(self.hwnd as HWND, SW_HIDE);
            }
        }

        pub(super) fn poll(&mut self) -> ParentEvent {
            // Pump this thread's message queue; the window procedure
            // records close/resize into win_states().
            // SAFETY: MSG is a plain struct; PeekMessageW with a null
            // HWND retrieves this thread's messages.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let Ok(mut states) = win_states().lock() else {
                return ParentEvent::None;
            };
            let Some(state) = states.get_mut(&self.hwnd) else {
                return ParentEvent::Closed;
            };
            if state.closed {
                return ParentEvent::Closed;
            }
            if let Some(size) = state.size.take() {
                if size != self.last_size {
                    self.last_size = size;
                    return ParentEvent::Resized(size);
                }
            }
            ParentEvent::None
        }
    }

    impl Drop for ParentWindow {
        fn drop(&mut self) {
            if let Ok(mut states) = win_states().lock() {
                states.remove(&self.hwnd);
            }
            // SAFETY: hwnd is our window, destroyed on its own thread
            // after the plug-in GUI was destroyed.
            unsafe {
                DestroyWindow(self.hwnd as HWND);
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod parent {
    use super::{GuiSize, ParentEvent, Window};
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSAutoresizingMaskOptions, NSBackingStoreType, NSView, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    /// An `NSWindow` with a container `NSView` the plug-in embeds into.
    /// Main-thread only, like everything AppKit.
    pub(super) struct ParentWindow {
        window: Retained<NSWindow>,
        view: Retained<NSView>,
        last_size: GuiSize,
        /// We hid the window ourselves (plug-in asked), so its being
        /// ordered out is not the user closing it.
        expect_hidden: bool,
    }

    impl ParentWindow {
        pub(super) fn new(title: &str, size: GuiSize) -> Result<Self, String> {
            let mtm = MainThreadMarker::new()
                .ok_or("plug-in editor must be opened on the main thread on macOS")?;
            let frame = NSRect::new(
                NSPoint::new(100.0, 100.0),
                NSSize::new(f64::from(size.width), f64::from(size.height)),
            );
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable;
            // SAFETY: standard AppKit window construction on the main
            // thread.
            let window = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm),
                    frame,
                    style,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            // Programmatic NSWindows default to releasedWhenClosed = YES,
            // which would double-release against our Retained on close.
            // SAFETY: standard AppKit setter on the main thread.
            unsafe { window.setReleasedWhenClosed(false) };
            window.setTitle(&NSString::from_str(title));

            let container_frame = NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(f64::from(size.width), f64::from(size.height)),
            );
            let view = NSView::initWithFrame(NSView::alloc(mtm), container_frame);
            view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            if let Some(content_view) = window.contentView() {
                content_view.addSubview(&view);
            }
            window.center();
            Ok(Self {
                window,
                view,
                last_size: size,
                expect_hidden: false,
            })
        }

        pub(super) fn clap_window(&self) -> Window<'static, 'static> {
            // SAFETY: the container view stays alive in this
            // ParentWindow until after the plug-in GUI is destroyed.
            unsafe {
                Window::from_cocoa_nsview(Retained::as_ptr(&self.view) as *mut std::ffi::c_void)
            }
        }

        pub(super) fn resize(&mut self, size: GuiSize) {
            self.last_size = size;
            let ns_size = NSSize::new(f64::from(size.width), f64::from(size.height));
            self.view
                .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), ns_size));
            self.window.setContentSize(ns_size);
        }

        pub(super) fn show(&mut self) {
            self.expect_hidden = false;
            self.window.makeKeyAndOrderFront(None);
        }

        pub(super) fn hide(&mut self) {
            self.expect_hidden = true;
            self.window.orderOut(None);
        }

        pub(super) fn poll(&mut self) -> ParentEvent {
            // A closed window is ordered out — but so is a miniaturized
            // one, every window of a hidden application, and a window we
            // hid at the plug-in's request. None of those is a close.
            if !self.expect_hidden && !self.window.isVisible() && !self.window.isMiniaturized() {
                let app_hidden = MainThreadMarker::new()
                    .is_some_and(|mtm| NSApplication::sharedApplication(mtm).isHidden());
                if !app_hidden {
                    return ParentEvent::Closed;
                }
            }
            let frame = self.view.frame().size;
            let size = GuiSize {
                width: frame.width.round().max(0.0) as u32,
                height: frame.height.round().max(0.0) as u32,
            };
            if size != self.last_size && size.width > 0 && size.height > 0 {
                self.last_size = size;
                return ParentEvent::Resized(size);
            }
            ParentEvent::None
        }
    }

    impl Drop for ParentWindow {
        fn drop(&mut self) {
            self.window.close();
        }
    }
}

/// Platforms without a parent-window implementation: embedded editors
/// are unavailable (`platform_api` is `None` there too, so this is only
/// reached if that changes without a parent implementation following).
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
mod parent {
    use super::{GuiSize, ParentEvent, Window};

    pub(super) struct ParentWindow;

    impl ParentWindow {
        pub(super) fn new(_title: &str, _size: GuiSize) -> Result<Self, String> {
            Err(format!(
                "embedded plug-in editors are not supported on {}",
                super::platform_name()
            ))
        }

        pub(super) fn clap_window(&self) -> Window<'static, 'static> {
            Window::from_x11_handle(0)
        }

        pub(super) fn resize(&mut self, _size: GuiSize) {}

        pub(super) fn show(&mut self) {}

        pub(super) fn hide(&mut self) {}

        pub(super) fn poll(&mut self) -> ParentEvent {
            ParentEvent::Closed
        }
    }
}

use parent::ParentWindow;

/// A live CLAP editor: instance, optional parent window (`None` for a
/// floating GUI) and the shared request state. Field order is drop
/// order for anything teardown does not take first: the entry, which
/// keeps the bundle loaded, is declared last so it outlives the
/// instance.
struct EditorSession {
    instance: ClapPluginInstance<AlkaliHost>,
    parent: Option<ParentWindow>,
    state: Arc<Mutex<EditorShared>>,
    can_resize: bool,
    last_size: GuiSize,
    _entry: PluginEntry,
}

impl EditorSession {
    fn gui(&mut self) -> Option<PluginGui> {
        let handle = self.instance.plugin_handle();
        handle.get_extension::<PluginGui>()
    }

    /// Service one round of window events, host requests, timers and
    /// fds. Returns `false` when the editor is finished (window closed
    /// or plug-in reported its GUI closed) and should be torn down.
    ///
    /// Must be called from the editor's own thread (the dedicated
    /// editor thread on Linux/Windows, the main thread on macOS): every
    /// plug-in call made here is a main-thread call.
    fn service_once(&mut self) -> bool {
        // Parent-window events first: a close wins over anything else
        // queued behind it.
        loop {
            let event = match &mut self.parent {
                Some(parent) => parent.poll(),
                None => ParentEvent::None,
            };
            match event {
                ParentEvent::None => break,
                ParentEvent::Closed => return false,
                ParentEvent::Resized(size) => {
                    self.last_size = size;
                    if self.can_resize {
                        if let Some(gui) = self.gui() {
                            let handle = self.instance.plugin_handle();
                            let adjusted =
                                sanitize_gui_size(gui.adjust_size(&handle, size).unwrap_or(size));
                            if adjusted != size {
                                if let Some(parent) = &mut self.parent {
                                    parent.resize(adjusted);
                                }
                                self.last_size = adjusted;
                            }
                            let _ = gui.set_size(&handle, adjusted);
                        }
                    }
                }
            }
        }

        // Take the recorded host requests in one lock, then apply them
        // without holding it: applying them calls into the plug-in,
        // which may call back into the host (and this lock).
        let (resize_request, show, hide, closed, callback) = {
            let Ok(mut state) = self.state.lock() else {
                return true;
            };
            state.resize_hints_changed = false;
            (
                state.resize_request.take(),
                std::mem::take(&mut state.show_requested),
                std::mem::take(&mut state.hide_requested),
                state.closed.take(),
                std::mem::take(&mut state.callback_requested),
            )
        };
        if closed.is_some() {
            return false;
        }
        if let Some(size) = resize_request.map(sanitize_gui_size) {
            // The plug-in asked for this size, so it already knows; the
            // host only has to resize the parent around it (no set_size
            // call back). Floating windows are the plug-in's own.
            if let Some(parent) = &mut self.parent {
                parent.resize(size);
                self.last_size = size;
            }
        }
        if show {
            match &mut self.parent {
                Some(parent) => parent.show(),
                None => {
                    if let Some(gui) = self.gui() {
                        let handle = self.instance.plugin_handle();
                        let _ = gui.show(&handle);
                    }
                }
            }
        }
        if hide {
            match &mut self.parent {
                Some(parent) => parent.hide(),
                None => {
                    if let Some(gui) = self.gui() {
                        let handle = self.instance.plugin_handle();
                        let _ = gui.hide(&handle);
                    }
                }
            }
        }
        if callback {
            self.instance.call_on_main_thread_callback();
        }

        // Timers.
        let due = match self.state.lock() {
            Ok(mut state) => state.due_timers(Instant::now()),
            Err(_) => Vec::new(),
        };
        if !due.is_empty() {
            let handle = self.instance.plugin_handle();
            if let Some(timer) = handle.get_extension::<PluginTimer>() {
                for id in due {
                    timer.on_timer(&handle, id);
                }
            }
        }

        // Posix fds (Unix only; the extension does not exist on
        // Windows).
        #[cfg(unix)]
        self.service_fds();

        true
    }

    /// One non-blocking `poll(2)` round over the registered fds,
    /// calling the plug-in's `on_fd` for each ready one. Level
    /// triggered, as the extension specifies: a still-ready fd fires
    /// again next round until the plug-in modifies/unregisters it.
    #[cfg(unix)]
    fn service_fds(&mut self) {
        let registered = match self.state.lock() {
            Ok(state) => state.fd_snapshot(),
            Err(_) => return,
        };
        if registered.is_empty() {
            return;
        }
        let mut pollfds: Vec<libc::pollfd> = registered
            .iter()
            .map(|(fd, flags)| libc::pollfd {
                fd: *fd,
                events: fd_events(*flags),
                revents: 0,
            })
            .collect();
        // SAFETY: pollfds is a valid array of pollfd of the given
        // length; timeout 0 makes this a pure readiness check.
        let ready = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, 0) };
        if ready <= 0 {
            return;
        }
        let handle = self.instance.plugin_handle();
        let Some(posix_fd) = handle.get_extension::<PluginPosixFd>() else {
            return;
        };
        for (pollfd, (fd, _)) in pollfds.iter().zip(registered.iter()) {
            let flags = fd_flags(pollfd.revents);
            if !flags.is_empty() {
                posix_fd.on_fd(&handle, *fd, flags);
            }
        }
    }

    /// Destroy the plug-in GUI, then drop parent, instance and entry in
    /// that order: the GUI must never outlive its parent window, and
    /// the instance must never outlive the loaded bundle.
    fn teardown(mut self) {
        if let Some(gui) = self.gui() {
            let handle = self.instance.plugin_handle();
            gui.destroy(&handle);
        }
        let Self {
            instance,
            parent,
            _entry,
            ..
        } = self;
        drop(parent);
        drop(instance);
        drop(_entry);
    }
}

/// `FdFlags` -> `poll(2)` event mask.
#[cfg(unix)]
fn fd_events(flags: FdFlags) -> libc::c_short {
    let mut events = 0;
    if flags.contains(FdFlags::READ) {
        events |= libc::POLLIN;
    }
    if flags.contains(FdFlags::WRITE) {
        events |= libc::POLLOUT;
    }
    // POLLERR is reported whether requested or not; asking for it is
    // harmless and keeps the mapping symmetric.
    if flags.contains(FdFlags::ERROR) {
        events |= libc::POLLERR;
    }
    events
}

/// `poll(2)` result mask -> `FdFlags`.
#[cfg(unix)]
fn fd_flags(revents: libc::c_short) -> FdFlags {
    let mut flags = FdFlags::empty();
    if revents & (libc::POLLIN | libc::POLLHUP) != 0 {
        flags |= FdFlags::READ;
    }
    if revents & libc::POLLOUT != 0 {
        flags |= FdFlags::WRITE;
    }
    if revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
        flags |= FdFlags::ERROR;
    }
    flags
}

/// Load a CLAP plug-in and open its editor, returning the live session.
/// Runs entirely on the calling thread, which becomes the editor's
/// thread: the dedicated editor thread on Linux/Windows, the main
/// thread on macOS.
fn create_clap_session(path: &Path, plugin_id: &str) -> Result<EditorSession, String> {
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let descriptor = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
        .ok_or_else(|| format!("plug-in {plugin_id} not in bundle"))?;
    let name = descriptor
        .name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| plugin_id.to_string());
    let id = descriptor.id().ok_or("plug-in has no id")?.to_owned();
    let host_info = HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;

    let state = Arc::new(Mutex::new(EditorShared::default()));
    let shared_state = Arc::clone(&state);
    let mut instance = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared::with_editor(shared_state),
        AlkaliHostMainThread::from_shared,
        &entry,
        id.as_c_str(),
        &host_info,
    )
    .map_err(|e| e.to_string())?;

    let handle = instance.plugin_handle();
    let gui = handle
        .get_extension::<PluginGui>()
        .ok_or("plug-in has no GUI editor")?;
    let api =
        platform_api().ok_or_else(|| format!("plug-in has no GUI for {}", platform_name()))?;
    // Embedded is preferred (host owns the window); floating is the
    // fallback for plug-ins that cannot embed with this platform's API.
    // The plug-in's preferred API is only a hint, so it does not
    // override an embedding we can actually provide.
    let embedded = GuiConfiguration {
        api_type: api,
        is_floating: false,
    };
    let floating = GuiConfiguration {
        api_type: api,
        is_floating: true,
    };
    let (config, is_floating) = if gui.is_api_supported(&handle, embedded) {
        (embedded, false)
    } else if gui.is_api_supported(&handle, floating) {
        (floating, true)
    } else {
        return Err(format!("plug-in has no GUI for {}", platform_name()));
    };
    gui.create(&handle, config)
        .map_err(|e| format!("failed to create plug-in GUI: {e}"))?;

    // From here on, failures must destroy the created GUI before
    // returning so the plug-in is not left with a half-open editor.
    let title = format!("{name} - Alkali");
    let opened = (|| -> Result<(Option<ParentWindow>, bool, GuiSize), String> {
        if is_floating {
            if let Ok(title) = std::ffi::CString::new(title.as_str()) {
                gui.suggest_title(&handle, &title);
            }
            gui.show(&handle)
                .map_err(|e| format!("failed to show plug-in GUI: {e}"))?;
            return Ok((None, false, DEFAULT_SIZE));
        }
        let size = sanitize_gui_size(gui.get_size(&handle).unwrap_or(DEFAULT_SIZE));
        let mut parent = ParentWindow::new(&title, size)?;
        // SAFETY: parent stays alive in the session until after
        // gui.destroy in teardown.
        unsafe { gui.set_parent(&handle, parent.clap_window()) }
            .map_err(|e| format!("failed to embed plug-in GUI: {e}"))?;
        let can_resize = gui.can_resize(&handle);
        if can_resize {
            // Some plug-ins only lay out once told their size; the
            // parent is already exactly this size.
            let _ = gui.set_size(&handle, size);
        }
        gui.show(&handle)
            .map_err(|e| format!("failed to show plug-in GUI: {e}"))?;
        // macOS parents start ordered out; X11/Win32 parents already
        // mapped/shown at creation, where this is a harmless re-show.
        parent.show();
        Ok((Some(parent), can_resize, size))
    })();
    let (parent, can_resize, last_size) = match opened {
        Ok(opened) => opened,
        Err(e) => {
            gui.destroy(&handle);
            return Err(e);
        }
    };

    Ok(EditorSession {
        instance,
        parent,
        state,
        can_resize,
        last_size,
        _entry: entry,
    })
}

/// A live VST3 editor. `window` and `plugin` are declared before
/// `_host` so they drop before the host that loaded the plug-in.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
struct Vst3Session {
    window: vst3_host::window::PluginWindow,
    plugin: Arc<Mutex<vst3_host::Plugin>>,
    _host: vst3_host::Vst3Host,
}

/// Load a VST3 plug-in and open its editor window. No processing is
/// started: this is a GUI-only instance, like the CLAP editor. On macOS
/// this must run on the main thread (`PluginWindow::open` requires
/// it); elsewhere it runs on the dedicated editor thread.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn create_vst3_session(path: &Path) -> Result<Vst3Session, String> {
    let mut host = vst3_host::Vst3Host::builder()
        .sample_rate(48_000.0)
        .block_size(512)
        .build()
        .map_err(|e| e.to_string())?;
    let plugin = host
        .load_plugin(path)
        .map_err(|e| format!("failed to load VST3 plug-in {}: {e}", path.display()))?;
    if !plugin.has_editor() {
        return Err("plug-in has no GUI editor".into());
    }
    let plugin = Arc::new(Mutex::new(plugin));
    let mut window = vst3_host::window::PluginWindow::new(Arc::clone(&plugin));
    window.open().map_err(|e| e.to_string())?;
    Ok(Vst3Session {
        window,
        plugin,
        _host: host,
    })
}

/// macOS editor registry. AppKit objects and plug-in main-thread calls
/// belong on the main thread, so sessions live in thread-local storage
/// there (which is also what keeps window, view and instance alive)
/// and a repeating `NSTimer` on the main run loop services them. The
/// application's own event loop (eframe) drives that run loop; there is
/// no pump thread.
#[cfg(target_os = "macos")]
mod mac {
    use super::{EditorSession, Vst3Session};
    use objc2::rc::Retained;
    use objc2_foundation::NSTimer;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static CLAP_SESSIONS: RefCell<Vec<EditorSession>> = const { RefCell::new(Vec::new()) };
        static VST3_SESSIONS: RefCell<Vec<Vst3Session>> = const { RefCell::new(Vec::new()) };
        static TIMER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
        static SERVICING: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn register_clap(session: EditorSession) {
        CLAP_SESSIONS.with(|sessions| sessions.borrow_mut().push(session));
        ensure_timer();
    }

    pub(super) fn register_vst3(session: Vst3Session) {
        VST3_SESSIONS.with(|sessions| sessions.borrow_mut().push(session));
        ensure_timer();
    }

    /// Start the servicing timer once. 30 ms is frequent enough for
    /// timer/fd callbacks and resize/close detection without waking the
    /// run loop excessively; plug-in timers are coalesced to this
    /// granularity on macOS.
    fn ensure_timer() {
        TIMER.with(|timer| {
            if timer.borrow().is_some() {
                return;
            }
            let block: block2::RcBlock<dyn Fn(std::ptr::NonNull<NSTimer>)> =
                block2::RcBlock::new(|_timer| service_all());
            // SAFETY: the block captures nothing and only touches the
            // thread-local registry above; the timer is scheduled on
            // the current (main) run loop, so it only ever fires on
            // the main thread. The timer retains the block.
            let scheduled = unsafe {
                NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.03, true, &block)
            };
            *timer.borrow_mut() = Some(scheduled);
        });
    }

    fn service_all() {
        // A plug-in callback below could spin the run loop and re-enter
        // here; servicing is not re-entrant.
        if SERVICING.with(|servicing| servicing.replace(true)) {
            return;
        }
        // Take the sessions out while servicing: plug-in callbacks may
        // open another editor, which registers into the (now empty)
        // registry instead of conflicting with a held borrow.
        let clap_sessions =
            CLAP_SESSIONS.with(|sessions| std::mem::take(&mut *sessions.borrow_mut()));
        let mut kept = Vec::new();
        for mut session in clap_sessions {
            if session.service_once() {
                kept.push(session);
            } else {
                session.teardown();
            }
        }
        CLAP_SESSIONS.with(|sessions| sessions.borrow_mut().extend(kept));

        let vst3_sessions =
            VST3_SESSIONS.with(|sessions| std::mem::take(&mut *sessions.borrow_mut()));
        let mut kept = Vec::new();
        for mut session in vst3_sessions {
            if session.window.closed_by_user() {
                session.window.close();
            } else {
                let _ = session.window.service_platform_events();
                if let Ok(mut plugin) = session.plugin.lock() {
                    plugin.service_run_loop();
                }
                kept.push(session);
            }
        }
        VST3_SESSIONS.with(|sessions| sessions.borrow_mut().extend(kept));

        SERVICING.with(|servicing| servicing.set(false));
    }
}

/// Open a CLAP editor on a dedicated thread (Linux/Windows and other
/// non-macOS platforms), waiting until it has opened or failed.
#[cfg(not(target_os = "macos"))]
fn open_clap_editor(path: &Path, plugin_id: &str) -> Result<String, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let path = path.to_path_buf();
    let plugin_id = plugin_id.to_string();
    std::thread::spawn(move || match create_clap_session(&path, &plugin_id) {
        Ok(mut session) => {
            let _ = ready_tx.send(Ok(()));
            while session.service_once() {
                std::thread::sleep(SERVICE_INTERVAL);
            }
            session.teardown();
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
        }
    });
    ready_rx
        .recv()
        .map_err(|_| "editor thread died before opening the editor".to_string())??;
    Ok("editor window opened".into())
}

/// Open a CLAP editor on the calling (main) thread and retain it in the
/// macOS registry; the `NSTimer` there services it.
#[cfg(target_os = "macos")]
fn open_clap_editor(path: &Path, plugin_id: &str) -> Result<String, String> {
    // Even a floating GUI creates AppKit objects inside the plug-in.
    if objc2::MainThreadMarker::new().is_none() {
        return Err("plug-in editor must be opened on the main thread on macOS".into());
    }
    let session = create_clap_session(path, plugin_id)?;
    mac::register_clap(session);
    Ok("editor window opened".into())
}

/// Pump this thread's Win32 message queue. The VST3 editor window was
/// created on the editor thread, so its messages (including the close
/// request vst3-host records) are only dispatched when this thread
/// pumps.
#[cfg(target_os = "windows")]
fn pump_windows_messages() {
    use winapi::um::winuser::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};
    // SAFETY: MSG is a plain struct; a null HWND retrieves this
    // thread's messages.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Open a VST3 editor on a dedicated thread (Linux/Windows), waiting
/// until it has opened or failed, then servicing it there.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn open_vst3_editor(path: &Path) -> Result<String, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let path = path.to_path_buf();
    std::thread::spawn(move || match create_vst3_session(&path) {
        Ok(mut session) => {
            let _ = ready_tx.send(Ok(()));
            // Note: on Linux vst3-host's XCB window has no close
            // detection (closed_by_user is always false there), so
            // this loop — and the editor — lives until the process
            // exits. On Windows the close button is observed via the
            // message pump below.
            while !session.window.closed_by_user() {
                #[cfg(target_os = "windows")]
                pump_windows_messages();
                let _ = session.window.service_platform_events();
                if let Ok(mut plugin) = session.plugin.lock() {
                    plugin.service_run_loop();
                }
                std::thread::sleep(SERVICE_INTERVAL);
            }
            session.window.close();
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
        }
    });
    ready_rx
        .recv()
        .map_err(|_| "editor thread died before opening the editor".to_string())??;
    Ok("editor window opened".into())
}

/// Open a VST3 editor on the calling (main) thread — required by
/// `PluginWindow::open` on macOS — and retain it in the registry.
#[cfg(target_os = "macos")]
fn open_vst3_editor(path: &Path) -> Result<String, String> {
    let session = create_vst3_session(path)?;
    mac::register_vst3(session);
    Ok("editor window opened".into())
}

/// VST3 editors are unavailable where vst3-host is.
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn open_vst3_editor(_path: &Path) -> Result<String, String> {
    Err("VST3 hosting is not supported on this platform".into())
}

/// Open a plug-in's native editor window. `.vst3` paths open the VST3
/// editor (`plugin_id` is ignored, the bundle's main class is used);
/// anything else is treated as a CLAP bundle and `plugin_id` selects
/// the plug-in in it.
///
/// The editor is a separate GUI-only instance (not activated for
/// audio). Returns once the window is open; it then lives on its own
/// thread (Linux/Windows) or in the main-thread registry (macOS, where
/// this must be called from the main thread). Errors are for a missing
/// or unloadable bundle, or a plug-in with no GUI for this platform.
pub fn open_editor(path: &Path, plugin_id: &str) -> Result<String, String> {
    let is_vst3 = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vst3"));
    if is_vst3 {
        open_vst3_editor(path)
    } else {
        open_clap_editor(path, plugin_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_api_selection() {
        assert_eq!(api_for_os("windows"), Some(GuiApiType::WIN32));
        assert_eq!(api_for_os("macos"), Some(GuiApiType::COCOA));
        assert_eq!(api_for_os("linux"), Some(GuiApiType::X11));
        assert_eq!(api_for_os("freebsd"), None);
        assert_eq!(api_for_os(""), None);
        // The build platform always has an editor API on the three
        // supported desktop platforms.
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        assert!(platform_api().is_some());
    }

    #[test]
    fn timers_fire_when_due_and_reschedule() {
        let start = Instant::now();
        let mut state = EditorShared::default();
        let fast = state.register_timer(20, start);
        let slow = state.register_timer(100, start);
        assert_ne!(fast, slow);

        assert!(state.due_timers(start).is_empty());
        assert_eq!(
            state.due_timers(start + Duration::from_millis(25)),
            vec![fast]
        );
        // Fast timer rescheduled from the firing time, not burst.
        assert!(state
            .due_timers(start + Duration::from_millis(30))
            .is_empty());
        let due = state.due_timers(start + Duration::from_millis(150));
        assert_eq!(due, vec![fast, slow]);
    }

    #[test]
    fn timers_coalesce_missed_ticks_and_unregister() {
        let start = Instant::now();
        let mut state = EditorShared::default();
        let id = state.register_timer(10, start);
        // Ten periods late: still exactly one firing.
        assert_eq!(
            state.due_timers(start + Duration::from_millis(100)),
            vec![id]
        );
        state.unregister_timer(id);
        assert!(state
            .due_timers(start + Duration::from_millis(200))
            .is_empty());
        // Unregistering an unknown timer is a no-op.
        state.unregister_timer(TimerId(9999));
    }

    #[test]
    fn timer_period_is_clamped() {
        let start = Instant::now();
        let mut state = EditorShared::default();
        let id = state.register_timer(0, start);
        assert!(state
            .due_timers(start + Duration::from_millis(5))
            .is_empty());
        assert_eq!(state.due_timers(start + MIN_TIMER_PERIOD), vec![id]);
    }

    #[cfg(unix)]
    #[test]
    fn fd_registry_register_modify_unregister() {
        let mut state = EditorShared::default();
        state.register_fd(7, FdFlags::READ);
        state.register_fd(9, FdFlags::READ | FdFlags::WRITE);
        assert_eq!(
            state.fd_snapshot(),
            vec![(7, FdFlags::READ), (9, FdFlags::READ | FdFlags::WRITE)]
        );
        // Re-registering replaces flags; modify of an unknown fd adds it.
        state.register_fd(7, FdFlags::ERROR);
        state.modify_fd(11, FdFlags::WRITE);
        assert_eq!(
            state.fd_snapshot(),
            vec![
                (7, FdFlags::ERROR),
                (9, FdFlags::READ | FdFlags::WRITE),
                (11, FdFlags::WRITE)
            ]
        );
        state.unregister_fd(9);
        state.unregister_fd(12345);
        assert_eq!(
            state.fd_snapshot(),
            vec![(7, FdFlags::ERROR), (11, FdFlags::WRITE)]
        );
    }

    #[cfg(unix)]
    #[test]
    fn fd_flag_poll_mapping_round_trips() {
        assert_eq!(fd_flags(libc::POLLIN), FdFlags::READ);
        assert_eq!(fd_flags(libc::POLLOUT), FdFlags::WRITE);
        assert_eq!(fd_flags(libc::POLLERR), FdFlags::ERROR);
        assert_eq!(fd_flags(libc::POLLHUP), FdFlags::READ);
        assert_eq!(fd_flags(0), FdFlags::empty());
        assert_ne!(fd_events(FdFlags::READ) & libc::POLLIN, 0);
        assert_ne!(fd_events(FdFlags::WRITE) & libc::POLLOUT, 0);
        assert_eq!(fd_events(FdFlags::empty()), 0);
    }
}
