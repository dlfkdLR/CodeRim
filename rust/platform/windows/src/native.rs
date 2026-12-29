//! Main-thread Win32 host. Window procedures can be reentered synchronously by
//! Win32. They copy only value payloads into a thread-local queue. The Rust loop
//! owns mutable state; no Rust object address is stored in HWND user data.
mod chart;
mod dashboard;
mod desktop;
mod focus;
mod graphics;
mod prompt;
mod tray;
mod updates;

use crate::model::{Area, Panel, panel_name, scaled, wide};
use coderim_presentation::{DesktopAction, DesktopState, Effect, Reply, Request};
use dashboard::Dashboard;
use graphics::{Graphics, Icon, Scene};
use std::{
    cell::{Cell, RefCell},
    collections::{HashSet, VecDeque},
    ptr::{null, null_mut},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tray::{Tray, TrayEvent};
use windows_sys::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::NotifyWinEvent, Controls::WM_MOUSELEAVE, HiDpi::*,
            Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const TRAY_MESSAGE: u32 = WM_APP + 21;
const UPDATE_MESSAGE: u32 = WM_APP + 22;
const DEFERRED: u32 = WM_APP + 23;
const FOLD_TIMER: usize = 1;
const DRAG_TIMER: usize = 2;
const TRAY_TIMER: usize = 3;
const ANIMATION_TIMER: usize = 4;
const EXPAND_TIMER: usize = 5;
const CHECK_TIMER: usize = 6;
const NOTICE_TIMER: usize = 7;
const PANEL_CLASS: PCWSTR = w!("CodeRim.Rust.Preview.Notch.1");
const DASHBOARD_CLASS: PCWSTR = w!("CodeRim.Rust.Preview.Settings.1");

thread_local! {
    static EVENTS: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
    static EXPLORER_READY: Cell<u32> = const { Cell::new(0) };
}

enum Event {
    Hover(POINT),
    Leave,
    Down(POINT, bool),
    Up(POINT),
    CancelDrag,
    Scroll(bool),
    Timer(usize),
    Tray(TrayEvent),
    ExplorerReady,
    Command(usize, u32),
    Prompt(HWND, usize),
    PromptResize(HWND, Area),
    Resize,
    Display(Option<Area>),
    CloseSettings,
    Wake,
    Data,
    Quit,
}

fn defer(window: HWND, event: Event) {
    let wake = EVENTS.with(|q| {
        let mut queue = q.borrow_mut();
        // Coalesce bursts produced by live resize or pointer motion. Never
        // collapse ordered commands, button transitions or discrete alerts.
        let wake = queue.is_empty();
        if matches!(
            (queue.back(), &event),
            (Some(Event::Resize), Event::Resize)
                | (Some(Event::Hover(_)), Event::Hover(_))
                | (Some(Event::Data), Event::Data)
                | (Some(Event::Display(None)), Event::Display(None))
        ) {
            queue.pop_back();
        }
        queue.push_back(event);
        wake
    });
    if wake {
        // SAFETY: No pointers are passed. Wake GetMessage after sent messages too.
        unsafe { PostMessageW(window, DEFERRED, 0, 0) };
    }
}

fn next_event() -> Option<Event> {
    EVENTS.with(|queue| queue.borrow_mut().pop_front())
}

fn failure(function: &str) -> String {
    format!("{function}: {}", std::io::Error::last_os_error())
}

fn instance() -> HINSTANCE {
    // SAFETY: Passing null requests the process's executable module.
    unsafe { GetModuleHandleW(null()) }
}

fn window_text(window: HWND) -> String {
    // SAFETY: Allocate storage including one UTF-16 terminator. The text may
    // shrink after querying length; decode only the units actually returned.
    unsafe {
        let size = GetWindowTextLengthW(window).clamp(0, 65_535) + 1;
        let mut units = vec![0_u16; size as usize];
        let length = GetWindowTextW(window, units.as_mut_ptr(), size);
        String::from_utf16_lossy(&units[..length.max(0) as usize])
    }
}

fn cursor() -> Option<POINT> {
    let mut point = POINT::default();
    // SAFETY: Stack storage for a single POINT.
    (unsafe { GetCursorPos(&mut point) } != 0).then_some(point)
}

fn point(window: HWND, packed: LPARAM) -> POINT {
    let mut location = POINT {
        x: packed as i16 as i32,
        y: (packed >> 16) as i16 as i32,
    };
    // SAFETY: Coordinates are copied before later messages can move the panel.
    unsafe { ClientToScreen(window, &mut location) };
    location
}

fn area(rect: RECT) -> Area {
    Area {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    }
}

struct Monitor {
    handle: HMONITOR,
    display: Option<u32>,
    work: Area,
    dpi: u32,
}

impl Monitor {
    fn at(point: POINT) -> Result<Self, String> {
        // SAFETY: No retained pointers. MONITOR_DEFAULTTONEAREST handles gaps.
        let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
        Self::read(monitor)
    }

    fn read(monitor: HMONITOR) -> Result<Self, String> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let (mut dpi, mut y) = (96, 96);
        // SAFETY: The handle was obtained from Windows. MONITORINFOEXW is
        // repr(C) and begins with MONITORINFO. The size includes szDevice.
        unsafe {
            if GetMonitorInfoW(monitor, (&raw mut info).cast()) == 0 {
                return Err(failure("GetMonitorInfoW"));
            }
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) < 0 {
                dpi = GetDpiForSystem();
            }
        }
        let length = info
            .szDevice
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(32);
        let device = String::from_utf16_lossy(&info.szDevice[..length]);
        Ok(Self {
            handle: monitor,
            display: coderim_presentation::WindowsPosition::display_number(&device),
            work: area(info.monitorInfo.rcWork),
            dpi: dpi.max(48),
        })
    }

    fn screens() -> Vec<Self> {
        unsafe extern "system" fn collect(
            handle: HMONITOR,
            _: HDC,
            _: *mut RECT,
            data: LPARAM,
        ) -> i32 {
            // SAFETY: Only used synchronously by EnumDisplayMonitors below.
            unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(handle);
            1
        }
        let mut handles = Vec::<HMONITOR>::new();
        // SAFETY: The vector lives through enumeration and is not used by
        // the caller until the callback has returned. No handle is owned.
        let ok = unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect),
                (&raw mut handles) as LPARAM,
            )
        };
        if ok == 0 {
            return Vec::new();
        }
        let mut screens: Vec<_> = handles
            .into_iter()
            .filter_map(|handle| Self::read(handle).ok())
            .filter(|screen| screen.work.width > 0 && screen.work.height > 0)
            .collect();
        screens.sort_by_key(|screen| screen.display);
        screens
    }

    fn selected(display: Option<u32>) -> Result<Self, String> {
        if display.is_some()
            && let Some(screen) = Self::screens().into_iter().find(|s| s.display == display)
        {
            return Ok(screen);
        }
        // A disconnected screen can return. This fallback never edits the
        // preference, so reconnecting it will move the rail back.
        Self::at(POINT::default())
    }

    fn choices(state: &mut DesktopState) {
        if state.section == coderim_presentation::Section::Notch {
            let displays = Self::screens()
                .into_iter()
                .filter_map(|m| m.display)
                .collect();
            crate::model::display_rows(state, displays);
        }
    }
}

struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    fn enter() -> Result<Self, String> {
        // SAFETY: Changes this UI thread only. The previous context is restored on drop.
        let old =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if old.is_null() {
            Err(failure("SetThreadDpiAwarenessContext"))
        } else {
            Ok(Self(old))
        }
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        // SAFETY: Called on the UI thread, after all native windows were destroyed.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

struct Class(PCWSTR);
impl Class {
    fn register(
        name: PCWSTR,
        proc: WNDPROC,
        icon: &Icon,
        background: HBRUSH,
    ) -> Result<Self, String> {
        // SAFETY: The class name is a static, terminated literal. Both callbacks
        // are defined below with the system ABI. The icon outlives the class.
        unsafe {
            let class = WNDCLASSW {
                hInstance: instance(),
                lpszClassName: name,
                lpfnWndProc: proc,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hIcon: icon.0,
                hbrBackground: background,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                Err(failure("RegisterClassW"))
            } else {
                Ok(Self(name))
            }
        }
    }
}
impl Drop for Class {
    fn drop(&mut self) {
        // SAFETY: All windows belonging to this process-local class were destroyed.
        unsafe {
            UnregisterClassW(self.0, instance());
        }
    }
}

struct Window(HWND);
impl Window {
    fn new(class: &Class, extended: u32, style: u32, bounds: Area) -> Result<Self, String> {
        // SAFETY: All pointers are valid string literals or null. No raw owner pointer.
        let hwnd = unsafe {
            CreateWindowExW(
                extended,
                class.0,
                w!("CodeRim · Rust"),
                style,
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                null_mut(),
                null_mut(),
                instance(),
                null(),
            )
        };
        if hwnd.is_null() {
            Err(failure("CreateWindowExW"))
        } else {
            Ok(Self(hwnd))
        }
    }

    fn cancel(&self, id: usize) {
        // SAFETY: Timer uses a private window-local ID and no function pointer.
        unsafe { KillTimer(self.0, id) };
    }

    fn timer(&self, id: usize, milliseconds: u32) -> Result<(), String> {
        // SAFETY: WM_TIMER is delivered to this window on its UI thread.
        if unsafe { SetTimer(self.0, id, milliseconds, None) } == 0 {
            Err(failure("SetTimer"))
        } else {
            Ok(())
        }
    }

    fn rect(&self) -> Result<Area, String> {
        let mut rect = RECT::default();
        // SAFETY: The window is owned here. The output rectangle lives through the call.
        if unsafe { GetWindowRect(self.0, &mut rect) } == 0 {
            Err(failure("GetWindowRect"))
        } else {
            Ok(area(rect))
        }
    }

    fn visible(&self) -> bool {
        // SAFETY: Read-only query of our own live window.
        unsafe { IsWindowVisible(self.0) != 0 }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: This is the unique owner of the top-level HWND. Child controls
        // and pending timers are released by the system on destruction.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let event = match message {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            graphics::paint(hwnd);
            return 0;
        }
        WM_MOUSEMOVE => Event::Hover(point(hwnd, lp)),
        WM_MOUSELEAVE => Event::Leave,
        WM_LBUTTONDOWN => {
            // SAFETY: Read current input state on the owning thread.
            let alt = unsafe { GetKeyState(VK_MENU.into()) } < 0;
            Event::Down(point(hwnd, lp), alt)
        }
        WM_LBUTTONUP => Event::Up(point(hwnd, lp)),
        WM_MOUSEWHEEL => Event::Scroll(((wp >> 16) as i16) < 0),
        WM_CAPTURECHANGED | WM_CANCELMODE => Event::CancelDrag,
        WM_CONTEXTMENU => Event::Tray(TrayEvent::Popup(POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        })),
        WM_TIMER => Event::Timer(wp),
        WM_CLOSE => Event::Quit,
        WM_DPICHANGED => Event::Display(None),
        // SAFETY: Default procedure receives exactly the original message.
        _ => return unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    };
    defer(hwnd, event);
    0
}

