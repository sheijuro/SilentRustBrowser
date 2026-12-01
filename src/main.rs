#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};

mod adblock;
mod bookmarks;
mod browser;
mod favicon;
mod memory;
mod storage;
mod ui;
mod vault;

use browser::{Browser, Event, Shortcut};
use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};
use ui::{Action, Menu, Popup, Shell};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::{Theme, Window, WindowId},
};

#[derive(Clone, Copy)]
pub(crate) enum WindowCommand {
    Minimize,
    ToggleMaximized,
    ToggleFullscreen,
    Fullscreen(bool),
}

const UPDATE_INTERVAL: Duration = Duration::from_secs(2);

fn main() {
    if let Err(error) = run() {
        show_startup_error(&error.to_string());
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    // Set before creating any WebView2 environment or application worker.
    std::env::set_var("WEBVIEW2_DEFAULT_BACKGROUND_COLOR", "FF000000");
    unsafe {
        windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!(
            "sheijuro.Silent.Browser"
        ))?;
    }
    let event_loop = EventLoop::<Event>::with_user_event().build()?;
    let browser = Browser::new(event_loop.create_proxy());
    browser.prepare_profile()?;
    let mut app = App::new(browser, event_loop.create_proxy());
    event_loop.run_app(&mut app)?;
    Ok(())
}

use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::WindowsAndMessaging::{
        GetWindowLongW, GetWindowPlacement, SetWindowLongW, SetWindowPlacement, SetWindowPos,
        GWL_EXSTYLE, GWL_STYLE, HWND_TOP, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SWP_NOZORDER, WINDOWPLACEMENT, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW,
    },
};

struct FullscreenRestore {
    placement: WINDOWPLACEMENT,
    style: i32,
    ex_style: i32,
}

impl FullscreenRestore {
    fn enter(window: &Window, hwnd: HWND) -> windows::core::Result<Self> {
        unsafe {
            let mut monitor = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor).ok()?;
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(hwnd, &mut placement)?;
            let saved = Self {
                placement,
                style: GetWindowLongW(hwnd, GWL_STYLE),
                ex_style: GetWindowLongW(hwnd, GWL_EXSTYLE),
            };
            let target_monitor = window.current_monitor();
            // The undecorated shadow reserves one client pixel in WM_NCCALCSIZE.
            window.set_undecorated_shadow(false);
            if window.is_maximized() {
                window.set_maximized(false);
            }
            // Keep winit's fullscreen flag and its taskbar notification in sync with the HWND.
            window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(target_monitor)));
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE).0 as i32);
            let r = monitor.rcMonitor;
            if let Err(error) = SetWindowPos(hwnd, HWND_TOP, r.left, r.top,
                r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER) {
                saved.restore(window, hwnd)?;
                return Err(error);
            }
            Ok(saved)
        }
    }

    fn restore(&self, window: &Window, hwnd: HWND) -> windows::core::Result<()> {
        window.set_fullscreen(None);
        window.set_undecorated_shadow(true);
        unsafe {
            SetWindowLongW(hwnd, GWL_STYLE, self.style);
            SetWindowLongW(hwnd, GWL_EXSTYLE, self.ex_style);
            SetWindowPos(hwnd, None, 0, 0, 0, 0,
                SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE)?;
            SetWindowPlacement(hwnd, &self.placement)
        }
    }
}

struct WindowDrag {
    window: WindowId,
    tab: u64,
    anchor_x: f64,
    last_position: Option<(i32, i32, u64)>,
}

struct App {
    drag: Option<WindowDrag>,
    parked: Vec<WindowState>,
    primary: Option<WindowId>,
    events: EventLoopProxy<Event>,
    fullscreen_restore: Option<FullscreenRestore>,
    geometry_dirty: bool,
    browser: Browser,
    shell: Shell,
    renderer: Option<Renderer>,
    window: Option<Arc<Window>>,
    modifiers: ModifiersState,

    next_frame: Option<Instant>,
    prewarm_at: Option<Instant>,
    popup_window: Option<(Arc<Window>, Renderer)>,
    popup_anchor: Option<egui::Pos2>,
    popup_due: Option<Instant>,
    popup_icons: crate::favicon::Favicons,
}

#[derive(Default)]
struct WindowState {
    tabs: Vec<browser::Tab>,
    active: usize,
    suggestions: bool,
    spare_view: Option<browser::Live>,
    fullscreen_restore: Option<FullscreenRestore>,
    geometry_dirty: bool,
    shell: Shell,
    renderer: Option<Renderer>,
    window: Option<Arc<Window>>,
    modifiers: ModifiersState,
    next_frame: Option<Instant>,
    prewarm_at: Option<Instant>,
    popup_window: Option<(Arc<Window>, Renderer)>,
    popup_anchor: Option<egui::Pos2>,
    popup_due: Option<Instant>,
    popup_icons: crate::favicon::Favicons,

}

impl WindowState {
    fn exchange(&mut self, app: &mut App) {
        std::mem::swap(&mut self.fullscreen_restore, &mut app.fullscreen_restore);
        std::mem::swap(&mut self.geometry_dirty, &mut app.geometry_dirty);
        std::mem::swap(&mut self.shell, &mut app.shell);
        std::mem::swap(&mut self.renderer, &mut app.renderer);
        std::mem::swap(&mut self.window, &mut app.window);
        std::mem::swap(&mut self.modifiers, &mut app.modifiers);
        std::mem::swap(&mut self.next_frame, &mut app.next_frame);
        std::mem::swap(&mut self.prewarm_at, &mut app.prewarm_at);
        std::mem::swap(&mut self.popup_window, &mut app.popup_window);
        std::mem::swap(&mut self.popup_anchor, &mut app.popup_anchor);
        std::mem::swap(&mut self.popup_due, &mut app.popup_due);
        std::mem::swap(&mut self.popup_icons, &mut app.popup_icons);
        std::mem::swap(&mut self.tabs, &mut app.browser.tabs);
        std::mem::swap(&mut self.active, &mut app.browser.active);
        std::mem::swap(&mut self.suggestions, &mut app.browser.suggestions);
        std::mem::swap(&mut self.spare_view, &mut app.browser.spare_view);
    }
}
impl App {
    fn new(browser: Browser, events: EventLoopProxy<Event>) -> Self {
        let mut shell = Shell::default();
        shell.icons.connect(events.clone());
        App {
        drag: None, parked: Vec::new(), primary: None,
        events: events.clone(),
        fullscreen_restore: None,
        geometry_dirty: false,
        browser,
        shell,
        renderer: None,
        window: None,
        modifiers: ModifiersState::empty(),

        next_frame: None,
        prewarm_at: None,
        popup_window: None,
        popup_anchor: None,
        popup_due: None,
        popup_icons: Default::default(),
    }
    }

