use crate::{
    adblock,
    storage::{self, Data, Entry, SearchEngine, Storage, Visit},
};
use std::{
    error::Error,
    time::{Duration, Instant},
};
use url::{Host, Url};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Profile2, ICoreWebView2Settings4, ICoreWebView2_13,
    COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler,
    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    SourceChangedEventHandler,
};
use windows::core::Interface;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::EventLoopProxy,
    window::Window,
};
use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

pub const NEW_TAB: &str = "about:newtab";
pub fn chrome_height(bar: bool) -> f32 {
    if bar {
        102.
    } else {
        74.
    }
}
const SLEEP_AFTER: Duration = Duration::from_secs(4 * 60);

#[derive(Clone, Copy)]
pub enum Shortcut {
    NewTab,
    CloseTab,
    ReopenTab,
    SelectNumber(usize),
    NextTab(bool),
    Address,
    Find,
    Reload,
    Navigate(i8),
    Zoom(i8),
    Fullscreen,
    Escape,
}

impl Shortcut {
    pub fn from_key(key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Self> {
        if alt {
            return match key {
                0x25 => Some(Self::Navigate(-1)),
                0x27 => Some(Self::Navigate(1)),
                _ => None,
            };
        }
        match (key, ctrl) {
            (0x7a, false) => Some(Self::Fullscreen),
            (0x1b, false) => Some(Self::Escape),
            (0x52, true) => Some(Self::Reload),
            (0xbb | 0x6b, true) => Some(Self::Zoom(1)),
            (0xbd | 0x6d, true) => Some(Self::Zoom(-1)),
            (0x30 | 0x60, true) => Some(Self::Zoom(0)),
            (0x54, true) if shift => Some(Self::ReopenTab),
            (0x31..=0x39, true) if !shift => Some(Self::SelectNumber((key - 0x31) as usize)),
            (0x54, true) => Some(Self::NewTab),
            (0x57, true) => Some(Self::CloseTab),
            (0x09, true) => Some(Self::NextTab(shift)),
            (0x46, true) => Some(Self::Find),
            (0x4C, true) => Some(Self::Address),
            (0x74, _) => Some(Self::Reload),
            _ => None,
        }
    }
}

pub enum Event {
    Transfer(winit::window::WindowId, u64, egui::Pos2, f32),
    Favicon(String, Option<egui::ColorImage>),
    PageIcon {
        tab: u64,
        generation: u64,
        page: String,
        bytes: Vec<u8>,
        from_dom: bool,
    },
    Maintenance(bool),
    SuspendFinished(u64, u64, Instant, bool),
    WindowCommand(winit::window::WindowId, crate::WindowCommand),
    StorageError(String),
    PasswordsCleared(winit::window::WindowId, Result<(), String>),
    LoginsImported(winit::window::WindowId, Result<Option<(usize, usize)>, String>),
    Load(u64, u64, bool),
    Video(u64, u64, bool),
    WebKey(u64, u64, Shortcut),
    Download(String, std::path::PathBuf),
    DownloadEnd(String, Option<std::path::PathBuf>, bool),
    Location(u64, u64, String),
    Title(u64, u64, String),
    Popup(u64, u64, String),
    WebMessage(u64, u64, String, WebCommand),

    Bookmarks(winit::window::WindowId, crate::bookmarks::Outcome),
}

pub enum WebCommand {
    Back,
    Forward,

    Zoom(i8),
}

const PREWARM_TAB: u64 = u64::MAX;

pub(crate) struct Live {
    view: WebView,
    generation: u64,
    inactive_since: Option<Instant>,
    suspend_pending: bool,
    visible: bool,
    last_webview_rect: Rect,
}

pub struct Tab {
    pub id: u64,
    pub page: Entry,
    pub is_sleeping: bool,
    pub pinned: bool,
    pub muted: bool,
    pub loading: bool,
    zoom: f64,
    zoom_from: f64,
    zoom_at: Instant,
    history: Vec<String>,
    history_index: usize,
    pending_history: Option<usize>,
    live: Option<Live>,
}

impl Tab {
    pub(crate) fn generation(&self) -> Option<u64> {
        self.live.as_ref().map(|live| live.generation)
    }
    pub(crate) fn reparent(&self, window: &Window) -> Result<(), Box<dyn Error>> {
        if let Some(live) = &self.live {
            let hwnd = crate::window_hwnd(window).ok_or("HWND unavailable")?;
            live.view.reparent(hwnd.0 as isize)?;
        }
        Ok(())
    }
    pub fn zoom_level(&self) -> f64 {
        self.zoom
    }
    fn zoom_value(&self) -> (f64, bool) {
        let t = (self.zoom_at.elapsed().as_secs_f64() / 0.15).min(1.);
        (
            self.zoom + (self.zoom_from - self.zoom) * (1. - t).powi(3),
            t >= 1.,
        )
    }
    fn record(&mut self, url: &str) {
        if self.history[self.history_index] != url {
            self.history.truncate(self.history_index + 1);
            self.history.push(url.to_owned());
            self.history_index += 1;
        }
    }
}

pub struct Browser {
    pub(crate) other_windows: bool,
    empty_page: Tab,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub data: Data,
    pub status: Option<String>,
    ram_mib: std::sync::Arc<std::sync::atomic::AtomicU64>,
    download_folder: Option<std::path::PathBuf>,

    pub suggestions: bool,
    pub download: Option<(String, std::path::PathBuf, Option<bool>)>,

    next_id: u64,
    next_generation: u64,
    storage: Option<Storage>,
    writer: Option<storage::Writer>,
    history_dirty: bool,

    profile: Option<WebContext>,
    pub(crate) spare_view: Option<Live>,
    profile_dir: std::path::PathBuf,
    clearing_view: Option<WebView>,
    events: EventLoopProxy<Event>,
}

impl Browser {
    pub fn new(events: EventLoopProxy<Event>) -> Self {
        let (storage, data, status) = match Storage::open() {
            Ok(storage) => {
                let (data, status) = storage.load();
                (Some(storage), data, status)
            }
            Err(error) => (None, Data::default(), Some(error.to_string())),
        };

        let profile_dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Silent")
            .join("Profile");
        Self {
            other_windows: false,
            empty_page: Self::blank(u64::MAX - 1),
            tabs: vec![Self::blank(0)],
            active: 0,
            data,
            status,

            ram_mib: Default::default(),
            download_folder: dirs::download_dir(),

            suggestions: false,
            download: None,
            next_id: 1,
            next_generation: 1,
            writer: storage
                .clone()
                .map(|storage| storage::Writer::new(storage, events.clone())),
            storage,
            history_dirty: false,

            profile: None,
            spare_view: None,
            profile_dir,
            clearing_view: None,
            events,
        }
    }

    fn blank(id: u64) -> Tab {
        Tab {
            id,
            page: Entry {
                firefox_toolbar: None,
                title: "Новая вкладка".into(),
                url: NEW_TAB.into(),
            },
            is_sleeping: false,
            pinned: false,
            muted: false,
            loading: false,
            zoom: 1.,
            zoom_from: 1.,
            zoom_at: Instant::now(),
            history: vec![NEW_TAB.into()],
            history_index: 0,
            pending_history: None,
            live: None,
        }
    }

    pub fn active_tab(&self) -> &Tab {
        self.tabs.get(self.active).unwrap_or(&self.empty_page)
    }

    pub fn on_new_tab(&self) -> bool {
        self.active_tab().page.url == NEW_TAB
    }

    pub(crate) fn mark_inactive(&mut self) {
        if let Some(live) = self.tabs.get_mut(self.active).and_then(|tab| tab.live.as_mut()) {
            live.inactive_since = Some(Instant::now());
        }
    }