unsafe extern "system" fn dashboard_proc(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    let event = match message {
        TRAY_MESSAGE => match tray::decode(wp, lp) {
            Some(event) => Event::Tray(event),
            None => return 0,
        },
        UPDATE_MESSAGE => Event::Data,
        WM_TIMER => Event::Timer(wp),
        WM_COMMAND => Event::Command(wp & 0xffff, ((wp >> 16) & 0xffff) as u32),
        WM_DRAWITEM if lp != 0 && wp != 0 => {
            // SAFETY: Only draw synchronously using the WM_DRAWITEM structure
            // supplied for this owning window. No pointer escapes the callback.
            let item = unsafe { &*(lp as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT) };
            return chart::draw(item) as isize;
        }
        WM_SIZE if wp != SIZE_MINIMIZED as usize => Event::Resize,
        WM_DPICHANGED if lp != 0 => {
            // SAFETY: WM_DPICHANGED supplies a pointer to a RECT for the duration
            // of the callback. Copy the rectangle instead of retaining the pointer.
            let suggested = unsafe { *(lp as *const RECT) };
            Event::Display(Some(area(suggested)))
        }
        WM_GETMINMAXINFO if lp != 0 => {
            // SAFETY: System supplies a writable MINMAXINFO only during this call.
            let (info, dpi) = unsafe { (&mut *(lp as *mut MINMAXINFO), GetDpiForWindow(hwnd)) };
            info.ptMinTrackSize.x = scaled(480, dpi);
            info.ptMinTrackSize.y = scaled(390, dpi);
            return 0;
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            Event::Display(None)
        }
        WM_POWERBROADCAST if matches!(wp as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => {
            defer(hwnd, Event::Wake);
            return 1;
        }
        WM_CLOSE => Event::CloseSettings,
        WM_ENDSESSION if wp != 0 => Event::Quit,
        _ if message != 0 && message == EXPLORER_READY.get() => Event::ExplorerReady,
        // SAFETY: Default procedure receives exactly the original message.
        _ => return unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    };
    defer(hwnd, event);
    0
}

#[derive(Clone, Copy)]
struct Drag {
    /// Relative pick point within the rail. Rescale on mixed-DPI boundaries.
    fraction: f64,
    offset: f64,
}

struct Host {
    // Rust drops fields in declaration order. The tray owns its icon and must
    // unregister while its owner still exists. Classes must outlive windows.
    tray: Tray,
    notch: Window,
    prompt: Option<prompt::Prompt>,
    checking: Option<updates::Check>,
    consumed: HashSet<u64>,
    dashboard: Dashboard,
    _notch_class: Class,
    _dashboard_class: Class,
    _icon: Icon,
    _graphics: Graphics,
    _dpi: Dpi,
    events: Sender<DesktopAction>,
    state: Rc<DesktopState>,
    monitor: Monitor,
    panel: Panel,
    selected: usize,
    hovering: bool,
    drag: Option<Drag>,
    pressed: Option<DesktopAction>,
    tray_retries: u32,
    expanded_by_event: bool,
    last_expansion: Option<u64>,
    animating: bool,
}

impl Host {
    fn new(mut initial: DesktopState, events: Sender<DesktopAction>) -> Result<Self, String> {
        let request = initial.request.take();
        let dpi = Dpi::enter()?;
        let graphics = Graphics::start()?;
        let monitor = Monitor::selected(initial.windows_position.display)?;
        Monitor::choices(&mut initial);
        let icon = Icon::load(scaled(32, monitor.dpi) as u32)?;
        EVENTS.with(|q| q.borrow_mut().clear());
        // SAFETY: Windows owns this registered message and system brush. Neither
        // resource carries any app or user data.
        let (taskbar, background) = unsafe {
            (
                RegisterWindowMessageW(w!("TaskbarCreated")),
                GetSysColorBrush(COLOR_BTNFACE),
            )
        };
        if taskbar == 0 {
            return Err(failure("RegisterWindowMessageW"));
        }
        EXPLORER_READY.set(taskbar);
        let settings_class =
            Class::register(DASHBOARD_CLASS, Some(dashboard_proc), &icon, background)?;
        let notch_class = Class::register(PANEL_CLASS, Some(panel_proc), &icon, null_mut())?;
        let work = monitor.work;
        let width = scaled(870, monitor.dpi).min(work.width);
        let height = scaled(620, monitor.dpi).min(work.height);
        let window = Window::new(
            &settings_class,
            WS_EX_CONTROLPARENT,
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            Area {
                x: work.x + (work.width - width) / 2,
                y: work.y + (work.height - height) / 2,
                width,
                height,
            },
        )?;
        let dashboard = Dashboard::build(window)?;
        let tray = Tray::new(dashboard.window.0)?;
        let panel = Panel::place(&initial, work, monitor.dpi, false, 0);
        let notch = Window::new(
            &notch_class,
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            WS_POPUP,
            panel.bounds,
        )?;
        let mut host = Self {
            tray,
            notch,
            prompt: None,
            checking: None,
            consumed: HashSet::new(),
            dashboard,
            _notch_class: notch_class,
            _dashboard_class: settings_class,
            _icon: icon,
            _graphics: graphics,
            _dpi: dpi,
            events,
            state: Rc::new(initial),
            monitor,
            panel,
            selected: 0,
            hovering: false,
            drag: None,
            pressed: None,
            tray_retries: 0,
            expanded_by_event: false,
            last_expansion: None,
            animating: false,
        };
        host.dashboard.update(&host.state, None)?;
        host.update_timers()?;
        host.redraw()?;
        host.notify()?;
        host.effect(request)?;
        Ok(host)
    }

    fn notify(&mut self) -> Result<(), String> {
        if let Some(note) = &self.state.notification {
            self.tray
                .queue
                .enqueue(note, self.state.privacy, self.state.ko);
        }
        if self.tray.send_next()? {
            // A muted or suppressed balloon may have no dismissal callback.
            self.dashboard.window.timer(NOTICE_TIMER, 45_000)?;
        }
        Ok(())
    }

    fn update(&mut self, mut state: DesktopState) -> Result<(), String> {
        let request = state.request.take();
        Monitor::choices(&mut state);
        let previous = std::mem::replace(&mut self.state, Rc::new(state));
        if self.state.privacy && !previous.privacy {
            self.dashboard.window.cancel(NOTICE_TIMER);
            self.tray.clear();
        }
        let moved = self.state.windows_position.display != previous.windows_position.display;
        if moved
            || self.state.visible != previous.visible
            || self.state.hover != previous.hover
            || self.state.edge != previous.edge
            || self.state.size != previous.size
        {
            if moved || self.drag.is_some() {
                self.monitor = Monitor::selected(self.state.windows_position.display)?;
            }
            self.cancel_drag();
            self.hovering = false;
            self.pressed = None;
            self.notch.cancel(FOLD_TIMER);
        }
        self.dashboard.update(&self.state, Some(&previous))?;
        self.update_timers()?;
        self.redraw()?;
        self.notify()?;
        self.effect(request)
    }

    fn effect(&mut self, request: Option<Request>) -> Result<(), String> {
        let active = request.as_ref().map(|r| r.serial);
        if self
            .prompt
            .as_ref()
            .is_some_and(|p| self.state.privacy || Some(p.serial()) != active)
        {
            self.prompt = None;
        }
        if self
            .checking
            .as_ref()
            .is_some_and(|c| self.state.privacy || Some(c.serial) != active)
        {
            self.dashboard.window.cancel(CHECK_TIMER);
            self.checking = None;
        }
        let Some(request) = request else {
            return Ok(());
        };
        let serial = request.serial;
        if !self.consumed.insert(serial) {
            return Ok(());
        }
        let owner = &self.dashboard.window;
        let reply = match &request.effect {
            Effect::ShowSettings => {
                self.dashboard.show();
                Reply::Success
            }
            _ if self.state.privacy => Reply::Cancel,
            Effect::LoginItem(checked) => desktop::login_item(*checked),
            Effect::FocusOwner(process) => focus::activate(*process),
            Effect::Open(url) => desktop::open(owner.0, url),
            Effect::ChoosePath { .. } | Effect::PreviewChime(_) | Effect::Connection { .. } => {
                Reply::Failed
            }
            Effect::Input { .. } | Effect::ShowQr { .. } => {
                self.dashboard.show();
                match prompt::Prompt::show(owner, &self._icon, self.state.ko, request) {
                    Ok(prompt) => {
                        self.prompt = Some(prompt);
                        return Ok(());
                    }
                    Err(_) => Reply::Failed,
                }
            }
            Effect::CheckUpdates => match updates::Check::start(serial) {
                Ok(check) => {
                    owner.timer(CHECK_TIMER, 160)?;
                    self.checking = Some(check);
                    return Ok(());
                }
                Err(()) => Reply::Failed,
            },
        };
        self.action(DesktopAction::Reply(serial, reply)).map(|_| ())
    }

    fn update_timers(&mut self) -> Result<(), String> {
        if !self.state.visible || self.state.privacy {
            self.notch.cancel(EXPAND_TIMER);
            self.expanded_by_event = false;
        } else if let Some(serial) = self.state.expand_serial
            && self.last_expansion != Some(serial)
        {
            self.last_expansion = Some(serial);
            self.expanded_by_event = true;
            self.notch.timer(EXPAND_TIMER, 4_000)?;
        }
        Ok(())
    }

    fn update_animation(&mut self) -> Result<(), String> {
        let animate = graphics::animate(&self.state, self.panel);
        if self.animating != animate {
            if animate {
                self.notch.timer(ANIMATION_TIMER, 80)?;
            } else {
                self.notch.cancel(ANIMATION_TIMER);
            }
            self.animating = animate;
        }
        Ok(())
    }

    fn redraw(&mut self) -> Result<(), String> {
        let hwnd = self.notch.0;
        if !self.state.visible {
            self.update_animation()?;
            graphics::present(hwnd, None);
            // Avoid retaining private window text in a hidden HWND.
            unsafe {
                SetWindowTextW(hwnd, w!("CodeRim"));
                ShowWindow(hwnd, SW_HIDE);
            }
            return Ok(());
        }
        let mut next = Panel::place(
            &self.state,
            self.monitor.work,
            self.monitor.dpi,
            self.hovering || self.expanded_by_event,
            self.panel.first,
        );
        if let Some(drag) = self.drag {
            next.move_to(self.monitor.work, drag.offset);
        }
        if !self.panel.expanded && next.expanded && self.selected >= next.first + next.count {
            next.first = (self.selected + 1 - next.count)
                .min(self.state.rings.len().saturating_sub(next.count));
        }
        self.selected = self.selected.clamp(next.first, next.first + next.count - 1);
        let resized = self.panel.bounds.width != next.bounds.width
            || self.panel.bounds.height != next.bounds.height
            || self.panel.edge != next.edge;
        self.panel = next;
        self.update_animation()?;
        let label = panel_name(&self.state, next, self.selected);
        let b = next.bounds;
        graphics::present(
            hwnd,
            Some(Scene {
                state: self.state.clone(),
                panel: next,
                motion: self.animating,
                dpi: self.monitor.dpi,
                selected: self.selected,
            }),
        );
        // SAFETY: The notch's title is its accessible name. SetWindowRgn
        // takes ownership of the region on success only. SWP_NOACTIVATE keeps
        // keyboard input in the user's editor.
        unsafe {
            if window_text(hwnd) != label {
                SetWindowTextW(hwnd, wide(&label).as_ptr());
                NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, hwnd, OBJID_WINDOW, 0);
            }
            if resized || !self.notch.visible() {
                let radius = scaled(14, self.monitor.dpi).min(next.step / 2);
                let (left, top, right, bottom) = match next.edge {
                    coderim_presentation::Edge::Left => (-radius, 0, b.width, b.height),
                    coderim_presentation::Edge::Right => (0, 0, b.width + radius, b.height),
                    coderim_presentation::Edge::Top => (0, -radius, b.width, b.height),
                    coderim_presentation::Edge::Bottom => (0, 0, b.width, b.height + radius),
                };
                let shape =
                    CreateRoundRectRgn(left, top, right + 1, bottom + 1, radius * 2, radius * 2);
                if !shape.is_null() && SetWindowRgn(hwnd, shape, 0) == 0 {
                    DeleteObject(shape);
                }
            }
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                b.x,
                b.y,
                b.width,
                b.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
            ) == 0
            {
                return Err(failure("SetWindowPos(notch)"));
            }
            InvalidateRect(hwnd, null(), 0);
        }
        Ok(())
    }

    fn action(&self, action: DesktopAction) -> Result<bool, String> {
        if action == DesktopAction::Quit {
            let _ = self.events.send(DesktopAction::Quit);
            return Ok(false);
        }
        if matches!(
            &action,
            DesktopAction::OpenSection(_) | DesktopAction::SelectProvider(_)
        ) {
            self.dashboard.show();
        }
        self.events
            .send(action)
            .map_err(|_| "Desktop engine stopped receiving commands".to_string())?;
        Ok(true)
    }

    fn start_drag(&mut self, position: POINT) -> Result<(), String> {
        let b = self.panel.bounds;
        let (pixel, length) = if self.panel.vertical {
            (position.y - b.y, b.height)
        } else {
            (position.x - b.x, b.width)
        };
        self.drag = Some(Drag {
            fraction: (f64::from(pixel) / f64::from(length.max(1))).clamp(0.0, 1.0),
            offset: self
                .panel
                .offset(&self.state, self.monitor.work, self.monitor.dpi),
        });
        // SAFETY: Capture is explicitly released on completion, cancellation or shutdown.
        unsafe { SetCapture(self.notch.0) };
        // Non-foreground capture can stop at the window edge. Only poll for
        // the duration of an explicit Alt-drag.
        self.notch.timer(DRAG_TIMER, 16)
    }

    fn drag_to(&mut self, position: POINT) -> Result<(), String> {
        let Some(mut drag) = self.drag else {
            return Ok(());
        };
        let monitor = Monitor::at(position)?;
        let panel = Panel::place(
            &self.state,
            monitor.work,
            monitor.dpi,
            self.hovering || self.expanded_by_event,
            self.panel.first,
        );
        let length = if panel.vertical {
            panel.bounds.height
        } else {
            panel.bounds.width
        };
        let grab = (drag.fraction * f64::from(length)).round() as i32;
        let offset = panel.drag_offset(monitor.work, position.x, position.y, grab);
        if offset != drag.offset || monitor.handle != self.monitor.handle {
            drag.offset = offset;
            self.monitor = monitor;
            self.drag = Some(drag);
            self.redraw()?;
        }
        Ok(())
    }

    fn cancel_drag(&mut self) {
        self.drag = None;
        self.notch.cancel(DRAG_TIMER);
        // SAFETY: Only release this window's capture.
        unsafe {
            if GetCapture() == self.notch.0 {
                ReleaseCapture();
            }
        }
    }

    fn finish_drag(&mut self, position: POINT) -> Result<bool, String> {
        self.drag_to(position)?;
        let offset = self.drag.map(|d| d.offset);
        self.cancel_drag();
        if let Some(offset) = offset {
            let position = self.panel.drag_position(
                self.monitor.work,
                self.monitor.dpi,
                self.monitor.display,
                offset,
            );
            self.action(DesktopAction::SetWindowsPosition(position))
        } else {
            Ok(true)
        }
    }

    fn hover(&mut self, position: POINT) -> Result<(), String> {
        if !self.state.visible {
            return Ok(());
        }
        if self.drag.is_some() {
            return self.drag_to(position);
        }
        self.notch.cancel(FOLD_TIMER);
        let mut tracking = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.notch.0,
            dwHoverTime: 0,
        };
        // SAFETY: This requests a future WM_MOUSELEAVE only.
        if unsafe { TrackMouseEvent(&mut tracking) } == 0 {
            return Err(failure("TrackMouseEvent"));
        }
        let selected = self
            .panel
            .index(position.x, position.y)
            .unwrap_or(self.selected);
        if !self.hovering || selected != self.selected {
            self.selected = selected;
            self.hovering = true;
            self.redraw()?;
        }
        Ok(())
    }

    fn retry_tray(&mut self) -> Result<(), String> {
        self.dashboard.window.cancel(TRAY_TIMER);
        match self.tray.install() {
            Ok(()) => {
                self.tray_retries = 0;
                Ok(())
            }
            Err(error) if self.tray_retries >= 8 => Err(error),
            Err(_) => {
                self.tray_retries += 1;
                self.dashboard.window.timer(TRAY_TIMER, 500)
            }
        }
    }

    fn handle(&mut self, event: Event) -> Result<bool, String> {
        match event {
            Event::Hover(position) => self.hover(position)?,
            Event::Down(position, alt) if self.state.visible => {
                self.pressed = None;
                if alt {
                    self.start_drag(position)?;
                } else {
                    self.pressed =
                        self.panel
                            .action_at(&self.state, position.x, position.y, self.selected);
                }
            }
            Event::Up(position) if self.drag.is_some() => return self.finish_drag(position),
            Event::Up(position) if self.state.visible => {
                let action =
                    self.panel
                        .action_at(&self.state, position.x, position.y, self.selected);
                if let Some(action) = self.pressed.take().filter(|a| Some(a) == action.as_ref()) {
                    return self.action(action);
                }
            }
            Event::CancelDrag if self.drag.is_some() => {
                self.cancel_drag();
                self.monitor = Monitor::selected(self.state.windows_position.display)?;
                self.redraw()?;
            }
            Event::Scroll(forward) => {
                self.panel.first = self.panel.next(forward, self.state.rings.len());
                self.redraw()?;
            }
            Event::Leave if self.state.visible => self.notch.timer(FOLD_TIMER, 450)?,
            Event::Timer(EXPAND_TIMER) => {
                self.notch.cancel(EXPAND_TIMER);
                self.expanded_by_event = false;
                self.redraw()?;
            }
            Event::Timer(ANIMATION_TIMER) if self.animating => {
                // SAFETY: Invalidate the existing scene without moving a topmost window.
                unsafe {
                    InvalidateRect(self.notch.0, null(), 0);
                }
            }
            Event::Timer(CHECK_TIMER) => {
                if let Some(check) = &mut self.checking
                    && let Some(reply) = check.poll(self.dashboard.window.0, self.state.ko)
                {
                    let serial = check.serial;
                    self.checking = None;
                    self.dashboard.window.cancel(CHECK_TIMER);
                    return self.action(match reply {
                        updates::Completion::Done(reply) => DesktopAction::Reply(serial, reply),
                        updates::Completion::Restart => DesktopAction::Quit,
                    });
                }
            }
            Event::Prompt(hwnd, id) => {
                if let Some(prompt) = &self.prompt
                    && prompt.window.0 == hwnd
                    && let Some(reply) = prompt.command(id)
                {
                    let serial = prompt.serial();
                    self.prompt = None;
                    return self.action(DesktopAction::Reply(serial, reply));
                }
            }
            Event::PromptResize(hwnd, area) => {
                if let Some(prompt) = &mut self.prompt
                    && prompt.window.0 == hwnd
                {
                    prompt.layout(Some(area));
                }
            }
            Event::Timer(FOLD_TIMER) => {
                self.notch.cancel(FOLD_TIMER);
                if self.drag.is_none()
                    && cursor().is_none_or(|p| !self.panel.bounds.contains(p.x, p.y))
                {
                    self.hovering = false;
                    self.pressed = None;
                    self.redraw()?;
                }
            }
            Event::Timer(DRAG_TIMER) if self.drag.is_some() => {
                if let Some(position) = cursor() {
                    // SAFETY: Only the left mouse button is queried during an active drag.
                    if unsafe { GetAsyncKeyState(VK_LBUTTON.into()) } >= 0 {
                        return self.finish_drag(position);
                    }
                    self.drag_to(position)?;
                } else {
                    self.cancel_drag();
                    self.monitor = Monitor::selected(self.state.windows_position.display)?;
                    self.redraw()?;
                }
            }
            Event::Tray(TrayEvent::Shown) => self.tray.shown(),
            Event::Tray(TrayEvent::Open | TrayEvent::Dismissed) | Event::Timer(NOTICE_TIMER) => {
                self.dashboard.window.cancel(NOTICE_TIMER);
                let clicked = matches!(event, Event::Tray(TrayEvent::Open));
                let action = self.tray.queue.dismiss(clicked, self.state.privacy);
                self.notify()?;
                if let Some(action) = action {
                    return self.action(action);
                }
            }
            Event::Tray(TrayEvent::Popup(at)) => {
                if let Some(action) = self.tray.menu(&self.state, at)? {
                    return self.action(action);
                }
            }
            Event::ExplorerReady => {
                self.dashboard.window.cancel(NOTICE_TIMER);
                self.tray.queue.clear();
                self.retry_tray()?;
            }
            Event::Timer(TRAY_TIMER) => self.retry_tray()?,
            Event::Command(id, code) => {
                if let Some(action) = self.dashboard.command(&self.state, id, code) {
                    return self.action(action);
                }
            }
            Event::Resize => self.dashboard.layout(),
            Event::Display(suggested) => {
                if let Some(b) = suggested {
                    // SAFETY: Use the system-proposed rectangle without activating.
                    unsafe {
                        SetWindowPos(
                            self.dashboard.window.0,
                            null_mut(),
                            b.x,
                            b.y,
                            b.width,
                            b.height,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                }
                self.dashboard.layout();
                self.update_timers()?;
                let display = if self.drag.is_some() {
                    self.monitor.display
                } else {
                    self.state.windows_position.display
                };
                self.monitor = Monitor::selected(display)?;
                if self.state.section == coderim_presentation::Section::Notch {
                    let previous = self.state.clone();
                    Monitor::choices(Rc::make_mut(&mut self.state));
                    self.dashboard.update(&self.state, Some(&previous))?;
                }
                self.redraw()?;
            }
            Event::CloseSettings => self.dashboard.hide(),
            Event::Wake => return self.action(DesktopAction::Wake),
            Event::Quit => return self.action(DesktopAction::Quit),
            _ => (),
        }
        Ok(true)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.cancel_drag();
        self.notch.cancel(FOLD_TIMER);
        self.notch.cancel(ANIMATION_TIMER);
        self.notch.cancel(EXPAND_TIMER);
        self.dashboard.window.cancel(CHECK_TIMER);
        self.dashboard.window.cancel(NOTICE_TIMER);
        self.dashboard.window.cancel(TRAY_TIMER);
        graphics::present(self.notch.0, None);
        EVENTS.with(|q| q.borrow_mut().clear());
        EXPLORER_READY.set(0);
    }
}

/// Wake the UI when the engine publishes a snapshot. The bounded hop provides
/// backpressure while a native menu is tracking. Idle windows need no polling
/// timer. The timeout only bounds worker teardown if an engine sender survives.
struct Inbox {
    frames: Option<Receiver<DesktopState>>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Inbox {
    fn start(owner: HWND, updates: Receiver<DesktopState>) -> Result<Self, String> {
        let (tx, frames) = mpsc::sync_channel(8);
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let owner = owner as usize;
        let worker = thread::Builder::new()
            .name("coderim-windows-inbox".into())
            .spawn(move || {
                let signal = || {
                    // SAFETY: The window is guaranteed to outlive the joined worker.
                    // PostMessage is asynchronous and carries no Rust pointers.
                    unsafe { PostMessageW(owner as HWND, UPDATE_MESSAGE, 0, 0) != 0 }
                };
                while !stop.load(Ordering::Acquire) {
                    match updates.recv_timeout(Duration::from_secs(1)) {
                        Ok(frame) => {
                            if tx.send(frame).is_err() || !signal() {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                drop(tx);
                signal();
            })
            .map_err(|err| format!("Windows update channel: {err}"))?;
        Ok(Self {
            frames: Some(frames),
            stopping,
            worker: Some(worker),
        })
    }

    fn receive(&self, host: &mut Host) -> Result<bool, String> {
        let Some(frames) = self.frames.as_ref() else {
            return Ok(false);
        };
        loop {
            match frames.try_recv() {
                Ok(frame) => host.update(frame)?,
                Err(TryRecvError::Empty) => return Ok(true),
                Err(TryRecvError::Disconnected) => return Ok(false),
            }
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // Unblock a full queue before joining the worker.
        drop(self.frames.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Run on the main thread until Quit, WM_QUIT or engine shutdown.
pub fn run(
    initial: DesktopState,
    events: Sender<DesktopAction>,
    updates: Receiver<DesktopState>,
) -> Result<(), String> {
    let mut host = Host::new(initial, events)?;
    let dialog = host.dashboard.window.0;
    let inbox = Inbox::start(dialog, updates)?;
    // A failed receipt must not shut the app. The worker independently
    // records an unconfirmed launch and never starts a second copy.
    let _ = coderim_update_worker::windows::acknowledge_restart();
    let mut message = MSG::default();
    loop {
        while let Some(event) = next_event() {
            let keep = match event {
                Event::Data => inbox.receive(&mut host)?,
                other => host.handle(other)?,
            };
            if !keep {
                return Ok(());
            }
        }
        // SAFETY: Pump only this thread's messages. All callback data is copied
        // during DispatchMessageW. Each step may enqueue another deferred event.
        let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if result < 0 {
            return Err(failure("GetMessageW"));
        }
        if result == 0 {
            return Ok(());
        }
        if let Some(prompt) = &host.prompt {
            if prompt.navigate(&message) {
                continue;
            }
        } else if host.dashboard.window.visible() {
            if let Some(action) = host.dashboard.shortcut(&host.state, &message) {
                if let Some(action) = action
                    && !host.action(action)?
                {
                    return Ok(());
                }
                continue;
            }
            // SAFETY: Native dialog navigation includes Tab, Shift+Tab and mnemonics.
            if unsafe { IsDialogMessageW(dialog, &message) } != 0 {
                continue;
            }
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Native smoke test for an interactive Windows desktop. It never accesses a
/// real profile, launches an external process or changes the user's settings.
pub fn self_test() -> Result<(), String> {
    use coderim_presentation::{Bar, Chart, Edge, RingStyle, Row, Size};
    desktop::verify_login_identity()?;
    for pass in 0..2 {
        let (sender, received) = mpsc::channel();
        // SAFETY: Observe only. Do not activate or restore another app's window.
        let foreground = unsafe { GetForegroundWindow() };
        let mut state = DesktopState::sample();
        let mut host = Host::new(state.clone(), sender)?;
        let panel = host.notch.0;
        let dashboard = host.dashboard.window.0;
        let mut placement = state.clone();
        placement.section = coderim_presentation::Section::Notch;
        placement.rows = vec![Row {
            title: "Center".into(),
            detail: String::new(),
            action: Some(DesktopAction::SetOffset(0.)),
        }];
        placement.windows_position.offset_dip = Some(48.);
        placement.windows_position.display = Some(u32::MAX);
        host.update(placement.clone())?;
        let primary = Monitor::at(POINT::default())?;
        if host.monitor.handle != primary.handle
            || host.state.windows_position.display != Some(u32::MAX)
        {
            return Err("Unavailable screen did not fall back to primary".into());
        }
        for monitor in Monitor::screens() {
            let Some(id) = monitor.display else { continue };
            placement.windows_position.display = Some(id);
            let pressed = DesktopAction::SetWindowsPosition(placement.windows_position);
            if !host
                .state
                .rows
                .iter()
                .any(|row| row.action.as_ref() == Some(&pressed))
            {
                return Err("A connected screen is missing from settings".into());
            }
            host.update(placement.clone())?;
            host.handle(Event::Display(None))?;
            if host.monitor.handle != monitor.handle || host.notch.rect()? != host.panel.bounds {
                return Err("The selected monitor was not restored".into());
            }
        }
        host.update(state.clone())?;
        // SAFETY: HWND is live and owned by host, no pointers in these messages.
        unsafe {
            let styles = GetWindowLongPtrW(panel, GWL_EXSTYLE) as u32;
            let required = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
            if styles & required != required
                || SendMessageW(panel, WM_MOUSEACTIVATE, 0, 0) != MA_NOACTIVATE as isize
            {
                return Err("The edge panel can activate or enter the task switcher".into());
            }
        }
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for size in [Size::Small, Size::Medium, Size::Large] {
                state.edge = edge;
                state.size = size;
                state.ko = pass == 1;
                host.update(state.clone())?;
                let compact = host.notch.rect()?;
                if !host.notch.visible()
                    || compact != host.panel.bounds
                    || !window_text(panel).contains("60%")
                {
                    return Err("Unexpected notch bounds, visibility or accessible name".into());
                }
                let at = POINT {
                    x: compact.x + compact.width / 2,
                    y: compact.y + compact.height / 2,
                };
                host.handle(Event::Hover(at))?;
                // SAFETY: Force WM_PAINT synchronously to check the rendered frame.
                unsafe {
                    UpdateWindow(panel);
                }
                if !host.panel.expanded
                    || !graphics::painted()
                    || !window_text(panel).contains("Test plan")
                    || host.notch.rect()? != host.panel.bounds
                {
                    return Err("Panel hover or GDI+ rendering failed".into());
                }
                let preview = host
                    .panel
                    .preview(&state, 0)
                    .ok_or("Missing limit details")?;
                let button = preview.button;
                let point = POINT {
                    x: host.panel.bounds.x + button.x + button.width / 2,
                    y: host.panel.bounds.y + button.y + button.height / 2,
                };
                host.handle(Event::Down(point, false))?;
                host.handle(Event::Up(point))?;
                if received.try_recv() != Ok(DesktopAction::OpenAccounts("codex".into())) {
                    return Err("Wrong account shortcut".into());
                }
                state.visible = false;
                host.update(state.clone())?;
                if host.notch.visible() || window_text(panel).contains("Codex") {
                    return Err("Hidden panel still exposes a provider".into());
                }
                state.visible = true;
                host.update(state.clone())?;
                if host.notch.rect()? != compact || !host.notch.visible() {
                    return Err("Restoring the edge panel changed its position".into());
                }
            }
        }
        // Simulate Explorer's callbacks without displaying a system notification,
        // playing a sound or opening a real session.
        host.tray.queue.enqueue(
            &coderim_presentation::Notification {
                task: true,
                serial: 3,
                title: String::new(),
                body: String::new(),
                banner: true,
                sound: coderim_presentation::NotificationSound::Silent,
                activity: Some(41),
            },
            false,
            state.ko,
        );
        host.tray.queue.reserve().ok_or("Notification not queued")?;
        for message in [
            windows_sys::Win32::UI::Shell::NIN_BALLOONSHOW,
            windows_sys::Win32::UI::Shell::NIN_BALLOONUSERCLICK,
        ] {
            let event = tray::decode(0, (1 << 16) | message as isize)
                .ok_or("Notification callback not recognized")?;
            host.handle(Event::Tray(event))?;
        }
        if received.try_recv() != Ok(DesktopAction::FocusSession(41)) {
            return Err("Wrong notification target".into());
        }
        // Ctrl/F5 handling is kept in the same function as the live window loop.
        let key = MSG {
            hwnd: dashboard,
            message: WM_KEYDOWN,
            wParam: VK_F5 as usize,
            ..Default::default()
        };
        if host.dashboard.shortcut(&host.state, &key) != Some(Some(DesktopAction::Refresh)) {
            return Err("Refresh shortcut unavailable".into());
        }
        state.chart = Some(Chart {
            title: "Usage".into(),
            bars: vec![Bar {
                label: "Thu".into(),
                value: 600,
                detail: "fixture".into(),
                action: Some("fixture:day".into()),
            }],
        });
        state.activity = vec![Row {
            title: "private fixture".into(),
            detail: "working".into(),
            action: Some(DesktopAction::Command("fixture:chat".into())),
        }];
        state.expand_serial = Some(1);
        state.ring_style = RingStyle::Gradient;
        state.reduce_motion = true;
        state.animate_gradient = true;
        host.update(state.clone())?;
        if !host.panel.expanded || host.animating || !window_text(panel).contains("private fixture")
        {
            return Err("Activity expansion, accessibility or reduced motion failed".into());
        }
        let bar = host.dashboard.command(&state, chart::FIRST, BN_CLICKED);
        if bar != Some(DesktopAction::Command("fixture:day".into())) {
            return Err("Chart command unavailable".into());
        }
        host.handle(Event::Timer(EXPAND_TIMER))?;
        // The smoke fixture must never follow a real owner or activate a window.
        host.effect(Some(Request {
            serial: 6,
            effect: Effect::FocusOwner(coderim_presentation::focus::SessionOwner {
                pid: std::process::id(),
                parent: 1,
                started: 0,
            }),
        }))?;
        if received.try_recv() != Ok(DesktopAction::Reply(6, Reply::Failed)) {
            return Err("Expected a local fallback for an invalid session owner".into());
        }
        state.privacy = true;
        host.update(state.clone())?;
        if window_text(panel).contains("private fixture")
            || window_text(panel).contains("Test plan")
            || host
                .dashboard
                .command(&state, chart::FIRST, BN_CLICKED)
                .is_some()
        {
            return Err("Screen sharing leaked activity or a chart action".into());
        }
        // Do not actually navigate anywhere, even if the destination policy changes.
        state.request = Some(Request {
            serial: 7,
            effect: Effect::Input {
                title: "Fixture".into(),
                detail: String::new(),
                secret: true,
            },
        });
        host.update(state.clone())?;
        host.update(state)?;
        if host.prompt.is_some()
            || received.try_recv() != Ok(DesktopAction::Reply(7, Reply::Cancel))
            || received.try_recv().is_ok()
        {
            return Err("Protected prompt or serial deduplication failed".into());
        }
        if !foreground.is_null() && unsafe { GetForegroundWindow() } != foreground {
            return Err("Foreground window changed during the non-activating test".into());
        }
        host.handle(Event::Quit)?;
        if received.try_recv() != Ok(DesktopAction::Quit) {
            return Err("Quit was not delivered".into());
        }
        drop(host);
        // SAFETY: IsWindow accepts expired handles. The next pass also verifies
        // that both private window classes and the tray icon can be registered again.
        if unsafe { IsWindow(panel) != 0 || IsWindow(dashboard) != 0 } {
            return Err("A native CodeRim window survived shutdown".into());
        }
    }
    Ok(())
}

/// Drive a synthetic fixture through real controls, validate the command
/// published by the shell, and apply the engine's response on this thread.
/// Never acknowledge a dialog or access the user's live engine here.
pub fn verify_flow(
    initial: DesktopState,
    steps: &[DesktopAction],
    mut update: impl FnMut(DesktopAction) -> Result<DesktopState, String>,
) -> Result<(), String> {
    fn check_frame(frame: &DesktopState) -> Result<(), String> {
        if frame.request.is_some() || frame.notification.is_some() {
            return Err("The synthetic flow must not launch a dialog or a notification".into());
        }
        Ok(())
    }
    fn dispatch(host: &mut Host) -> Result<(), String> {
        // A complete catalog walk can outlast Windows' unresponsive-window
        // timeout. Service deferred input, drawing and timers between every
        // native click instead of leaving hundreds of queued wake messages.
        let mut message = MSG::default();
        for _ in 0..256 {
            while let Some(event) = next_event() {
                if !host.handle(event)? {
                    return Err("Unexpected quit during native flow".into());
                }
            }
            // SAFETY: The message and control handles belong to this UI
            // thread. We never post pointer or keyboard events to other apps.
            unsafe {
                if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) == 0 {
                    return Ok(());
                }
                if message.message == WM_QUIT {
                    return Err("Native flow window was closed".into());
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Err("Native flow message queue did not settle".into())
    }
    check_frame(&initial)?;
    if steps.is_empty() || initial.section != coderim_presentation::Section::Providers {
        return Err("Flow must start with a provider selection".into());
    }
    let (sender, received) = mpsc::channel();
    let mut host = Host::new(initial, sender)?;
    host.dashboard.show();
    dispatch(&mut host)?;
    for (index, expected) in steps.iter().enumerate() {
        let button = host
            .dashboard
            .prepare_flow_click(&host.state, expected)
            .map_err(|e| format!("Step {} failed. {e}", index + 1))?;
        dispatch(&mut host)?;
        // SAFETY: BM_CLICK sends the normal WM_COMMAND on the UI thread,
        // with no synthetic pointer injection or input to any other process.
        unsafe {
            if IsWindowVisible(button) == 0 || IsWindowEnabled(button) == 0 {
                return Err(format!(
                    "Step {} targets an unavailable native button",
                    index + 1
                ));
            }
            SendMessageW(button, BM_CLICK, 0, 0);
        }
        dispatch(&mut host)?;
        let action = received
            .try_recv()
            .map_err(|_| format!("Step {} sent no action", index + 1))?;
        if &action != expected || received.try_recv().is_ok() {
            return Err(format!(
                "Step {} sent a different or duplicate action",
                index + 1
            ));
        }
        let next = update(action)?;
        check_frame(&next)?;
        host.update(next)?;
        dispatch(&mut host)?;
    }
    host.dashboard.verify_usage(&host.state)?;
    if host.state.rings.len() != 2
        || !["codex", "claude"]
            .iter()
            .all(|id| host.state.rings.iter().any(|ring| ring.id == *id))
        || !host.notch.visible()
        || host.panel.count != 2
        || received.try_recv().is_ok()
    {
        return Err("The final usage view must show both provider rings exactly once".into());
    }
    // SAFETY: Force the actual paint handler before the fixture is torn down.
    unsafe {
        UpdateWindow(host.notch.0);
    }
    if !graphics::painted() {
        return Err("Usage ring rendering failed".into());
    }
    Ok(())
}