    fn make_window(&self, event_loop: &ActiveEventLoop, position: Option<winit::dpi::PhysicalPosition<i32>>)
        -> Result<(Arc<Window>, Renderer), Box<dyn Error>> {
        let icon = image::load_from_memory_with_format(
            include_bytes!("../assets/silent-64.png"),
            image::ImageFormat::Png,
        )
        .expect("embedded Silent PNG")
        .into_rgba8();
        let (width, height) = icon.dimensions();
        let icon = winit::window::Icon::from_rgba(icon.into_raw(), width, height)
            .expect("embedded Silent window icon");
        let attributes = Window::default_attributes()
            .with_title("Silent")
            .with_window_icon(Some(icon.clone()))
            .with_taskbar_icon(Some(icon))
            .with_no_redirection_bitmap(true)
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_theme(Some(window_theme(self.browser.data.settings.theme)))
            .with_inner_size(LogicalSize::new(1120, 720))
            .with_min_inner_size(LogicalSize::new(800, 440));
        let attributes = if let Some(pos) = position { attributes.with_position(pos) } else { attributes };
        let window = Arc::new(event_loop.create_window(attributes)?);
        style_window(&window, self.browser.data.settings.theme);
        let renderer = Renderer::new(window.clone(), self.browser.data.settings.theme)?;
        Ok((window, renderer))
    }

    fn select_window(&mut self, id: WindowId) {
        if self.window.as_ref().is_some_and(|w| w.id() == id) { return; }
        if let Some(i) = self.parked.iter().position(|state| state.window.as_ref().is_some_and(|w| w.id() == id)
            || state.popup_window.as_ref().is_some_and(|(w,_)| w.id() == id)) {
            let mut state = self.parked.swap_remove(i);
            state.exchange(self);
            self.parked.push(state);
        }
    }

    fn for_other_windows(&mut self, mut visit: impl FnMut(&mut App, &Window)) {
        let Some(home) = self.window.as_ref().map(|w| w.id()) else { return };
        let windows: Vec<_> = self.parked.iter().filter_map(|s| s.window.clone()).collect();
        for window in windows {
            self.select_window(window.id());
            visit(self, &window);
        }
        self.select_window(home);
    }

    fn close_window(&mut self, events: &ActiveEventLoop) {
        if let Some(mut state) = self.parked.pop() {
            if self.window.as_ref().map(|w| w.id()) == self.primary {
                self.primary = state.window.as_ref().map(|w| w.id());
            }
            state.exchange(self);
            self.browser.other_windows = !self.parked.is_empty();
        } else {
            events.exit();
        }
    }

    fn dock_target(&self, x: i32, y: i32, pinned: bool) -> Option<(Arc<Window>, usize)> {
        self.parked.iter().find_map(|state| {
            let w = state.window.as_ref()?;
            if w.is_minimized() == Some(true) { return None }
            let origin = w.inner_position().ok()?;
            let ppp = state.renderer.as_ref()?.context.pixels_per_point();
            let dx = (x-origin.x) as f32 / ppp;
            let dy = (y-origin.y) as f32 / ppp;
            (dx >= 0. && x < origin.x + w.inner_size().width as i32 && (0.0..36.).contains(&dy))
                .then(|| (w.clone(), ui::tab_insert_index(&state.shell.tab_rects, dx, state.tabs.iter().take_while(|t| t.pinned).count(), pinned)))
        })
    }