    pub fn restore_session(&mut self, window: &Window) {
        if !self.data.settings.restore_tabs || self.data.session.is_empty() {
            return;
        }
        self.tabs = std::mem::take(&mut self.data.session)
            .into_iter()
            .enumerate()
            .map(|(n, (page, pinned))| {
                let mut tab = Self::blank(n as u64);
                tab.pinned = pinned;
                if is_web_url(&page.url) {
                    tab.record(&page.url);
                    tab.page = page;
                    tab.is_sleeping = true;
                }
                tab
            })
            .collect();
        self.next_id = self.tabs.len() as u64;
        self.active = self.data.session_active.min(self.tabs.len() - 1);
        self.activate(window);
    }
    pub fn move_tab(&mut self, id: u64, dest: usize) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        if dest >= self.tabs.len() || self.tabs[index].pinned != self.tabs[dest].pinned {
            return;
        }
        self.move_tab_to(index, dest);
    }
    fn move_tab_to(&mut self, index: usize, dest: usize) {
        let active = self.active_tab().id;
        let tab = self.tabs.remove(index);
        self.tabs.insert(dest, tab);
        self.active = self.tabs.iter().position(|t| t.id == active).unwrap();
    }
    pub fn open_after(&mut self, id: u64, duplicate: bool, window: &Window) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let page = duplicate.then(|| self.tabs[i].page.clone());
        let dest = (i + 1).max(self.tabs.iter().take_while(|t| t.pinned).count());
        self.add_tab();
        self.move_tab_to(self.active, dest);
        if let Some(page) = page.filter(|p| is_web_url(&p.url)) {
            self.open_url(page.url, window);
        }
    }
    pub fn find(&self, query: &str, back: bool) {
        if let Some(live) = &self.active_tab().live {
            if !query.is_empty() {
                let query = serde_json::to_string(query).unwrap();
                let _ = live.view.evaluate_script(&format!(
                    "window.find({query},false,{back},true,false,false,false);"
                ));
            }
        }
    }
    pub fn tab_command(&mut self, id: u64, command: crate::ui::TabCommand, window: &Window) {
        use crate::ui::TabCommand::*;
        let Some(i) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        match command {
            New => self.open_after(id, false, window),
            Duplicate => self.open_after(id, true, window),
            Reload => {
                if let Some(live) = &self.tabs[i].live {
                    let _ = unsafe {
                        live.view
                            .controller()
                            .CoreWebView2()
                            .and_then(|core| core.Reload())
                    };
                } else if is_web_url(&self.tabs[i].page.url) {
                    let url = self.tabs[i].page.url.clone();
                    self.load_tab(i, url, window);
                }
            }
            Mute => {
                let tab = &mut self.tabs[i];
                let value = !tab.muted;
                if tab
                    .live
                    .as_ref()
                    .is_none_or(|v| set_muted(&v.view, value).is_ok())
                {
                    tab.muted = value;
                }
            }
            Pin => {
                let pinned = self.tabs.iter().take_while(|t| t.pinned).count();
                let tab = &mut self.tabs[i];
                tab.pinned = !tab.pinned;
                let dest = if tab.pinned { pinned } else { pinned - 1 };
                self.move_tab_to(i, dest);
            }
            Sleep => self.suspend_background(false, Some(id)),
            Bookmark => {
                let page = self.tabs[i].page.clone();
                if is_web_url(&page.url) && !self.data.bookmarks.iter().any(|e| e.url == page.url) {
                    self.data.bookmarks.push(page);
                    self.save();
                }
            }
        }
    }
    pub fn add_tab(&mut self) {
        self.mark_inactive();
        self.tabs.push(Self::blank(self.next_id));
        self.next_id += 1;
        self.active = self.tabs.len() - 1;
        self.sync_visibility();
    }

    pub fn close_tab(&mut self, id: u64, window: &Window) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        drop(tab.live);
        self.data.closed_tabs.push(tab.page);
        let excess = self.data.closed_tabs.len().saturating_sub(10);
        self.data.closed_tabs.drain(..excess);
        self.history_dirty = true;
        if self.tabs.is_empty() {
            self.spare_view = None;
            self.active = 0;
            self.status = None;
        } else if index < self.active {
            self.active -= 1;
        } else if index == self.active {
            self.active = self.active.min(self.tabs.len() - 1);
            self.activate(window);
        }
        self.release_idle_profile();
    }

    pub fn reopen_tab(&mut self, window: &Window) {
        if let Some(page) = self.data.closed_tabs.pop() {
            self.history_dirty = true;
            self.add_tab();
            if page.url != NEW_TAB {
                self.tabs[self.active].record(&page.url);
                self.tabs[self.active].page = page;
                self.activate(window);
            }
        }
    }

    pub fn select_number(&mut self, index: usize, window: &Window) {
        if let Some(tab) = self.tabs.get(index) {
            self.select_tab(tab.id, window);
        }
    }

    pub fn select_tab(&mut self, id: u64, window: &Window) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            if index != self.active {
                self.mark_inactive();
                self.active = index;
                self.activate(window);
            }
        }
    }

    pub(crate) fn activate(&mut self, window: &Window) {
        if self.tabs.is_empty() { return; }
        self.status = None;
        if let Some(live) = self.tabs.get_mut(self.active).and_then(|tab| tab.live.as_mut()) {
            if live.suspend_pending || live.inactive_since.is_some() {
                if let Ok(core) = unsafe { live.view.controller().CoreWebView2() }
                    .and_then(|core| core.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3>()) {
                    set_memory_target(&live.view, false);
                    let _ = unsafe { core.Resume() };
                }
            }
            live.suspend_pending = false;
            live.inactive_since = None;
            self.tabs[self.active].is_sleeping = false;
            let tab = &mut self.tabs[self.active];
            let _ = tab.live.as_ref().unwrap().view.zoom(tab.zoom);
            tab.zoom_from = tab.zoom;
            self.resize(window);
        } else if !self.on_new_tab() {
            let url = self.active_tab().page.url.clone();
            self.load_tab(self.active, url, window);
        } else {
            self.tabs[self.active].is_sleeping = false;
        }
        self.sync_visibility();
    }

    pub fn cycle_tab(&mut self, back: bool, window: &Window) {
        let len = self.tabs.len();
        if len == 0 { return; }
        let next = (self.active + if back { len - 1 } else { 1 }) % len;
        self.select_tab(self.tabs[next].id, window);
    }

    pub fn open_text(&mut self, input: &str, window: &Window) {
        let input = input.trim();
        if input.eq_ignore_ascii_case(NEW_TAB) {
            self.home();
        } else if !input.is_empty() {
            self.open_url(resolve_address(input, self.data.settings.search), window);
        }
    }

    pub fn open_background(&mut self, url: String, window: &Window) {
        if !is_web_url(&url) {
            return;
        }
        self.tabs.push(Self::blank(self.next_id));
        self.next_id += 1;
        self.load_tab(self.tabs.len() - 1, url, window);
    }

    pub fn open_url(&mut self, url: String, window: &Window) {
        self.suggestions = false;
        if !is_web_url(&url) {
            self.resize(window);
            return;
        }
        if self.tabs.is_empty() { self.add_tab(); }
        self.tabs[self.active].pending_history = None;
        self.load_tab(self.active, url, window);
    }

    fn load_tab(&mut self, index: usize, url: String, window: &Window) {
        if !is_web_url(&url) {
            return;
        }
        self.status = None;
        let is_background = index != self.active;
        if !is_background {
            self.suggestions = false;
        }
        let height = self.content_top(window);
        if self.tabs[index].live.is_none() {
            let live = if let Some(spare) = self.spare_view.take() {
                Ok(spare)
            } else {
                self.build_empty_view(window, self.tabs[index].id, height)
            };
            match live {
                Ok(mut live) => {
                    live.inactive_since = is_background.then(Instant::now);
                    let tab = &mut self.tabs[index];
                    let _ = live.view.zoom(tab.zoom);
                    if tab.muted {
                        let _ = set_muted(&live.view, true);
                    }
                    tab.live = Some(live);
                }
                Err(error) => {
                    self.status = Some(format!("WebView2: {error}"));
                    return;
                }
            }
        }
        let tab = &mut self.tabs[index];
        let result = tab
            .live
            .as_ref()
            .expect("live view exists")
            .view
            .load_url(&url);
        match result {
            Ok(()) => {
                if tab.page.url != url {
                    tab.page = Entry {
                        firefox_toolbar: None,
                        title: display_host(&url),
                        url,
                    };
                }
                tab.is_sleeping = false;
            }
            Err(error) => {
                self.status = Some(format!("WebView2: {error}"));
            }
        }
        self.resize(window);
    }

    fn build_empty_view(
        &mut self,
        window: &Window,
        id: u64,
        height: f32,
    ) -> Result<Live, Box<dyn Error>> {
        let generation = self.next_generation;
        self.next_generation += 1;
        build_view(
            window,
            self.profile
                .get_or_insert_with(|| WebContext::new(Some(self.profile_dir.clone()))),
            &self.events,
            (id, generation),
            &self.data.settings,
            height,
            self.download_folder.clone(),
        )
    }

    pub fn apply_webview_theme(&mut self) {
        // All controllers use the same profile, including the hidden spare.
        let view = self.tabs.iter().find_map(|tab| tab.live.as_ref().map(|live| &live.view))
            .or_else(|| self.spare_view.as_ref().map(|live| &live.view))
            .or(self.clearing_view.as_ref());
        if let Some(view) = view {
            if let Err(error) = apply_preferred_scheme(view, self.data.settings.theme) {
                self.status = Some(format!("WebView2: {error}"));
            }
        }
    }

    pub fn needs_prewarm(&self) -> bool {
        !self.tabs.is_empty() && self.spare_view.is_none()
    }

    pub fn prewarm(&mut self, window: &Window) {
        if self.needs_prewarm() {
            self.spare_view = self
                .build_empty_view(window, PREWARM_TAB, self.content_top(window))
                .ok()
                .filter(|live| live.view.load_url("about:blank").is_ok());
        }
    }

    pub fn home(&mut self) {
        if self.on_new_tab() {
            return;
        }
        let tab = &mut self.tabs[self.active];
        tab.record(NEW_TAB);
        self.show_home();
    }

    fn show_home(&mut self) {
        self.suggestions = false;
        self.focus_shell();
        let tab = &mut self.tabs[self.active];
        if let Some(live) = tab.live.take() {
            let _ = live.view.set_visible(false);
        }
        tab.pending_history = None;
        tab.page = Self::blank(tab.id).page;
        tab.is_sleeping = false;
        self.status = None;
        self.sync_visibility();
    }

    pub fn navigate(&mut self, direction: i8, window: &Window) {
        if self.tabs.is_empty() { return; }
        let tab = &mut self.tabs[self.active];
        if direction == 0 {
            if let Some(live) = &tab.live {
                let result = unsafe {
                    live.view
                        .controller()
                        .CoreWebView2()
                        .and_then(|view| view.Reload())
                };
                if let Err(error) = result {
                    self.status = Some(error.to_string());
                }
            } else if tab.page.url != NEW_TAB {
                let url = tab.page.url.clone();
                self.load_tab(self.active, url, window);
            }
            return;
        }
        if tab.pending_history.is_some() {
            return;
        }
        let Some(target) = tab.history_index.checked_add_signed(direction as isize) else {
            return;
        };
        let Some(url) = tab.history.get(target).cloned() else {
            return;
        };
        if url == NEW_TAB {
            tab.history_index = target;
            self.show_home();
            return;
        }
        tab.pending_history = Some(target);
        if let Some(live) = &tab.live {
            // Native traversal preserves documents and same-document history when available.
            let moved = unsafe {
                live.view.controller().CoreWebView2().and_then(|view| {
                    let mut available = Default::default();
                    if direction < 0 {
                        view.CanGoBack(&mut available)?;
                        if available.as_bool() {
                            view.GoBack()?;
                        }
                    } else {
                        view.CanGoForward(&mut available)?;
                        if available.as_bool() {
                            view.GoForward()?;
                        }
                    }
                    Ok(available.as_bool())
                })
            };
            if matches!(moved, Ok(true)) {
                return;
            }
        }
        // Reset native history when traversing entries that predate this controller.
        self.tabs[self.active].live = None;
        self.load_tab(self.active, url, window);
        if self.status.is_some() {
            self.tabs[self.active].pending_history = None;
        }
    }

    pub fn content_top(&self, window: &Window) -> f32 {
        if window.fullscreen().is_some() {
            0.
        } else {
            chrome_height(self.data.settings.bookmarks_bar)
                + if self.download.is_some() && !self.on_new_tab() {
                    38.
                } else {
                    0.
                }
        }
    }
    pub fn mark_load(&mut self, id: u64, generation: u64, state: bool) {
        if let Some(i) = self.originating_tab(id, generation) {
            self.tabs[i].loading = state;
        }
    }
    pub fn exit_video(&self) {
        if let Some(live) = &self.active_tab().live {
            let _ = live.view.evaluate_script(
                "if(document.fullscreenElement)document.exitFullscreen().catch(()=>{});",
            );
        }
    }
    pub fn zoom_by(&mut self, step: i8) {
        if self.tabs.is_empty() { return; }
        let tab = &mut self.tabs[self.active];
        if tab.live.is_none() {
            return;
        }
        tab.zoom_from = tab.zoom_value().0;
        tab.zoom = if step == 0 {
            1.
        } else {
            ((tab.zoom * 100.).round() + f64::from(step) * 10.).clamp(25., 300.) / 100.
        };
        tab.zoom_at = Instant::now();
    }
    pub fn advance_zoom(&mut self) -> bool {
        if self.tabs.is_empty() { return false; }
        let tab = &mut self.tabs[self.active];
        if tab.zoom_from == tab.zoom {
            return false;
        }
        let (z, done) = tab.zoom_value();
        if let Some(live) = &tab.live {
            let _ = live.view.zoom(z);
        }
        if done {
            tab.zoom_from = tab.zoom;
        }
        !done
    }
    pub fn resize(&mut self, window: &Window) {
        self.resize_to(window, window.inner_size());
    }

    pub fn resize_to(&mut self, window: &Window, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 || window.is_minimized() == Some(true) {
            return;
        }
        let bounds = physical_content_bounds(size, window.scale_factor(), self.content_top(window));
        for live in self.tabs.iter_mut().filter_map(|tab| tab.live.as_mut())
            .chain(self.spare_view.iter_mut())
        {
            if live.last_webview_rect.position != bounds.position
                || live.last_webview_rect.size != bounds.size
            {
                match live.view.set_bounds(bounds) {
                    Ok(()) => live.last_webview_rect = bounds,
                    Err(error) => self.status = Some(error.to_string()),
                }
            }
        }
        self.sync_visibility();
    }

    pub fn sync_visibility(&mut self) {
        self.release_idle_profile();
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let show = index == self.active && tab.page.url != NEW_TAB && !self.suggestions;
            if let Some(live) = &mut tab.live {
                if live.visible != show {
                    match live.view.set_visible(show) {
                        Ok(()) => live.visible = show,
                        Err(error) => self.status = Some(error.to_string()),
                    }
                }
            }
        }
    }

    pub fn focus_shell(&self) {
        if let Some(live) = &self.active_tab().live {
            let _ = live.view.focus_parent();
        }
    }

    pub fn sleep_background(&mut self, automatic: bool) {
        self.suspend_background(automatic, None);
    }

    fn suspend_background(&mut self, automatic: bool, only: Option<u64>) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_3, ICoreWebView2_8};
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if index == self.active || tab.is_sleeping || only.is_some_and(|id| id != tab.id) { continue; }
            let Some(live) = &mut tab.live else { continue };
            let Some(since) = live.inactive_since else { continue };
            if live.visible || live.suspend_pending || (automatic && since.elapsed() < SLEEP_AFTER) { continue; }
            let Ok(core) = (unsafe { live.view.controller().CoreWebView2() }) else { continue };
            if automatic {
                if let Ok(audio) = core.cast::<ICoreWebView2_8>() {
                    let mut playing = Default::default();
                    if unsafe { audio.IsDocumentPlayingAudio(&mut playing) }.is_err() || playing.as_bool() { continue; }
                }
            }
            let Ok(control) = core.cast::<ICoreWebView2_3>() else { continue };
            let events = self.events.clone();
            let (id, generation) = (tab.id, live.generation);
            let handler = webview2_com::TrySuspendCompletedHandler::create(Box::new(move |result, success| {
                let _ = events.send_event(Event::SuspendFinished(id, generation, since, result.is_ok() && success));
                Ok(())
            }));
            live.suspend_pending = unsafe { control.TrySuspend(&handler) }.is_ok();
        }
    }

    pub fn suspend_finished(&mut self, id: u64, generation: u64, since: Instant, success: bool) {
        let Some(index) = self.originating_tab(id, generation) else { return };
        let tab = &mut self.tabs[index];
        if let Some(live) = &mut tab.live {
            if live.inactive_since == Some(since) && live.suspend_pending {
                live.suspend_pending = false;
                tab.is_sleeping = success;
                if success { set_memory_target(&live.view, true); }
            }
        }
    }
    fn release_idle_profile(&mut self) {
        if !self.other_windows && self.profile.is_some()
            && self.spare_view.is_none()
            && self.clearing_view.is_none()
            && self.tabs.iter().all(|tab| tab.live.is_none())
        {
            self.profile = None;
        }
    }

    pub fn toggle_adblock(&mut self, window: &Window) {
        self.data.settings.adblock = !self.data.settings.adblock;
        self.refresh_adblock(window);
        self.save_settings();
    }
    pub(crate) fn refresh_adblock(&mut self, window: &Window) {
        self.spare_view = None;
        for tab in &mut self.tabs {
            if tab.live.take().is_some() {
                tab.is_sleeping = true;
            }
        }
        self.release_idle_profile();
        self.activate(window);
    }

    pub fn toggle_bookmark(&mut self) {
        let page = self.active_tab().page.clone();
        if !is_web_url(&page.url) {
            return;
        }
        if let Some(index) = self
            .data
            .bookmarks
            .iter()
            .position(|item| item.url == page.url)
        {
            self.data.bookmarks.remove(index);
            self.data.bookmark_icons_only.remove(&page.url);
        } else {
            self.data.bookmarks.push(page);
        }
        self.save();
    }

    pub fn prepare_profile(&self) -> std::io::Result<()> {
        if dirs::data_local_dir().is_none() {
            return Err(std::io::Error::other("LOCALAPPDATA недоступна"));
        }
        let old = self.profile_dir.with_file_name("WebView2");
        if old.is_dir() && !self.profile_dir.exists() {
            std::fs::rename(&old, &self.profile_dir).map_err(|e| {
                std::io::Error::new(
                    e.kind(),
                    format!("Закройте прежнюю версию Silent для переноса профиля: {e}"),
                )
            })?;
        }
        std::fs::create_dir_all(&self.profile_dir)
    }
    pub(crate) fn apply_passwords(&self, enabled: bool) -> Result<(), String> {
            for live in self
                .tabs
                .iter()
                .filter_map(|tab| tab.live.as_ref())
                .chain(self.spare_view.iter())
            {
                apply_password_settings(&live.view, enabled).map_err(|e| e.to_string())?;
            }
        Ok(())
    }
    pub fn toggle_passwords(&mut self) -> Result<(), String> {
        let enabled = !self.data.settings.save_passwords;
        let result = (|| {
            self.apply_passwords(enabled)?;
            self.data.settings.save_passwords = enabled;
            if self.save_settings() {
                Ok(())
            } else {
                Err("Не удалось сохранить настройки.".into())
            }
        })();
        if result.is_err() {
            self.data.settings.save_passwords = !enabled;
            for live in self
                .tabs
                .iter()
                .filter_map(|t| t.live.as_ref())
                .chain(self.spare_view.iter())
            {
                let _ = apply_password_settings(&live.view, !enabled);
            }
        }
        result
    }
    pub fn clear_passwords(&mut self, window: &Window) -> Result<(), Box<dyn Error>> {
        let owner = window.id();
        let view = if let Some(live) = self.tabs.iter().find_map(|t| t.live.as_ref()) {
            &live.view
        } else {
            let profile = self
                .profile
                .get_or_insert_with(|| WebContext::new(Some(self.profile_dir.clone())));
            self.clearing_view = Some(
                WebViewBuilder::with_web_context(profile)
                    .with_additional_browser_args(
                        "--disable-features=msWebOOUI,msPdfOOUI".to_owned(),
                    )
                    .with_visible(false)
                    .with_focused(false)
                    .build_as_child(window)?,
            );
            let view = self.clearing_view.as_ref().unwrap();
            apply_password_settings(view, self.data.settings.save_passwords)?;
            apply_preferred_scheme(view, self.data.settings.theme)?;
            view
        };
        let events = self.events.clone();
        unsafe {
            let core: ICoreWebView2_13 = view.controller().CoreWebView2()?.cast()?;
            let profile: ICoreWebView2Profile2 = core.Profile()?.cast()?;
            profile.ClearBrowsingData(
                COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE,
                &webview2_com::ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
                    let _ = events
                        .send_event(Event::PasswordsCleared(owner, result.map_err(|e| e.to_string())));
                    Ok(())
                })),
            )?;
        }
        Ok(())
    }
    pub fn finish_password_clear(&mut self) {
        self.clearing_view = None;
        self.release_idle_profile();
    }
    pub fn save_settings(&mut self) -> bool {
        self.storage.is_some()
            && self.writer.as_ref().is_some_and(|writer| {
                writer.enqueue(storage::WriteRequest::Settings(self.data.settings.clone()))
            })
    }

    pub fn pick_password_csv(&self, owner: winit::window::WindowId) {
        let events = self.events.clone();
        std::thread::spawn(move || {
            let _ = events.send_event(Event::LoginsImported(owner, crate::vault::import_dialog()));
        });
    }

    pub fn bookmark_job(&self, owner: winit::window::WindowId, job: crate::bookmarks::Job) {
        let events = self.events.clone();
        std::thread::spawn(move || {
            let _ = events.send_event(Event::Bookmarks(owner, job.run()));
        });
    }
    pub fn finish(&mut self) {
        self.data.session = if self.data.settings.restore_tabs {
            self.tabs
                .iter()
                .map(|t| (t.page.clone(), t.pinned))
                .collect()
        } else {
            Vec::new()
        };
        self.data.session_active = self.active;
        self.history_dirty = true;
        if self.data.settings.clear_history_on_exit {
            self.data.history.clear();
            self.data.closed_tabs.clear();
            self.history_dirty = true;
        }
        self.flush_history();
        if let Some(writer) = &mut self.writer {
            writer.finish();
        }
    }

    pub fn save(&mut self) -> bool {
        let queued = self.storage.is_some()
            && self.writer.as_ref().is_some_and(|writer| {
                writer.enqueue(storage::WriteRequest::Data(Box::new(self.data.clone())))
            });
        if queued {
            self.history_dirty = false;
        }
        queued
    }

    pub fn mark_data_dirty(&mut self) {
        self.history_dirty = true;
    }

    pub fn flush_history(&mut self) {
        if self.history_dirty {
            self.save();
        }
    }

    pub fn is_active_view(&self, id: u64, generation: u64) -> bool {
        self.originating_tab(id, generation) == Some(self.active) && !self.on_new_tab()
    }

    pub fn favicon_host(&self, id: u64, generation: u64, page: &str) -> Option<String> {
        let tab = &self.tabs[self.originating_tab(id, generation)?];
        let source = Url::parse(page).ok()?;
        let live = Url::parse(&tab.live.as_ref()?.view.url().ok()?).ok()?;
        if source.origin() != live.origin() {
            return None;
        }
        crate::favicon::icon_host(&source).map(str::to_owned)
    }

    fn originating_tab(&self, id: u64, generation: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| {
            (id == PREWARM_TAB || tab.id == id)
                && tab
                    .live
                    .as_ref()
                    .is_some_and(|live| live.generation == generation)
        })
    }

    pub fn update_location(&mut self, id: u64, generation: u64, url: String) {
        let Some(index) = self.originating_tab(id, generation) else {
            return;
        };
        let tab = &mut self.tabs[index];
        if !is_web_url(&url) {
            return;
        }
        if let Some(target) = tab.pending_history.take() {
            tab.history_index = target;
            tab.history[target] = url.clone();
        } else {
            tab.record(&url);
        }
        if tab.page.url != url {
            tab.page = Entry {
                firefox_toolbar: None,
                title: display_host(&url),
                url,
            };
        }
        let page = tab.page.clone();
        self.sync_visibility();
        if self
            .data
            .history
            .last()
            .is_none_or(|visit| visit.page.url != page.url)
        {
            self.data.history.push(Visit {
                page,
                visited_at: storage::timestamp(),
            });
            if self.data.history.len() > 2000 {
                self.data.history.remove(0);
            }
            self.history_dirty = true;
        }
    }

    pub fn update_title(&mut self, id: u64, generation: u64, title: String) {
        let Some(index) = self.originating_tab(id, generation) else {
            return;
        };
        if title.trim().is_empty() {
            return;
        }
        let page = &mut self.tabs[index].page;
        if page.url == NEW_TAB {
            return;
        }
        page.title = title;
        if let Some(visit) = self
            .data
            .history
            .iter_mut()
            .rev()
            .find(|visit| visit.page.url == page.url)
        {
            if visit.page.title != page.title {
                visit.page.title.clone_from(&page.title);
                self.history_dirty = true;
            }
        }
    }

    pub fn ram_mib(&self) -> u64 {
        self.ram_mib.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn start_memory_sampler(&self) {
        let sample = self.ram_mib.clone();
        let events = self.events.clone();
        std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            loop {
                let changed = crate::memory::private_working_set().is_some_and(|bytes| {
                    let next = bytes / (1024 * 1024);
                    sample.swap(next, Ordering::Relaxed) != next
                });
                if events.send_event(Event::Maintenance(changed)).is_err() {
                    break;
                }
                std::thread::sleep(crate::UPDATE_INTERVAL);
            }
        });
    }
}

fn set_memory_target(view: &WebView, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    if let Ok(core) = unsafe { view.controller().CoreWebView2() }
        .and_then(|core| core.cast::<ICoreWebView2_19>())
    {
        let target = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW }
            else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
        let _ = unsafe { core.SetMemoryUsageTargetLevel(target) };
    }
}

fn set_muted(view: &WebView, muted: bool) -> windows::core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
    unsafe {
        let core: ICoreWebView2_8 = view.controller().CoreWebView2()?.cast()?;
        core.SetIsMuted(muted)
    }
}
fn apply_preferred_scheme(view: &WebView, theme: storage::Theme) -> windows::core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
    };
    let scheme = match theme {
        storage::Theme::Dark => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
        storage::Theme::Light => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
    };
    unsafe {
        let core: ICoreWebView2_13 = view.controller().CoreWebView2()?.cast()?;
        core.Profile()?.SetPreferredColorScheme(scheme)
    }
}

fn apply_password_settings(view: &WebView, enabled: bool) -> windows::core::Result<()> {
    unsafe {
        let settings: ICoreWebView2Settings4 =
            view.controller().CoreWebView2()?.Settings()?.cast()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
        settings.SetIsPasswordAutosaveEnabled(enabled)?;
        settings.SetAreDefaultContextMenusEnabled(true)?;
        settings.SetIsGeneralAutofillEnabled(true)
    }
}
fn build_view(
    window: &Window,
    profile: &mut WebContext,
    events: &EventLoopProxy<Event>,
    (id, generation): (u64, u64),
    settings: &storage::Settings,
    height: f32,
    download_folder: Option<std::path::PathBuf>,
) -> Result<Live, Box<dyn Error>> {
    let titles = events.clone();
    let popups = events.clone();
    let mouse = events.clone();
    let dom_icons = events.clone();
    let loads = events.clone();
    let downloads = events.clone();
    let completed = events.clone();
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce).map_err(|error| std::io::Error::other(error.to_string()))?;
    let prefix = format!("silent:{:032x}:", u128::from_le_bytes(nonce));
    let script = include_str!("keys.js").replace("__PREFIX__", &prefix);
    let mouse_script = include_str!("mouse.js").replace("__PREFIX__", &prefix);
    let icon_prefix = format!("{prefix}favicon:");
    let icon_script = include_str!("favicon.js").replace("__PREFIX__", &icon_prefix);
    let bounds = content_bounds(window, height);
    let mut builder = WebViewBuilder::with_web_context(profile)
        .with_bounds(bounds)
        .with_visible(false)
        .with_focused(false)
        .with_background_color((0, 0, 0, 255))
        .with_browser_accelerator_keys(false)
        .with_additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI".to_string())
        .with_navigation_handler(|url| allowed_navigation(&url))
        .with_initialization_script_for_main_only(&mouse_script, true)
        .with_initialization_script_for_main_only(&script, true)
        .with_initialization_script_for_main_only(&icon_script, true)
        .with_on_page_load_handler(move |state, url| {
            if !is_web_url(&url) {
                return;
            }
            let _ = loads.send_event(Event::Load(
                id,
                generation,
                matches!(state, wry::PageLoadEvent::Started),
            ));
        })
        .with_download_started_handler(move |url, path| {
            let Some(dir) = &download_folder else {
                return false;
            };
            let Some(name) = path.file_name() else {
                return false;
            };
            let name_text = name.to_string_lossy();
            let stem = name_text
                .split('.')
                .next()
                .unwrap_or("")
                .trim_end()
                .to_ascii_uppercase();
            let reserved = matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(
                    stem.get(3..),
                    Some(
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                ));
            if reserved
                || name_text.ends_with(['.', ' '])
                || name_text
                    .chars()
                    .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
            {
                return false;
            }
            let mut target = dir.join(name);
            let stem = target
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let ext = target
                .extension()
                .map(|ext| format!(".{}", ext.to_string_lossy()))
                .unwrap_or_default();
            for n in 1..=10000 {
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                {
                    Ok(_) => {
                        *path = target.clone();
                        let _ = downloads.send_event(Event::Download(url, target));
                        return true;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        target = dir.join(format!("{stem} ({n}){ext}"))
                    }
                    Err(_) => return false,
                }
            }
            false
        })
        .with_download_completed_handler(move |url, path, ok| {
            let _ = completed.send_event(Event::DownloadEnd(url, path, ok));
        })
        .with_ipc_handler(move |request| {
            let page = request.uri().to_string();
            if page.len() > 16 * 1024 || !is_web_url(&page) {
                return;
            }
            let body = request.body();
            if let Some(payload) = body.strip_prefix(&icon_prefix) {
                if let Some(bytes) = crate::favicon::ipc_png(payload) {
                    let _ = dom_icons.send_event(Event::PageIcon {
                        tab: id,
                        generation,
                        page,
                        bytes,
                        from_dom: true,
                    });
                }
                return;
            }
            if let Some(command) = body.strip_prefix(&prefix).and_then(parse_web_command) {
                let _ = mouse.send_event(Event::WebMessage(id, generation, page, command));
            }
        })
        .with_document_title_changed_handler(move |title| {
            let _ = titles.send_event(Event::Title(id, generation, title));
        });
    if settings.adblock {
        builder = builder.with_initialization_script(adblock::SCRIPT);
    }
    let view = builder.build_as_child(window)?;
    apply_password_settings(&view, settings.save_passwords)?;
    apply_preferred_scheme(&view, settings.theme)?;
    let location = events.clone();
    let keys = events.clone();

    // These callbacks send messages to winit. They do not reenter WebView2.
    unsafe {
        let controller = view.controller();
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2Controller2, COREWEBVIEW2_COLOR,
        };
        controller
            .cast::<ICoreWebView2Controller2>()?
            .SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 255,
                R: 0,
                G: 0,
                B: 0,
            })?;
        let core = controller.CoreWebView2()?;
        core.add_NewWindowRequested(
            &webview2_com::NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetHandled(true)?;
                let mut gesture = Default::default();
                args.IsUserInitiated(&mut gesture)?;
                if gesture.as_bool() {
                    let mut uri = windows::core::PWSTR::null();
                    args.Uri(&mut uri)?;
                    let url = webview2_com::CoTaskMemPWSTR::from(uri).to_string();
                    if is_web_url(&url) {
                        let _ = popups.send_event(Event::Popup(id, generation, url));
                    }
                }
                Ok(())
            })),
            &mut Default::default(),
        )?;
        let filter_frame =
            webview2_com::NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut uri = windows::core::PWSTR::null();
                    args.Uri(&mut uri)?;
                    if !allowed_navigation(&webview2_com::CoTaskMemPWSTR::from(uri).to_string()) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            }));
        core.add_FrameNavigationStarting(&filter_frame, &mut Default::default())?;
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_18;
        if let Ok(external) = core.cast::<ICoreWebView2_18>() {
            external.add_LaunchingExternalUriScheme(
                &webview2_com::LaunchingExternalUriSchemeEventHandler::create(Box::new(
                    |_, args| {
                        if let Some(args) = args {
                            args.SetCancel(true)?;
                        }
                        Ok(())
                    },
                )),
                &mut Default::default(),
            )?;
        }
        watch_favicons(&core, id, generation, events.clone());
        let video = events.clone();
        core.add_ContainsFullScreenElementChanged(
            &webview2_com::ContainsFullScreenElementChangedEventHandler::create(Box::new(
                move |core, _| {
                    if let Some(core) = core {
                        let mut value = Default::default();
                        core.ContainsFullScreenElement(&mut value)?;
                        let _ = video.send_event(Event::Video(id, generation, value.as_bool()));
                    }
                    Ok(())
                },
            )),
            &mut Default::default(),
        )?;
        core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    let mut source = windows::core::PWSTR::null();
                    sender.Source(&mut source)?;
                    let source = webview2_com::CoTaskMemPWSTR::from(source);
                    let _ =
                        location.send_event(Event::Location(id, generation, source.to_string()));
                }
                Ok(())
            })),
            &mut Default::default(),
        )?;
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = Default::default();
                    args.KeyEventKind(&mut kind)?;
                    if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || kind == webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                        let mut key = 0;
                        args.VirtualKey(&mut key)?;
                        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                        if let Some(shortcut) = Shortcut::from_key(key,ctrl,shift,GetKeyState(0x12)<0) {
                            let mut key_status = Default::default();
                            args.PhysicalKeyStatus(&mut key_status)?;
                            args.SetHandled(!matches!(shortcut,Shortcut::Escape))?;
                            if !key_status.WasKeyDown.as_bool() {
                                let _ = keys.send_event(Event::WebKey(id,generation,shortcut));
                            }
                        }
                    }
                }
                Ok(())
            })),
            &mut Default::default(),
        )?;
    };
    Ok(Live {
        view,
        generation,
        inactive_since: None,
        suspend_pending: false,
        visible: false,
        last_webview_rect: bounds,
    })
}