    fn track_drag(&mut self, events: &ActiveEventLoop) {
        if self.drag.is_none() { return; }
        use windows::Win32::{Foundation::POINT, UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            WindowsAndMessaging::GetCursorPos,
        }};
        let down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) }.is_ok() {
            self.track_drag_at(events, point.x, point.y, down);
        } else {
            self.drag = None;
            self.for_other_windows(|app, _| {
                if app.shell.dock_marker.take().is_some() { app.schedule_main_frame(); }
            });
        }
    }

    fn track_drag_at(&mut self, events: &ActiveEventLoop, x: i32, y: i32, down: bool) {
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER};
        let Some(mut drag) = self.drag.take() else { return };
        self.select_window(drag.window);
        let Some(window) = self.window.clone().filter(|w| w.id() == drag.window) else { return };
        let Some(tab) = self.browser.tabs.iter().find(|tab| tab.id == drag.tab) else { return };
        let target = self.dock_target(x, y, tab.pinned);
        for state in &mut self.parked {
            let marker = target.as_ref().and_then(|(w, slot)| {
                if !down || state.window.as_ref()?.id() != w.id() { return None; }
                Some(*slot)
            });
            if state.shell.dock_marker != marker {
                state.shell.dock_marker = marker;
                state.next_frame = Some(Instant::now());
            }
        }
        let scale = window.scale_factor();
        if down {
            let key = (x, y, scale.to_bits());
            if drag.last_position != Some(key) {
                if let Some(hwnd) = window_hwnd(&window) {
                    let x = x - (drag.anchor_x * scale).round() as i32;
                    let y = y - (17. * scale).round() as i32;
                    if unsafe { SetWindowPos(hwnd, None, x, y, 0, 0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) }.is_err() { return; }
                }
                drag.last_position = Some(key);
            }
            self.drag = Some(drag);
        } else if target.is_some() {
            if let Ok(origin) = window.inner_position() {
                let pos = egui::pos2(((x-origin.x) as f64 / scale) as f32,
                    ((y-origin.y) as f64 / scale) as f32);
                if let Err(error) = self.transfer(events, &window, drag.tab, pos) {
                    self.browser.status = Some(error.to_string());
                }
            }
        }
    }

    fn transfer(&mut self, events: &ActiveEventLoop, source: &Window, id: u64, pointer: egui::Pos2)
        -> Result<(), Box<dyn Error>> {
        self.transfer_inner(events, source, id, pointer, true)
    }

    fn transfer_inner(&mut self, events: &ActiveEventLoop, source: &Window, id: u64,
        pointer: egui::Pos2, allow_dock: bool) -> Result<(), Box<dyn Error>> {
        let Some(index) = self.browser.tabs.iter().position(|tab| tab.id == id) else { return Ok(()) };
        let origin = source.inner_position()?;
        let scale = source.scale_factor();
        let x = origin.x + (pointer.x as f64 * scale).round() as i32;
        let y = origin.y + (pointer.y as f64 * scale).round() as i32;
        let existing = allow_dock.then(|| self.dock_target(x, y, self.browser.tabs[index].pinned)).flatten();
        let existing_target_needs_reparent = existing.is_some();
        let (target, slot) = if let Some(pair) = existing { pair } else {
            if self.browser.tabs.len() < 2 { return Ok(()) }
            let (window, renderer) = self.make_window(events, Some(winit::dpi::PhysicalPosition::new(
                x - (125. * scale) as i32, y - (16. * scale) as i32)))?;
            self.browser.tabs[index].reparent(&window)?;
            let mut state = WindowState::default();
            state.shell.icons.connect(self.events.clone());
            state.window = Some(window.clone());
            state.renderer = Some(renderer);
            self.parked.push(state);
            self.browser.other_windows = true;
            (window, 0)
        };
        if existing_target_needs_reparent { self.browser.tabs[index].reparent(&target)?; }
        let tab = self.browser.tabs.remove(index);
        self.shell.forget_tab(id);
        let active = self.browser.active;
        self.browser.active = if index < active {active - 1} else { active.min(self.browser.tabs.len().saturating_sub(1)) };
        if index == active { self.browser.activate(source); }
        self.schedule_main_frame();
        let retire = self.browser.tabs.is_empty() && self.primary != Some(source.id());
        self.select_window(target.id());
        self.browser.mark_inactive();
        let pinned = self.browser.tabs.iter().take_while(|t| t.pinned).count();
        let slot = if tab.pinned {slot.min(pinned)} else {slot.max(pinned).min(self.browser.tabs.len())};
        self.browser.tabs.insert(slot, tab);
        self.browser.active = slot;
        self.browser.activate(&target);
        self.schedule_main_frame();
        if retire {self.parked.retain(|s| s.window.as_ref().is_none_or(|w| w.id() != source.id()));}
        self.browser.other_windows = !self.parked.is_empty();
        target.focus_window();
        Ok(())
    }
    fn tick(&mut self, event_loop: &ActiveEventLoop) {
        if self.popup_due.is_some_and(|due| due <= Instant::now()) {
            self.popup_due = None;
            self.redraw_popup(event_loop);
        }
        let now = Instant::now();
        let redraw = self.next_frame.is_some_and(|due| due <= now);
        if redraw {
            self.next_frame = None;
            if let Some(window) = self.window.clone() {
                self.redraw_main(&window, event_loop);
            }
        }
        if self.prewarm_at.is_some_and(|due| now >= due) {
            self.prewarm_at = None;
            if self
                .next_frame
                .is_some_and(|due| due <= now + Duration::from_millis(20))
                || redraw
            {
                self.prewarm_at = Some(now + Duration::from_millis(150));
            } else if let Some(window) = &self.window {
                if window.is_minimized() != Some(true) {
                    self.browser.prewarm(window);
                }
            }
        }
    }

    fn redraw_main(&mut self, window: &Window, event_loop: &ActiveEventLoop) {
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 || window.is_minimized() == Some(true) {
            return;
        }
        if std::mem::take(&mut self.geometry_dirty) {
            self.browser.resize_to(window, size);
            if self.shell.menu.is_some() || self.shell.popup.is_some() {
                self.position_popup(window);
            }
        }
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let mut actions = Vec::new();
        let zooming = self.browser.advance_zoom();
        let mut icons_uploaded = false;
        self.next_frame = renderer.draw(window, |ctx| {
            if !icons_uploaded {
                self.shell.icons.upload_ready(ctx);
                icons_uploaded = true;
            }
            self.shell.draw(ctx, &self.browser, &mut actions, window.fullscreen().is_some());
            if zooming {
                ctx.request_repaint();
            }
        });
        if !actions.is_empty() {
            for action in actions {
                self.handle_action(action, window, event_loop);
            }
            self.show_popup(event_loop, window);
            self.schedule_main_frame();
        }
    }

    fn redraw_popup(&mut self, event_loop: &ActiveEventLoop) {
        let Some(owner) = self.window.clone() else {
            return;
        };
        let Some((popup, renderer)) = self.popup_window.as_mut() else {
            return;
        };
        if popup.is_visible() != Some(true) {
            return;
        }
        let mut actions = Vec::new();
        std::mem::swap(&mut self.shell.icons, &mut self.popup_icons);
        let mut icons_uploaded = false;
        self.popup_due = renderer.draw(popup, |ctx| {
            if !icons_uploaded {
                self.shell.icons.upload_ready(ctx);
                icons_uploaded = true;
            }
            self.shell.draw_popup(ctx, &self.browser, &mut actions);
        });
        std::mem::swap(&mut self.shell.icons, &mut self.popup_icons);
        if !actions.is_empty() {
            for action in actions {
                self.handle_action(action, &owner, event_loop);
            }
            self.show_popup(event_loop, &owner);
            self.schedule_main_frame();
        }
    }

    fn schedule_main_frame(&mut self) {
        self.next_frame = Some(Instant::now());
    }

    fn set_menu(&mut self, menu: Option<Menu>) {
        if menu != Some(Menu::Passwords) {
            self.shell.leave_passwords();
        }
        let entering_settings = menu == Some(Menu::Settings) && self.shell.menu != menu;
        self.shell.menu = menu;
        if entering_settings {
            if let Some(w) = &self.window { self.browser.bookmark_job(w.id(), bookmarks::Job::Detect); }
        }
        self.shell.popup = None;
        self.popup_anchor = None;
        if menu.is_some() {
            self.browser.suggestions = false;
            if let Some(window) = &self.window {
                self.browser.resize(window);
            }
        } else if let Some((window, _)) = &self.popup_window {
            window.set_visible(false);
            self.popup_due = None;
        }
    }
    fn position_popup(&self, owner: &Window) {
        let Some((window, _)) = &self.popup_window else {
            return;
        };
        let Ok(origin) = owner.inner_position() else {
            return;
        };
        let scale = owner.scale_factor();
        let client = owner.inner_size();
        let width = if self.shell.menu.is_some() {
            380.
        } else if matches!(self.shell.popup, Some(Popup::Find | Popup::Edit(_))) {
            340.
        } else {
            264.
        };
        let height = if self.shell.menu.is_some() {
            520.
        } else {
            match self.shell.popup {
                Some(Popup::Tab(_)) => 350.,
                Some(Popup::Bookmark(Some(_))) => 244.,
                Some(Popup::Bookmark(None)) => 100.,
                Some(Popup::Edit(_)) => 174.,
                _ => 44.,
            }
        };
        let logical_width = f64::min(width, f64::from(client.width) / scale);
        let header = self.browser.content_top(owner);
        let logical_height = f64::min(
            height,
            (f64::from(client.height) / scale - f64::from(header)).max(44.),
        );
        let max_x = (f64::from(client.width) / scale - logical_width - 8.).max(0.);
        let x = self
            .popup_anchor
            .map_or(max_x, |p| f64::from(p.x).clamp(0., max_x));
        let y = self
            .popup_anchor
            .map_or(f64::from(header) + 5., |p| f64::from(p.y) + 2.);
        let y = y.min((f64::from(client.height) / scale - logical_height).max(0.));
        let size = LogicalSize::new(logical_width, logical_height);
        if window.inner_size() != size.to_physical(window.scale_factor()) {
            let _ = window.request_inner_size(size);
        }
        let position = winit::dpi::PhysicalPosition::new(
            origin.x + (x * scale).round() as i32,
            origin.y + (y * scale).round() as i32,
        );
        if window.outer_position().ok() != Some(position) {
            window.set_outer_position(position);
        }
    }
    fn show_popup(&mut self, event_loop: &ActiveEventLoop, owner: &Window) {
        if self.shell.menu.is_none() && self.shell.popup.is_none() {
            return;
        }
        if self.popup_window.is_none() {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let Ok(handle) = owner.window_handle() else {
                return;
            };
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return;
            };
            let attrs = Window::default_attributes()
                .with_title("Silent · Меню")
                .with_theme(Some(window_theme(self.browser.data.settings.theme)))
                .with_owner_window(handle.hwnd.get() as _)
                .with_decorations(false)
                .with_transparent(true)
                .with_undecorated_shadow(true)
                .with_visible(false)
                .with_inner_size(LogicalSize::new(380., 520.));
            let result = event_loop
                .create_window(attrs)
                .map(Arc::new)
                .map_err(|e| e.to_string())
                .and_then(|window| {
                    style_window(&window, self.browser.data.settings.theme);
                    self.renderer.as_ref().ok_or("Основное окно ещё не готово.")?.for_popup(window.clone(), self.browser.data.settings.theme)
                        .map(|renderer| (window, renderer))
                        .map_err(|e| e.to_string())
                });
            match result {
                Ok(popup) => {
                    self.popup_window = Some(popup);
                    self.popup_icons.share_worker(&self.shell.icons);
                }
                Err(error) => {
                    self.browser.status = Some(error);
                    self.set_menu(None);
                    return;
                }
            }
        }
        self.position_popup(owner);
        if let Some((window, renderer)) = &self.popup_window {
            if matches!(self.shell.popup, Some(Popup::Find)) && window.is_visible() != Some(true) {
                renderer
                    .context
                    .memory_mut(|m| m.request_focus(egui::Id::new("find-in-page")));
            }
            if window.is_visible() != Some(true) {
                window.set_visible(true);
                window.focus_window();
            }
            self.popup_due = Some(Instant::now());
        }
    }

    fn request_window_command(&self, command: WindowCommand) {
        if let Some(w) = &self.window { let _ = self.events.send_event(Event::WindowCommand(w.id(), command)); }
    }

    fn schedule_geometry(&mut self) {
        self.geometry_dirty = true;
        self.schedule_main_frame();
    }

    fn fullscreen(&mut self, window: &Window, on: bool) {
        if self.fullscreen_restore.is_some() == on {
            return;
        }
        self.set_menu(None);
        self.browser.suggestions = false;
        if !on {
            self.browser.exit_video();
        }
        let Some(hwnd) = window_hwnd(window) else { return };
        let result = if on {
            FullscreenRestore::enter(window, hwnd).map(|saved| self.fullscreen_restore = Some(saved))
        } else if let Some(saved) = &self.fullscreen_restore {
            saved.restore(window, hwnd).map(|()| self.fullscreen_restore = None)
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.browser.status = Some(error.to_string());
        }
        self.schedule_geometry();
    }
    fn shortcut(&mut self, shortcut: Shortcut, window: &Window) {
        match shortcut {
            Shortcut::NewTab => {
                if window.fullscreen().is_some() {
                    self.request_window_command(WindowCommand::Fullscreen(false));
                }
                self.browser.add_tab();
                self.set_menu(None);
                self.shell.next_address_focus = true;
            }
            Shortcut::ReopenTab => self.browser.reopen_tab(window),
            Shortcut::SelectNumber(index) => self.browser.select_number(index, window),
            Shortcut::CloseTab => {
                if self.browser.tabs.is_empty() { return; }
                if window.fullscreen().is_some() {
                    self.request_window_command(WindowCommand::Fullscreen(false));
                }
                self.shell.begin_close(self.browser.active_tab().id);
            }
            Shortcut::NextTab(back) => {
                self.browser.cycle_tab(back, window);
            }
            Shortcut::Find => {
                if self.browser.on_new_tab() {
                    return;
                }
                self.set_menu(None);
                self.shell.popup = Some(Popup::Find);
            }
            Shortcut::Address => {
                if window.fullscreen().is_some() {
                    self.request_window_command(WindowCommand::Fullscreen(false));
                }
                self.browser.focus_shell();
                self.shell.next_address_focus = true;
                self.set_menu(None);
            }
            Shortcut::Navigate(d) => self.browser.navigate(d, window),
            Shortcut::Zoom(step) => self.browser.zoom_by(step),
            Shortcut::Fullscreen => self.request_window_command(WindowCommand::ToggleFullscreen),
            Shortcut::Escape => {
                if window.fullscreen().is_some() {
                    self.request_window_command(WindowCommand::Fullscreen(false));
                }
            }
            Shortcut::Reload => self.browser.navigate(0, window),
        }
        self.schedule_main_frame();
    }

    fn handle_action(&mut self, action: Action, window: &Window, event_loop: &ActiveEventLoop) {
        match action {
            Action::Popup(popup, anchor) => {
                self.shell.menu = None;
                self.browser.suggestions = false;
                self.browser.resize(window);
                if anchor.is_some() {
                    self.popup_anchor = anchor;
                }
                if let Popup::Edit(original) = &popup {
                    let entry = original.as_ref().and_then(|u| {
                        if u.is_empty() {
                            Some(&self.browser.active_tab().page)
                        } else {
                            self.browser.data.bookmarks.iter().find(|e| e.url == *u)
                        }
                    });
                    self.shell.edit_title = entry.map_or_else(String::new, |e| e.title.clone());
                    self.shell.edit_url = entry.map_or_else(String::new, |e| e.url.clone());
                    self.shell.edit_error = None;
                }
                self.shell.popup = Some(popup);
            }
            Action::TabCommand(id, command) => self.browser.tab_command(id, command, window),
            Action::MoveTab(id, index) => self.browser.move_tab(id, index),
            Action::MoveBookmark(from, to) => {
                let items = &mut self.browser.data.bookmarks;
                if let (Some(a), Some(b)) = (
                    items.iter().position(|e| e.url == from),
                    items.iter().position(|e| e.url == to),
                ) {
                    if a != b {
                        let entry = items.remove(a);
                        items.insert(b, entry);
                        self.browser.mark_data_dirty();
                    }
                }
            }
            Action::BookmarkIconsOnly(url) => {
                let compact = &mut self.browser.data.bookmark_icons_only;
                if !compact.remove(&url) {
                    compact.insert(url);
                }
                self.browser.save();
            }
            Action::RefreshBookmarkIcon(url) => {
                self.shell.icons.refresh(&url);
            }
            Action::EditBookmark(original, title, url) => {
                if let Some(url) = url::Url::parse(url.trim())
                    .ok()
                    .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
                {
                    let url = url.to_string();
                    if self
                        .browser
                        .data
                        .bookmarks
                        .iter()
                        .any(|e| e.url == url && Some(&e.url) != original.as_ref())
                    {
                        self.shell.edit_error = Some("Этот адрес уже есть в закладках.".into());
                    } else {
                        let title = if title.trim().is_empty() {
                            url.clone()
                        } else {
                            title.trim().into()
                        };
                        if let Some(e) = original.and_then(|u| {
                            self.browser.data.bookmarks.iter_mut().find(|e| e.url == u)
                        }) {
                            e.title = title;
                            if self.browser.data.bookmark_icons_only.remove(&e.url) {
                                self.browser.data.bookmark_icons_only.insert(url.clone());
                            }
                            e.url = url;
                        } else {
                            self.browser.data.bookmarks.push(storage::Entry {
                                title,
                                url,
                                firefox_toolbar: None,
                            });
                        }
                        self.browser.save();
                        self.set_menu(None);
                    }
                } else {
                    self.shell.edit_error = Some("Введите адрес http:// или https://.".into());
                }
            }
            Action::RestoreTabs => {
                self.browser.data.settings.restore_tabs ^= true;
                self.browser.save_settings();
            }
            Action::Reopen => self.browser.reopen_tab(window),
            Action::Find(query, back) => self.browser.find(&query, back),
            Action::ResetZoom => self.browser.zoom_by(0),
            Action::AddTab => self.shortcut(Shortcut::NewTab, window),
            Action::CloseTab(id) => {
                self.shell.begin_close(id);
            }
            Action::FinishClose(id) => {
                self.shell.forget_tab(id);
                self.browser.close_tab(id, window);
            }
            Action::Detach(id, pointer, anchor) => {
                let _ = self.events.send_event(Event::Transfer(window.id(), id, pointer, anchor));
            }
            Action::SelectTab(id) => self.browser.select_tab(id, window),
            Action::Address(address) => {
                self.browser.open_text(&address, window);
                self.set_menu(None);
            }
            Action::OpenBackground(url) => self.browser.open_background(url, window),
            Action::Open(url) => {
                self.browser.open_url(url, window);
                self.set_menu(None);
            }
            Action::Navigate(direction) => self.browser.navigate(direction, window),
            Action::Home => self.browser.home(),
            Action::Sleep => {
                self.browser.sleep_background(false);
            }
            Action::Minimize => self.request_window_command(WindowCommand::Minimize),
            Action::Maximize => self.request_window_command(WindowCommand::ToggleMaximized),
            Action::CloseWindow => self.close_window(event_loop),
            Action::Drag => {
                let _ = window.drag_window();
            }
            Action::Suggest(on) => {
                self.browser.suggestions = on;
                self.browser.resize(window);
            }
            Action::HideDownload => {
                self.browser.download = None;
                self.browser.resize(window);
            }
            Action::RevealDownload => {
                if let Some((_, path, Some(true))) = &self.browser.download {
                    use std::os::windows::process::CommandExt;
                    let _ = std::process::Command::new("explorer.exe")
                        .raw_arg(format!("/select,\"{}\"", path.display()))
                        .spawn();
                }
            }
            Action::Bookmark => self.browser.toggle_bookmark(),
            Action::RemoveBookmark(url) => {
                self.browser.data.bookmarks.retain(|entry| entry.url != url);
                self.browser.data.bookmark_icons_only.remove(&url);
                self.browser.save();
            }
            Action::RemoveVisit(index) => {
                if index < self.browser.data.history.len() {
                    self.browser.data.history.remove(index);
                    self.browser.save();
                }
            }
            Action::PasswordToggle => {
                self.shell.password_status = self.browser.toggle_passwords().err();
                self.for_other_windows(|app, _| {
                    if let Err(e) = app.browser.apply_passwords(app.browser.data.settings.save_passwords) {
                        app.browser.status = Some(e);
                    }
                });
            }
            Action::PasswordManager => {
                self.set_menu(Some(Menu::Passwords));
                self.refresh_vault();
            }
            Action::SaveLogin(draft) => {
                self.add_login(draft);
            }
            Action::ImportLogins => {
                self.shell.vault_importing = true;
                self.browser.pick_password_csv(window.id());
            }
            Action::RemoveLogin(id) => {
                match vault::Vault::open().and_then(|vault| vault.delete(id)) {
                    Ok(()) => {
                        self.shell.hide_password();
                        self.refresh_vault();
                        self.shell.vault_message = Some("Запись удалена.".into());
                    }
                    Err(e) => self.shell.vault_message = Some(e.to_string()),
                }
            }
            Action::RevealLogin(id) => {
                self.shell.hide_password();
                match vault::Vault::open().and_then(|vault| vault.password(id)) {
                    Ok(secret) => self.shell.visible_login = Some((id, secret)),
                    Err(e) => self.shell.vault_message = Some(e.to_string()),
                }
            }
            Action::CopyLogin(id) => {
                match vault::Vault::open().and_then(|vault| vault.password(id)) {
                    Ok(secret) => {
                        if let Some(renderer) = &self.renderer {
                            renderer.context.copy_text(secret);
                            self.shell.copied_login = Some(id);
                            self.shell.vault_message = Some("Скопировано".into());
                        }
                    }
                    Err(e) => self.shell.vault_message = Some(e.to_string()),
                }
            }
            Action::ClearPasswords => {
                if let Err(e) = vault::Vault::open().and_then(|vault| vault.clear()) {
                    self.shell.password_status = Some(format!("Не удалось очистить хранилище Silent: {e}"));
                    return;
                }
                self.shell.logins.clear();
                self.shell.clear_pending = true;
                if let Err(e) = self.browser.clear_passwords(window) {
                    self.browser.finish_password_clear();
                    self.shell.password_status = Some(format!("Хранилище Silent очищено. Ошибка WebView2: {e}"));
                    self.shell.clear_pending = false;
                }
            }
            Action::AdBlock => {
                self.browser.toggle_adblock(window);
                self.for_other_windows(|app, w| app.browser.refresh_adblock(w));
            }
            Action::SetMenu(menu) => self.set_menu(menu),
            Action::SearchEngine(engine) => {
                self.browser.data.settings.search = engine;
                self.browser.save_settings();
            }
            Action::Theme(theme) => {
                self.browser.data.settings.theme = theme;
                self.browser.save_settings();
                self.for_other_windows(|app, peer| {
                    app.browser.apply_webview_theme();
                    apply_window_theme(peer, theme);
                    if let Some(r) = &app.renderer { Shell::install_style(&r.context, theme); }
                    if let Some((w,r)) = &app.popup_window {
                        apply_window_theme(w, theme);
                        Shell::install_style(&r.context, theme);
                        app.popup_due = Some(Instant::now());
                    }
                    app.schedule_main_frame();
                });
                self.browser.apply_webview_theme();
                apply_window_theme(window, theme);
                if let Some(renderer) = &self.renderer {
                    Shell::install_style(&renderer.context, theme);
                }
                if let Some((popup, renderer)) = &self.popup_window {
                    apply_window_theme(popup, theme);
                    Shell::install_style(&renderer.context, theme);
                }
                self.schedule_main_frame();
                self.popup_due = Some(Instant::now());
            }
            Action::ClearHistory(enabled) => {
                self.browser.data.settings.clear_history_on_exit = enabled;
                self.browser.save_settings();
            }
            Action::BookmarkSource(source) => {
                self.browser.data.settings.bookmark_source = source;
                self.browser.save_settings();
            }
            Action::AutoSync(source) => {
                self.browser.data.settings.toggle_auto_sync(source);
                self.browser.save_settings();
            }
            Action::BookmarksBar => {
                self.browser.data.settings.bookmarks_bar ^= true;
                self.browser.resize(window);
                self.browser.save_settings();
            }
            Action::Sync => {
                let source = self.shell.sources.as_ref().and_then(|found| {
                    bookmarks::Source::select(found, self.browser.data.settings.bookmark_source)
                });
                self.start_bookmarks(bookmarks::Job::Sync(source));
            }
            Action::Import => self.start_bookmarks(bookmarks::Job::Import),
            Action::Export => {
                self.start_bookmarks(bookmarks::Job::Export(self.browser.data.bookmarks.clone()))
            }
        }
    }
    fn refresh_vault(&mut self) {
        match vault::Vault::open().and_then(|vault| vault.list()) {
            Ok(logins) => self.shell.logins = logins,
            Err(e) => self.shell.vault_message = Some(e.to_string()),
        }
    }

    fn add_login(&mut self, draft: vault::Draft) {
        match vault::Vault::open().and_then(|mut vault| vault.add(vec![draft])) {
            Ok((added, invalid)) => {
                self.shell.vault_message = Some(if invalid > 0 {
                    "Укажите адрес HTTP(S) и непустой пароль.".into()
                } else if added == 0 {
                    "Запись для этого сайта и логина уже существует.".into()
                } else {
                    self.shell.reset_login_form();
                    "Запись добавлена.".into()
                });
                if self.shell.menu == Some(Menu::Passwords) {
                    self.refresh_vault();
                }
            }
            Err(e) => self.shell.vault_message = Some(e.to_string()),
        }
    }

    fn start_bookmarks(&mut self, job: bookmarks::Job) {
        if !self.shell.busy {
            self.shell.busy = true;
            if let Some(w) = &self.window { self.browser.bookmark_job(w.id(), job); }
        }
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let result = self.make_window(event_loop, None);
        match result {
            Ok((window, renderer)) => {
                self.window = Some(window.clone());
                self.start_bookmarks(bookmarks::Job::Startup(
                    self.browser.data.settings.clone(),
                ));
                self.schedule_main_frame();
                if let Some(url) = std::env::args_os()
                    .nth(1)
                    .and_then(|v| v.into_string().ok())
                    .and_then(|v| url::Url::parse(&v).ok())
                    .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
                {
                    self.browser.open_url(url.into(), &window);
                } else {
                    self.browser.restore_session(&window);
                }
                self.primary = Some(window.id());
                self.prewarm_at = Some(Instant::now() + Duration::from_millis(350));
                self.renderer = Some(renderer);
                self.browser.start_memory_sampler();

            }
            Err(error) => {
                show_startup_error(&error.to_string());
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
        let owner = match &event {
            Event::Bookmarks(w, _) | Event::LoginsImported(w, _) | Event::PasswordsCleared(w, _) | Event::Transfer(w, ..) | Event::WindowCommand(w, _) => Some(*w),
            Event::Load(_, g, _) | Event::Location(_, g, _) | Event::Title(_, g, _) |
            Event::Video(_, g, _) | Event::Popup(_, g, _) | Event::WebKey(_, g, _) |
            Event::SuspendFinished(_, g, ..) | Event::WebMessage(_, g, ..) |
            Event::PageIcon {generation: g, ..} => self.parked.iter().find(|s|
                s.tabs.iter().any(|t| t.generation() == Some(*g))).and_then(|s| s.window.as_ref().map(|w| w.id())),
            _ => None,
        };
        if let Some(id) = owner {
            self.select_window(id);
            if self.window.as_ref().is_none_or(|w| w.id() != id)
                && matches!(event, Event::WindowCommand(..) | Event::Transfer(..)) {
                return;
            }
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        match event {
            Event::Transfer(_, id, pointer, anchor) => {
                if self.drag.is_some() { return; }
                if !self.browser.tabs.iter().any(|tab| tab.id == id) { return; }
                if self.browser.tabs.len() > 1 {
                    // Ignore docking during the initial split; the native drag handles it on release.
                    if let Err(error) = self.transfer_inner(event_loop, &window, id, pointer, false) {
                        self.browser.status = Some(error.to_string());
                        return;
                    }
                }
                if let Some(w) = &self.window {
                    self.drag = Some(WindowDrag {window: w.id(), tab: id,
                        anchor_x: f64::from(anchor), last_position: None});
                }
                return;
            }
            Event::WindowCommand(_, command) => {
                match command {
                    WindowCommand::Minimize => window.set_minimized(true),
                    WindowCommand::ToggleMaximized => {
                        window.set_maximized(!window.is_maximized());
                        self.schedule_geometry();
                    }
                    WindowCommand::ToggleFullscreen => {
                        self.fullscreen(&window, window.fullscreen().is_none());
                    }
                    WindowCommand::Fullscreen(on) => self.fullscreen(&window, on),
                }
                return;
            }
            Event::SuspendFinished(id, generation, since, success) => self.browser.suspend_finished(id, generation, since, success),
            Event::Location(id, generation, url) => {
                self.browser.update_location(id, generation, url)
            }
            Event::WebMessage(id, generation, page, command) => {
                use browser::WebCommand;
                if !self.browser.is_active_view(id, generation)
                    || self.browser.favicon_host(id, generation, &page).is_none()
                {
                    return;
                }
                match command {
                    WebCommand::Back => self.browser.navigate(-1, &window),
                    WebCommand::Forward => self.browser.navigate(1, &window),
                    WebCommand::Zoom(step) => self.browser.zoom_by(step),
                }
            }
            Event::Title(id, generation, title) => self.browser.update_title(id, generation, title),
            Event::Popup(id, generation, url) => {
                if self.browser.is_active_view(id, generation) && self.shell.menu.is_none() {
                    self.browser.open_background(url, &window);
                }
            }
            Event::Load(id, generation, on) => self.browser.mark_load(id, generation, on),
            Event::WebKey(id, generation, key) => {
                if self.browser.is_active_view(id, generation) {
                    self.shortcut(key, &window);
                    if matches!(key, Shortcut::Find) {
                        self.show_popup(event_loop, &window);
                    }
                }
            }
            Event::Video(id, generation, on) => {
                if self.browser.is_active_view(id, generation) {
                    self.request_window_command(WindowCommand::Fullscreen(on));
                }
            }
            Event::Download(url, path) => {
                self.browser.download = Some((url, path, None));
                self.browser.resize(&window);
            }
            Event::DownloadEnd(url, path, ok) => {
                if let Some((source, dest, status)) = &mut self.browser.download {
                    if *source == url && path.as_ref().is_none_or(|p| p == dest) {
                        *status = Some(ok);
                    }
                }
            }
            Event::LoginsImported(_, result) => {
                self.shell.vault_importing = false;
                match result {
                    Ok(Some((added, invalid))) => {
                        if self.shell.menu == Some(Menu::Passwords) {
                            self.refresh_vault();
                        }
                        self.shell.vault_message =
                            Some(format!("Импортировано: {added}. Некорректных записей: {invalid}."));
                    }
                    Ok(None) => self.shell.vault_message = None,
                    Err(error) => self.shell.vault_message = Some(error),
                }
            }
            Event::PasswordsCleared(_, result) => {
                self.browser.finish_password_clear();
                self.shell.clear_pending = false;
                self.shell.password_status = Some(
                    match result {
                        Ok(()) => "Сохранённые пароли удалены.".into(),
                        Err(e) => format!("Хранилище Silent очищено. Ошибка WebView2: {e}"),
                    },
                );
            }
            Event::StorageError(error) => {
                self.shell.feedback = Some(error.clone());
                self.browser.status = Some(error);
            }
            Event::Maintenance(ram_changed) => {
                self.for_other_windows(|app, _| {
                    app.browser.sleep_background(true);
                    if ram_changed && app.browser.on_new_tab() { app.schedule_main_frame(); }
                });
                self.browser.sleep_background(true);
                self.browser.flush_history();
                if self.primary == Some(window.id()) && self.browser.needs_prewarm()
                    && self.prewarm_at.is_none()
                    && window.is_minimized() != Some(true)
                {
                    self.prewarm_at = Some(Instant::now() + Duration::from_millis(180));
                }
                if !self.browser.on_new_tab() || !ram_changed {
                    return;
                }
            }
            Event::PageIcon {
                tab,
                generation,
                page,
                bytes,
                from_dom,
            } => {
                if let Some(host) = self.browser.favicon_host(tab, generation, &page) {
                    self.shell.icons.capture(host, bytes, from_dom);
                }
                return;
            }
            Event::Favicon(host, image) => {
                self.for_other_windows(|app, _| {
                    app.shell.icons.receive(host.clone(), image.clone());
                    if app.popup_window.is_some() { app.popup_icons.receive(host.clone(), image.clone()); }
                    app.schedule_main_frame();
                });
                if self.popup_window.is_some() {
                    self.popup_icons.receive(host.clone(), image.clone());
                }
                self.shell.icons.receive(host, image);
            }
            Event::Bookmarks(_, outcome) => {
                if let Some(found) = outcome.profiles {
                    self.shell.sources = Some(found);
                }
                if !outcome.detect_only {
                    self.shell.busy = false;
                }
                match outcome.result {
                    Ok(bookmarks::Change::Entries(entries)) => {
                        let mut updated = self.browser.data.bookmarks.clone();
                        let count = bookmarks::merge(&mut updated, entries);
                        std::mem::swap(&mut self.browser.data.bookmarks, &mut updated);
                        if self.browser.save() {
                            if let Some(source) = outcome.source {
                                self.shell.synced = Some((source, count));
                                self.shell.feedback = None;
                            } else {
                                self.shell.feedback = Some(format!("Добавлено закладок: {count}"));
                            }
                        } else {
                            self.browser.data.bookmarks = updated;
                            self.shell.feedback = Some("Не удалось сохранить закладки.".into());
                        }
                    }
                    Ok(bookmarks::Change::Message(msg)) => self.shell.feedback = msg,
                    Ok(bookmarks::Change::Detected) => {}
                    Err(e) => self.shell.feedback = Some(e),
                }
            }
        }
        if self.popup_window.as_ref().is_some_and(|(w, _)| w.is_visible() == Some(true)) {
            self.popup_due = Some(Instant::now());
        }
        self.schedule_main_frame();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.select_window(id);
        if self
            .popup_window
            .as_ref()
            .is_some_and(|(w, _)| w.id() == id)
        {
            if matches!(
                event,
                WindowEvent::Focused(false) | WindowEvent::CloseRequested
            ) {
                self.set_menu(None);
                self.schedule_main_frame();
                return;
            }
            let (popup, renderer) = self.popup_window.as_mut().unwrap();
            if popup.is_visible() != Some(true) {
                return;
            }
            let repaint = renderer.input.on_window_event(popup, &event).repaint;
            match event {
                WindowEvent::Resized(size) if size.width == 0 || size.height == 0 => return,
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::RedrawRequested => self.popup_due = Some(Instant::now()),
                _ if repaint => self.popup_due = Some(Instant::now()),
                _ => {}
            }
            return;
        }
        let Some(window) = self.window.clone().filter(|window| window.id() == id) else {
            return;
        };
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button,
            ..
        } = &event
        {
            let direction = match button {
                MouseButton::Back => -1,
                MouseButton::Forward => 1,
                _ => 0,
            };
            if direction != 0 {
                self.browser.navigate(direction, &window);
                self.schedule_main_frame();
                return;
            }
        }
        if let WindowEvent::MouseWheel { delta, .. } = &event {
            if self.modifiers.control_key() {
                let y = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    winit::event::MouseScrollDelta::PixelDelta(position) => position.y,
                };
                if y != 0. {
                    self.shortcut(Shortcut::Zoom(if y > 0. { 1 } else { -1 }), &window);
                }
                return;
            }
        }
        if matches!(event, WindowEvent::Focused(false)) {
            self.shell.cancel_drags();
            self.schedule_main_frame();
        }
        if let WindowEvent::ModifiersChanged(modifiers) = &event {
            self.modifiers = modifiers.state();
        }
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            if key.state == ElementState::Pressed {
                let vk = match key.physical_key {
                    PhysicalKey::Code(KeyCode::KeyT) => 0x54,
                    PhysicalKey::Code(KeyCode::Digit1) => 0x31,
                    PhysicalKey::Code(KeyCode::Digit2) => 0x32,
                    PhysicalKey::Code(KeyCode::Digit3) => 0x33,
                    PhysicalKey::Code(KeyCode::Digit4) => 0x34,
                    PhysicalKey::Code(KeyCode::Digit5) => 0x35,
                    PhysicalKey::Code(KeyCode::Digit6) => 0x36,
                    PhysicalKey::Code(KeyCode::Digit7) => 0x37,
                    PhysicalKey::Code(KeyCode::Digit8) => 0x38,
                    PhysicalKey::Code(KeyCode::Digit9) => 0x39,
                    PhysicalKey::Code(KeyCode::KeyW) => 0x57,
                    PhysicalKey::Code(KeyCode::Tab) => 0x09,
                    PhysicalKey::Code(KeyCode::KeyF) => 0x46,
                    PhysicalKey::Code(KeyCode::KeyL) => 0x4C,
                    PhysicalKey::Code(KeyCode::F11) => 0x7a,
                    PhysicalKey::Code(KeyCode::Escape) if window.fullscreen().is_some() => 0x1b,
                    PhysicalKey::Code(KeyCode::KeyR) => 0x52,
                    PhysicalKey::Code(KeyCode::ArrowLeft) => 0x25,
                    PhysicalKey::Code(KeyCode::ArrowRight) => 0x27,
                    PhysicalKey::Code(KeyCode::Equal | KeyCode::NumpadAdd) => 0xbb,
                    PhysicalKey::Code(KeyCode::Minus | KeyCode::NumpadSubtract) => 0xbd,
                    PhysicalKey::Code(KeyCode::Digit0 | KeyCode::Numpad0) => 0x30,
                    PhysicalKey::Code(KeyCode::F5) => 0x74,
                    _ => 0,
                };
                if let Some(shortcut) = Shortcut::from_key(
                    vk,
                    self.modifiers.control_key(),
                    self.modifiers.shift_key(),
                    self.modifiers.alt_key(),
                ) {
                    if !key.repeat {
                        self.shortcut(shortcut, &window);
                        if matches!(shortcut, Shortcut::Find) {
                            self.show_popup(event_loop, &window);
                        }
                    }
                    return;
                }
            }
        }
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let repaint = renderer.input.on_window_event(&window, &event).repaint;
        match event {
            WindowEvent::CloseRequested => self.close_window(event_loop),
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                // WebView2 bounds belong to the resize event and must not wait for WM_PAINT.
                self.browser.resize_to(&window, size);
                self.schedule_geometry();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.schedule_geometry(),
            WindowEvent::RedrawRequested => self.schedule_main_frame(),
            WindowEvent::Moved(_) => {
                renderer.update_refresh_rate(&window);
                if self.shell.menu.is_some() || self.shell.popup.is_some() {
                    self.schedule_geometry();
                }
            }
            _ if repaint => self.schedule_main_frame(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.track_drag(event_loop);
        let ids: Vec<_> = self.parked.iter().filter_map(|s| s.window.as_ref().map(|w| w.id()))
            .chain(self.window.as_ref().map(|w| w.id())).collect();
        let mut deadline = self.drag.as_ref().map(|_| Instant::now() + Duration::from_millis(8));
        for id in ids {
            self.select_window(id);
            self.tick(event_loop);
            deadline = deadline.into_iter().chain(self.next_frame).chain(self.popup_due)
                .chain(self.prewarm_at).min();
        }
        event_loop.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.browser.finish();
    }
}

mod renderer;
use renderer::Renderer;

fn monitor_frame_seconds(window: &Window) -> f32 {
    let millihertz = window
        .current_monitor()
        .and_then(|monitor| monitor.refresh_rate_millihertz());
    1000. / millihertz.filter(|rate| *rate > 0).unwrap_or(60_000) as f32
}

fn window_theme(theme: storage::Theme) -> Theme {
    match theme {
        storage::Theme::Dark => Theme::Dark,
        storage::Theme::Light => Theme::Light,
    }
}

fn window_hwnd(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _))
}

fn style_window(window: &Window, theme: storage::Theme) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    if let Some(hwnd) = window_hwnd(window) {
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                std::ptr::from_ref(&DWMWCP_ROUND).cast(),
                std::mem::size_of_val(&DWMWCP_ROUND) as u32,
            );
        }
    }
    apply_window_theme(window, theme);
}

fn apply_window_theme(window: &Window, theme: storage::Theme) {
    use windows::Win32::{
        Foundation::BOOL,
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE},
    };
    window.set_theme(Some(window_theme(theme)));
    if let Some(hwnd) = window_hwnd(window) {
        let dark = theme == storage::Theme::Dark;
        let immersive = BOOL::from(dark);
        let border = if dark { 0x00262222_u32 } else { 0x00D2D2D2_u32 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&immersive).cast(),
                std::mem::size_of_val(&immersive) as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                std::ptr::from_ref(&border).cast(),
                std::mem::size_of_val(&border) as u32,
            );
        }
    }
}

fn show_startup_error(message: &str) {
    use windows::{
        core::PCWSTR,
        Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
    };
    let title: Vec<u16> = "Silent".encode_utf16().chain(Some(0)).collect();
    let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        )
    };
}