fn allowed_navigation(raw: &str) -> bool {
    if is_web_url(raw) {
        return true;
    }
    Url::parse(raw).is_ok_and(|u| {
        u.scheme() == "about"
            && matches!(u.path(), "blank" | "newtab")
            && u.query().is_none()
            && u.fragment().is_none()
    })
}

fn parse_web_command(payload: &str) -> Option<WebCommand> {
    if payload.len() > 8192 {
        return None;
    }
    Some(match payload {
        "mouse:back" => WebCommand::Back,
        "mouse:forward" => WebCommand::Forward,
        "zoom_in" => WebCommand::Zoom(1),
        "zoom_out" => WebCommand::Zoom(-1),
        _ => return None,
    })
}

fn watch_favicons(
    core: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
    tab: u64,
    generation: u64,
    events: EventLoopProxy<Event>,
) {
    use webview2_com::{
        FaviconChangedEventHandler, GetFaviconCompletedHandler,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_15, COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
        },
    };
    let Ok(favicon) = core.cast::<ICoreWebView2_15>() else {
        return;
    };
    unsafe {
        let _ = favicon.add_FaviconChanged(
            &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(sender) = sender else { return Ok(()) };
                let api: ICoreWebView2_15 = sender.cast()?;
                let mut uri = windows::core::PWSTR::null();
                api.FaviconUri(&mut uri)?;
                let uri = webview2_com::CoTaskMemPWSTR::from(uri).to_string();
                if uri.is_empty() {
                    return Ok(());
                }
                let mut source = windows::core::PWSTR::null();
                sender.Source(&mut source)?;
                let page = webview2_com::CoTaskMemPWSTR::from(source).to_string();
                if !is_web_url(&page) {
                    return Ok(());
                }
                let events = events.clone();
                api.GetFavicon(
                    COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                    &GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                        let Some(stream) = stream.filter(|_| result.is_ok()) else {
                            return Ok(());
                        };
                        let mut bytes = Vec::new();
                        let mut chunk = [0_u8; 8192];
                        loop {
                            let mut read = 0;
                            stream
                                .Read(
                                    chunk.as_mut_ptr().cast(),
                                    chunk.len() as u32,
                                    Some(&mut read),
                                )
                                .ok()?;
                            if read == 0 {
                                break;
                            }
                            if bytes.len() + read as usize > crate::favicon::MAX_ICON_BYTES {
                                return Ok(());
                            }
                            let Some(chunk) = chunk.get(..read as usize) else {
                                return Ok(());
                            };
                            bytes.extend_from_slice(chunk);
                        }
                        if !bytes.is_empty() {
                            let _ = events.send_event(Event::PageIcon {
                                tab,
                                generation,
                                page,
                                bytes,
                                from_dom: false,
                            });
                        }
                        Ok(())
                    })),
                )
            })),
            &mut Default::default(),
        );
    }
}

fn content_bounds(window: &Window, height: f32) -> Rect {
    physical_content_bounds(window.inner_size(), window.scale_factor(), height)
}

fn physical_content_bounds(size: PhysicalSize<u32>, scale: f64, height: f32) -> Rect {
    let top = ((f64::from(height) * scale).round() as u32).min(size.height.saturating_sub(1));
    Rect {
        position: PhysicalPosition::new(0, top as i32).into(),
        size: PhysicalSize::new(size.width.max(1), size.height.saturating_sub(top).max(1)).into(),
    }
}
pub(crate) fn is_web_url(input: &str) -> bool {
    input.len() <= 16 * 1024 && Url::parse(input).is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host() && url.username().is_empty() && url.password().is_none())
}

fn display_host(input: &str) -> String {
    Url::parse(input)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| input.to_owned())
}

fn resolve_address(input: &str, engine: SearchEngine) -> String {
    if let Ok(url) = Url::parse(input) {
        if matches!(
            url.scheme(),
            "http" | "https" | "javascript" | "file" | "data"
        ) || input.contains("://")
        {
            return url.into();
        }
    }
    if !input.contains(char::is_whitespace) {
        let candidate = input.strip_prefix("//").unwrap_or(input);
        if let Ok(ip) = candidate.parse::<std::net::Ipv6Addr>() {
            return format!("http://[{ip}]/");
        }
        if let Ok(url) = Url::parse(&format!("https://{candidate}")) {
            if url.username().is_empty() && url.password().is_none() {
                match url.host() {
                    Some(Host::Ipv4(_) | Host::Ipv6(_)) => {
                        // Parse again to preserve an explicit :443 on a local HTTP address.
                        return Url::parse(&format!("http://{candidate}"))
                            .unwrap_or(url)
                            .into();
                    }
                    Some(Host::Domain(host))
                        if host.trim_end_matches('.') == "localhost"
                            || host.ends_with(".localhost") =>
                    {
                        return Url::parse(&format!("http://{candidate}"))
                            .unwrap_or(url)
                            .into();
                    }
                    Some(Host::Domain(host)) if host.trim_end_matches('.').contains('.') => {
                        return url.into();
                    }
                    _ => {}
                }
            }
        }
    }
    engine.search(input)
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use winit::{
        application::ApplicationHandler,
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
        platform::windows::{EventLoopBuilderExtWindows, WindowAttributesExtWindows},
    };

    #[test]
    #[ignore = "requires the Windows desktop, DX11 and WebView2 Runtime"]
    fn transfer_keeps_controller_and_empty_window_usable() {
        struct Smoke(crate::App);
        impl ApplicationHandler<Event> for Smoke {
            fn resumed(&mut self, events: &ActiveEventLoop) {
                let app = &mut self.0;
                let (home, renderer) = app.make_window(events, None).unwrap();
                app.primary = Some(home.id());
                app.window = Some(home.clone());
                app.renderer = Some(renderer);
                app.browser.close_tab(0, &home);
                assert!(app.browser.tabs.is_empty() && app.browser.on_new_tab());
                app.browser.navigate(-1, &home);
                app.browser.zoom_by(1);
                assert!(!app.browser.advance_zoom());
                app.redraw_main(&home, events);
                app.browser.add_tab();
                app.browser.add_tab();
                let id = app.browser.active_tab().id;
                let top = app.browser.content_top(&home);
                let view = app.browser.build_empty_view(&home, id, top).unwrap();
                let original = view.view.controller();
                app.browser.tabs[1].live = Some(view);
                app.transfer(events, &home, id, egui::pos2(240., 150.)).unwrap();
                let second = app.window.clone().unwrap();
                assert_ne!(home.id(), second.id());
                assert_eq!(app.browser.active_tab().live.as_ref().unwrap().view.controller(), original);
                let origin = home.inner_position().unwrap();
                let dpi = second.scale_factor() as f32;
                app.drag = Some(crate::WindowDrag {
                    window: second.id(), tab: id, anchor_x: 125., last_position: None,
                });
                let x = origin.x + 20;
                let y = origin.y + 8;
                app.track_drag_at(events, x, y, true);
                assert!(app.drag.is_some());
                assert!(app.parked.iter().any(|w| w.shell.dock_marker.is_some()));
                let moved = second.outer_position().unwrap();
                assert!((moved.x - (x - (125. * dpi).round() as i32)).abs() <= 1);
                app.track_drag_at(events, x, y, false);
                assert!(app.drag.is_none());
                assert_eq!(app.window.as_ref().unwrap().id(), home.id());
                assert!(app.parked.is_empty());
                assert_eq!(app.browser.tabs.len(), 2);
                assert_eq!(app.browser.active_tab().live.as_ref().unwrap().view.controller(), original);
                events.exit();
            }
            fn window_event(&mut self, _: &ActiveEventLoop, _: winit::window::WindowId, _: winit::event::WindowEvent) {}
        }
        let events = EventLoop::<Event>::with_user_event().with_any_thread(true).build().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut browser = Browser::new(events.create_proxy());
        browser.data = Default::default();
        browser.storage = None;
        browser.writer = None;
        browser.profile_dir = dir.path().to_owned();
        let mut smoke = Smoke(crate::App::new(browser, events.create_proxy()));
        events.run_app(&mut smoke).unwrap();
    }

    // This fixture renders the release screenshots with public sample bookmarks.
    #[test]
    #[ignore = "requires an interactive desktop for release screenshots"]
    fn release_gallery() {
        use std::sync::Arc;
        let events = EventLoop::<Event>::with_user_event().with_any_thread(true).build().unwrap();
        let mut browser = Browser::new(events.create_proxy());
        browser.storage = None;
        browser.data = Default::default();
        let mut shell = crate::Shell::default();
        let theme = if std::env::var("SILENT_GALLERY_THEME").as_deref() == Ok("Light") {
            storage::Theme::Light
        } else { storage::Theme::Dark };
        browser.data.settings.theme = theme;
        for (name, url) in [("Rust", "https://www.rust-lang.org/"), ("GitHub", "https://github.com/"), ("MDN", "https://developer.mozilla.org/")] {
            let entry = Entry { title: name.into(), url: url.into(), firefox_toolbar: Some(true) };
            browser.data.bookmarks.push(entry.clone());
            if name != "MDN" {
                browser.tabs.last_mut().unwrap().page = entry;
                browser.add_tab();
            }
        }
        let window = Arc::new(#[allow(deprecated)] events.create_window(Window::default_attributes()
            .with_title("Silent release gallery").with_decorations(false)
            .with_inner_size(winit::dpi::LogicalSize::new(900., 520.))).unwrap());
        let mut renderer = crate::Renderer::new(window.clone(), theme).unwrap();
        window.focus_window();
        for _ in 0..200 {
            renderer.draw(&window, |ctx| shell.draw(ctx, &browser, &mut Vec::new(), false));
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    #[test]
    fn navigation_and_bridge_accept_only_expected_inputs() {
        for url in [
            "https://example.org/",
            "HTTP://localhost:8080/",
            "about:newtab",
            "about:blank",
        ] {
            assert!(allowed_navigation(url), "{url}");
        }
        for url in [
            "FiLe:///C:/Windows",
            "javascript:void(0)",
            "data:text/html,example",
            "vbscript:msgbox",
            "edge://settings",
            "mailto:test@example.org",
            "about:config",
        ] {
            assert!(!allowed_navigation(url), "{url}");
        }
        assert!(parse_web_command("mouse:middle:file:///C:/Windows").is_none());
        assert!(parse_web_command("unknown").is_none());
        assert!(parse_web_command("[122,false,false,false]").is_none());
        assert!(!is_web_url("https://user:secret@example.org/"));
        assert!(matches!(
            parse_web_command("mouse:back"),
            Some(WebCommand::Back)
        ));
    }

    #[test]
    fn physical_webview_bounds_fit_dpi_and_short_client_area() {
        for (scale, top) in [(1., 102), (1.25, 128), (1.5, 153), (2., 204)] {
            let size = PhysicalSize::new(1600, 900);
            let bounds = physical_content_bounds(size, scale, 102.);
            assert_eq!(bounds.position, PhysicalPosition::new(0, top).into());
            assert_eq!(bounds.size, PhysicalSize::new(1600, 900 - top as u32).into());
            let full = physical_content_bounds(size, scale, 0.);
            assert_eq!(full.position, PhysicalPosition::new(0, 0).into());
            assert_eq!(full.size, size.into());
        }
        let bounds = physical_content_bounds(PhysicalSize::new(32, 20), 2., 102.);
        assert_eq!(bounds.position, PhysicalPosition::new(0, 19).into());
        assert_eq!(bounds.size, PhysicalSize::new(32, 1).into());
    }

    #[test]
    #[ignore = "requires a visible Windows desktop, WebView2 and a GPU"]
    fn window_modes_keep_renderer_and_webviews_in_sync() {
        use crate::{App, Renderer, WindowCommand};
        use std::sync::Arc;

        struct Smoke {
            app: App,
            mode: usize,
            deadline: Instant,
            page: String,
            restored_size: Option<PhysicalSize<u32>>,
            wait_for_paint: Instant,
            maximize_cycles: usize,
            fullscreen_from_maximized: bool,
        }

        fn chrome_is_visible(window: &Window) -> bool {
            use windows::Win32::{
                Foundation::HWND,
                Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
                UI::WindowsAndMessaging::WindowFromPoint,
            };
            let Some(hwnd) = crate::window_hwnd(window) else { return false };
            let position = window.inner_position().unwrap();
            let inset = (18.0 * window.scale_factor()).round() as i32;
            let point = windows::Win32::Foundation::POINT {
                x: position.x + inset,
                y: position.y + inset,
            };
            if unsafe { WindowFromPoint(point) } != hwnd {
                return false;
            }
            let desktop = HWND::default();
            // Sample only the small area occupied by Silent's white window logo.
            unsafe {
                let dc = GetDC(desktop);
                if dc.is_invalid() {
                    return false;
                }
                let pixel = GetPixel(dc, point.x, point.y);
                let _ = ReleaseDC(desktop, dc);
                matches!(pixel.0, 0x00eeeeee..=0x00ffffff)
            }
        }

        impl ApplicationHandler<Event> for Smoke {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                let window = Arc::new(event_loop.create_window(
                    Window::default_attributes()
                        .with_title("Silent · проверка окна")
                        .with_decorations(false)
                        .with_undecorated_shadow(true)
                        .with_inner_size(winit::dpi::LogicalSize::new(800., 440.)),
                ).unwrap());
                let theme = self.app.browser.data.settings.theme;
                self.app.renderer = Some(Renderer::new(window.clone(), theme).unwrap());
                window.set_outer_position(PhysicalPosition::new(180, 160));
                window.focus_window();
                self.app.browser.prewarm(&window);
                assert!(self.app.browser.spare_view.is_some());
                self.app.window = Some(window);
                self.app.schedule_main_frame();
            }

            fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
                self.app.user_event(event_loop, event);
            }

            fn window_event(&mut self, event_loop: &ActiveEventLoop, id: winit::window::WindowId, event: winit::event::WindowEvent) {
                // Simulate an owner HWND whose WM_PAINT is delayed while WebView2 is visible.
                if !matches!(event, winit::event::WindowEvent::RedrawRequested) {
                    self.app.window_event(event_loop, id, event);
                }
            }

            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                self.app.about_to_wait(event_loop);
                let Some(window) = self.app.window.clone() else { return };
                let size = window.inner_size();
                let config = &self.app.renderer.as_ref().unwrap().config;
                let expected = content_bounds(&window, self.app.browser.content_top(&window));
                let actual = self.app.browser.active_tab().live.as_ref().map(|live| live.view.bounds().unwrap());
                let spare = self.app.browser.spare_view.as_ref().unwrap().view.bounds().unwrap();
                let ready = (config.width, config.height) == (size.width, size.height)
                    && actual.into_iter().chain([spare]).all(|bounds| {
                        let scale = window.scale_factor();
                        bounds.position.to_physical::<i32>(scale) == expected.position.to_physical(scale)
                            && bounds.size.to_physical::<u32>(scale) == expected.size.to_physical(scale)
                    });
                if Instant::now() >= self.deadline {
                    eprintln!(
                        "Transition {}: window={size:?}, maximized={}, buffer={:?}, chrome_visible={}",
                        self.mode, window.is_maximized(), (config.width, config.height), chrome_is_visible(&window)
                    );
                    event_loop.exit();
                    return;
                }
                match self.mode {
                    0 if ready && chrome_is_visible(&window) => {
                        self.restored_size = Some(size);
                        println!("Start page painted at {size:?}, DPI scale {}", window.scale_factor());
                        self.app.handle_action(crate::ui::Action::Maximize, &window, event_loop);
                        self.wait_for_paint = Instant::now() + Duration::from_millis(300);
                    }
                    1 if ready && window.is_maximized() && Some(size) != self.restored_size
                        && Instant::now() >= self.wait_for_paint && chrome_is_visible(&window) =>
                    {
                        println!("Maximized start page painted at {size:?}");
                        self.app.handle_action(crate::ui::Action::Maximize, &window, event_loop);
                    }
                    2 if ready && !window.is_maximized() && chrome_is_visible(&window) => {
                        self.maximize_cycles += 1;
                        if self.maximize_cycles < 5 {
                            self.mode = 0;
                            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now()));
                            return;
                        }
                        self.app.browser.open_url(self.page.clone(), &window);
                        self.app.browser.prewarm(&window);
                        self.app.shortcut(Shortcut::Fullscreen, &window);
                    }
                    3 if ready && window.fullscreen().is_some() => {
                        let monitor = window.current_monitor().unwrap();
                        assert_eq!(window.inner_position().unwrap(), monitor.position());
                        assert_eq!(size, monitor.size());
                        self.app.shortcut(Shortcut::Fullscreen, &window);
                    }
                    4 if ready && window.fullscreen().is_none() && !self.fullscreen_from_maximized => {
                        assert_eq!(Some(size), self.restored_size);
                        window.set_maximized(true);
                        self.fullscreen_from_maximized = true;
                        self.mode = 3;
                        self.app.shortcut(Shortcut::Fullscreen, &window);
                        return;
                    }
                    4 if ready && window.fullscreen().is_none() && window.is_maximized() =>
                        self.app.request_window_command(WindowCommand::Minimize),
                    5 if window.is_minimized() == Some(true) => window.set_minimized(false),
                    6 if ready && window.is_minimized() == Some(false) => {
                        self.app.browser.add_tab();
                        self.app.browser.tabs[0].live.as_mut().unwrap().inactive_since =
                            Some(Instant::now() - SLEEP_AFTER);
                        self.app.browser.sleep_background(true);
                    }
                    7 if self.app.browser.tabs[0].is_sleeping => {
                        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
                        let tab = &self.app.browser.tabs[0];
                        let core: ICoreWebView2_3 = unsafe {
                            tab.live.as_ref().unwrap().view.controller().CoreWebView2().unwrap().cast().unwrap()
                        };
                        let mut suspended = Default::default();
                        unsafe { core.IsSuspended(&mut suspended).unwrap() };
                        assert!(suspended.as_bool());
                        self.app.browser.select_tab(tab.id, &window);
                        unsafe { core.IsSuspended(&mut suspended).unwrap() };
                        assert!(!suspended.as_bool());
                        event_loop.exit();
                    }
                    _ => {
                        event_loop.set_control_flow(ControlFlow::WaitUntil(
                            Instant::now() + Duration::from_millis(25),
                        ));
                        return;
                    }
                }
                self.mode += 1;
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(25),
                ));
            }
        }

        let events = EventLoop::<Event>::with_user_event().with_any_thread(true).build().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let mut browser = Browser::new(events.create_proxy());
        browser.storage = None;
        browser.data = Default::default();
        browser.profile_dir = profile.path().join("Profile");
        let mut smoke = Smoke {
            app: App {
                drag: None, parked: vec![], primary: None,
                events: events.create_proxy(),
                fullscreen_restore: None,
                geometry_dirty: false,
                browser,
                shell: Default::default(),
                renderer: None,
                window: None,
                modifiers: Default::default(),
                next_frame: None,
                prewarm_at: None,
                popup_window: None,
                popup_anchor: None,
                popup_due: None,
                popup_icons: Default::default(),
            },
            mode: 0,
            deadline: Instant::now() + Duration::from_secs(12),
            restored_size: None,
            wait_for_paint: Instant::now(),
            maximize_cycles: 0,
            fullscreen_from_maximized: false,
            page: format!("http://127.0.0.1:{}/a", std::env::var("SILENT_NAV_PORT").unwrap()),
        };
        events.run_app(&mut smoke).unwrap();
        assert_eq!(smoke.mode, 8);
        assert_eq!(smoke.maximize_cycles, 5);
    }

    #[test]
    #[ignore = "requires Windows WebView2 and a local HTTP fixture"]
    fn history_preserves_home_and_background_tabs() {
        let port = std::env::var("SILENT_NAV_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let first = format!("http://127.0.0.1:{port}/a");
        let second = format!("http://127.0.0.1:{port}/b");
        let event_loop = EventLoop::<Event>::with_user_event()
            .with_any_thread(true)
            .build()
            .unwrap();
        let mut browser = Browser::new(event_loop.create_proxy());
        browser.storage = None;
        let downloads = tempfile::tempdir().unwrap();
        browser.download_folder = Some(downloads.path().to_owned());
        browser.profile_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".local")
            .join(format!("nav-test-{}", std::process::id()));

        struct Test {
            browser: Browser,
            window: Option<Window>,
            first: String,
            second: String,
            step: u8,
            deadline: Instant,
            settled: Instant,
            saw_start: bool,
            saw_finish: bool,
            downloaded: bool,
            cleared: bool,
        }
        impl ApplicationHandler<Event> for Test {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                let window = event_loop
                    .create_window(Window::default_attributes().with_visible(false))
                    .unwrap();
                self.browser.data.settings.theme = storage::Theme::Dark;
                self.browser.prewarm(&window);
                let spare = self
                    .browser
                    .spare_view
                    .as_ref()
                    .expect("hidden WebView2 reserve");
                assert!(!spare.visible);
                let warmed_generation = spare.generation;
                let profile = unsafe {
                    let core: ICoreWebView2_13 = spare.view.controller().CoreWebView2().unwrap().cast().unwrap();
                    core.Profile().unwrap()
                };
                use webview2_com::Microsoft::Web::WebView2::Win32::{
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
                };
                let mut scheme = Default::default();
                unsafe { profile.PreferredColorScheme(&mut scheme).unwrap() };
                assert_eq!(scheme, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK);
                self.browser.open_url(self.first.clone(), &window);
                self.browser.data.settings.theme = storage::Theme::Light;
                self.browser.apply_webview_theme();
                unsafe { profile.PreferredColorScheme(&mut scheme).unwrap() };
                assert_eq!(scheme, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT);
                assert_eq!(
                    self.browser.active_tab().live.as_ref().unwrap().generation,
                    warmed_generation
                );
                assert!(self.browser.spare_view.is_none());
                for bar in [false, true] {
                    self.browser.data.settings.bookmarks_bar = bar;
                    self.browser.resize(&window);
                    let actual = self
                        .browser
                        .active_tab()
                        .live
                        .as_ref()
                        .unwrap()
                        .view
                        .bounds()
                        .unwrap();
                    let expected = content_bounds(&window, chrome_height(bar));
                    assert_eq!(
                        actual.position.to_physical::<i32>(window.scale_factor()),
                        expected.position.to_physical::<i32>(window.scale_factor())
                    );
                    assert_eq!(
                        actual.size.to_physical::<u32>(window.scale_factor()),
                        expected.size.to_physical::<u32>(window.scale_factor())
                    );
                }
                self.window = Some(window);
            }

            fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
                match event {
                    Event::Location(id, g, url) => {
                        self.browser.update_location(id, g, url);
                        self.settled = Instant::now() + Duration::from_millis(200);
                    }
                    Event::PasswordsCleared(_, result) => {
                        result.unwrap();
                        self.browser.finish_password_clear();
                        self.cleared = true;
                    }
                    Event::Load(_, _, true) => self.saw_start = true,
                    Event::Load(_, _, false) => self.saw_finish = true,
                    Event::DownloadEnd(_, Some(path), true) => {
                        assert!(path.starts_with(self.browser.download_folder.as_ref().unwrap()));
                        assert_eq!(std::fs::read(path).unwrap(), b"Silent integration");
                        self.downloaded = true;
                    }
                    _ => {}
                }
            }

            fn window_event(
                &mut self,
                _: &ActiveEventLoop,
                _: winit::window::WindowId,
                _: winit::event::WindowEvent,
            ) {
            }

            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                let now = Instant::now();
                assert!(
                    now < self.deadline,
                    "navigation stopped at step {}: {:?}",
                    self.step,
                    self.browser.status
                );
                event_loop
                    .set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(40)));
                let Some(window) = self.window.as_ref() else {
                    return;
                };
                if now < self.settled {
                    return;
                }
                let tab = self.browser.active_tab();
                let current = tab.history[tab.history_index].as_str();
                match self.step {
                    0 if current == self.first => {
                        self.browser.open_url(self.second.clone(), window)
                    }
                    1 if current == self.second => self.browser.navigate(-1, window),
                    2 if current == self.first => self.browser.navigate(-1, window),
                    3 if current == NEW_TAB && self.browser.on_new_tab() => {
                        self.browser.navigate(1, window)
                    }
                    4 if current == self.first => self.browser.navigate(1, window),
                    5 if current == self.second => {
                        self.browser.open_background(self.first.clone(), window)
                    }
                    6 if current == self.second
                        && self.browser.tabs[1].history.last() == Some(&self.first) =>
                    {
                        assert_eq!(self.browser.active, 0);
                        assert!(self.saw_start && self.saw_finish);
                        let bounds = content_bounds(window, self.browser.content_top(window));
                        for tab in &self.browser.tabs {
                            let live = tab.live.as_ref().unwrap();
                            assert_eq!(live.last_webview_rect.position, bounds.position);
                            assert_eq!(live.last_webview_rect.size, bounds.size);
                        }
                        let mib = crate::memory::private_working_set().unwrap() / (1024 * 1024);
                        assert!(mib >= 20, "unexpected WebView2 process memory: {mib} MiB");
                        println!("Silent test process and its WebView2: {mib} MiB private commit");
                        self.browser.zoom_by(1);
                    }
                    7 => {
                        self.browser.advance_zoom();
                        let view = &self.browser.active_tab().live.as_ref().unwrap().view;
                        let mut factor = 0.;
                        unsafe {
                            view.controller().ZoomFactor(&mut factor).unwrap();
                        }
                        assert!((factor - 1.1).abs() < 0.001);
                        view.evaluate_script("const a=document.createElement('a');a.href=URL.createObjectURL(new Blob(['Silent integration']));a.download='silent-fixture.txt';a.click();").unwrap();
                    }
                    8 if self.downloaded => {
                        window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
                        self.browser.resize(window);
                        let actual = self
                            .browser
                            .active_tab()
                            .live
                            .as_ref()
                            .unwrap()
                            .view
                            .bounds()
                            .unwrap()
                            .position
                            .to_physical::<i32>(window.scale_factor());
                        assert_eq!(actual.y, 0);
                        window.set_fullscreen(None);
                        self.browser.resize(window);
                        let view = &self.browser.active_tab().live.as_ref().unwrap().view;
                        unsafe {
                            let settings: ICoreWebView2Settings4 = view
                                .controller()
                                .CoreWebView2()
                                .unwrap()
                                .Settings()
                                .unwrap()
                                .cast()
                                .unwrap();
                            for enabled in [true, false, true] {
                                apply_password_settings(view, enabled).unwrap();
                                let mut saved = Default::default();
                                let mut autofill = Default::default();
                                settings.IsPasswordAutosaveEnabled(&mut saved).unwrap();
                                settings.IsGeneralAutofillEnabled(&mut autofill).unwrap();
                                assert_eq!(saved.as_bool(), enabled);
                                assert!(autofill.as_bool());
                                let mut menus = Default::default();
                                settings.AreDefaultContextMenusEnabled(&mut menus).unwrap();
                                assert!(menus.as_bool());
                            }
                        }
                        self.browser.clear_passwords(window).unwrap();
                    }
                    9 if self.cleared => {
                        event_loop.exit();
                    }
                    _ => return,
                }
                self.step += 1;
                self.settled = now + Duration::from_millis(200);
            }
        }
        let now = Instant::now();
        let mut test = Test {
            browser,
            window: None,
            first,
            second,
            step: 0,
            deadline: now + Duration::from_secs(18),
            settled: now,
            saw_start: false,
            saw_finish: false,
            downloaded: false,
            cleared: false,
        };
        event_loop.run_app(&mut test).unwrap();
        assert_eq!(test.step, 10);
    }
}
