use crate::{
    browser::{chrome_height, Browser, NEW_TAB},
    storage::{Entry, SearchEngine, Theme},
};
use egui::{
    pos2, vec2, Align, Align2, Button, Color32, FontId, Id, Layout, Painter, Rect, RichText, Sense,
    Stroke, TextEdit, Ui, UiBuilder,
};

const FOCUS: Color32 = Color32::from_rgb(82, 82, 91);
const BORDER: Color32 = Color32::from_rgb(31, 31, 36);
const MUTED: Color32 = Color32::from_rgb(142, 142, 147);
const TAB_HEIGHT: f32 = 36.0;
const SURFACE: Color32 = Color32::from_rgb(17, 17, 21);
const HOVER: Color32 = Color32::from_rgb(24, 24, 31);
const LINE: f32 = 26.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Bookmarks,
    History,
    Settings,
    Passwords,
    Overflow,
}

#[derive(Clone, Copy)]
pub enum TabCommand {
    New,
    Reload,
    Mute,
    Pin,
    Sleep,
    Duplicate,
    Bookmark,
}
#[derive(Clone)]
pub enum Popup {
    Tab(u64),
    Bookmark(Option<String>),
    Edit(Option<String>),
    Find,
}
pub enum Action {
    BookmarkIconsOnly(String),
    RefreshBookmarkIcon(String),
    ResetZoom,
    Popup(Popup, Option<egui::Pos2>),
    TabCommand(u64, TabCommand),
    MoveTab(u64, usize),
    Detach(u64, egui::Pos2, f32),
    MoveBookmark(String, String),
    EditBookmark(Option<String>, String, String),
    RestoreTabs,
    Reopen,
    Find(String, bool),

    Suggest(bool),
    HideDownload,
    RevealDownload,
    AddTab,
    CloseTab(u64),
    SelectTab(u64),
    Address(String),
    Open(String),
    OpenBackground(String),
    Navigate(i8),
    Home,
    Sleep,
    Minimize,
    Maximize,
    CloseWindow,
    Drag,
    Bookmark,
    FinishClose(u64),
    RemoveBookmark(String),
    RemoveVisit(usize),
    AdBlock,
    PasswordToggle,
    ClearPasswords,
    PasswordManager,
    SaveLogin(crate::vault::Draft),
    ImportLogins,
    RemoveLogin(i64),
    RevealLogin(i64),
    CopyLogin(i64),
    SetMenu(Option<Menu>),
    SearchEngine(SearchEngine),
    Theme(Theme),
    BookmarkSource(crate::bookmarks::Source),
    AutoSync(crate::bookmarks::Source),
    BookmarksBar,

    Sync,
    Import,
    Export,
    ClearHistory(bool),
}

fn ease_out_cubic(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}
struct TabTransition {
    start: std::time::Instant,
    from: f32,
    closing: bool,
}
impl TabTransition {
    fn sample(&self, now: std::time::Instant) -> (f32, f32) {
        let duration = if self.closing { 0.140 } else { 0.170 };
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / duration).min(1.);
        let target = if self.closing { 0. } else { 1. };
        (self.from + (target - self.from) * ease_out_cubic(t), t)
    }
    fn width(&self, now: std::time::Instant) -> f32 {
        self.sample(now).0
    }
}
#[derive(Default)]
pub struct Shell {
    address: String,
    shown_address: Option<(u64, String)>,
    search: String,
    tab_transitions: std::collections::HashMap<u64, TabTransition>,
    pub menu: Option<Menu>,
    pub popup: Option<Popup>,
    pub edit_title: String,
    pub edit_url: String,
    pub edit_error: Option<String>,
    find_query: String,
    pub(crate) dock_marker: Option<usize>,
    pub(crate) tab_rects: Vec<Rect>,
    drag_tab: Option<(u64, f32)>,
    drag_bookmark: Option<(String, f32)>,
    bar_scroll: f32,
    overflow_start: usize,
    pub icons: crate::favicon::Favicons,
    pub next_address_focus: bool,
    pub sources: Option<Vec<crate::bookmarks::Source>>,
    pub synced: Option<(crate::bookmarks::Source, usize)>,
    pub feedback: Option<String>,
    pub password_status: Option<String>,
    pub clear_pending: bool,
    confirm_clear: bool,
    pub logins: Vec<crate::vault::Login>,
    pub visible_login: Option<(i64, String)>,
    pub copied_login: Option<i64>,
    pub vault_message: Option<String>,
    pub vault_importing: bool,
    pub adding_login: bool,
    vault_search: String,
    login_site: String,
    login_username: String,
    login_password: String,
    pub busy: bool,
    filters: [String; 2],
    shown_active: Option<u64>,
    suggestion_index: Option<usize>,
    last_query: String,
}

impl Shell {
    pub fn hide_password(&mut self) {
        self.visible_login = None;
    }

    pub fn leave_passwords(&mut self) {
        self.hide_password();
        self.copied_login = None;
        self.logins.clear();
        self.vault_search.clear();
        self.reset_login_form();
        self.confirm_clear = false;
    }

    pub fn reset_login_form(&mut self) {
        self.adding_login = false;
        self.login_site.clear();
        self.login_username.clear();
        self.login_password.clear();
    }

    pub fn cancel_drags(&mut self) {
        self.drag_tab = None;
        self.drag_bookmark = None;
    }
    pub fn forget_tab(&mut self, id: u64) {
        self.tab_transitions.remove(&id);
    }
    pub fn begin_close(&mut self, id: u64) {
        let now = std::time::Instant::now();
        let transition = self.tab_transitions.entry(id).or_insert(TabTransition {
            start: now,
            from: 1.,
            closing: false,
        });
        if !transition.closing {
            *transition = TabTransition {
                start: now,
                from: transition.width(now),
                closing: true,
            };
        }
    }
    pub fn install_style(ctx: &egui::Context, theme: Theme) {
        let dark = theme == Theme::Dark;
        let egui_theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
        let mut style = (*ctx.style_of(egui_theme)).clone();
        let color = |color| chrome_color(dark, color);
        style.visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        style.visuals.panel_fill = color(Color32::BLACK);
        style.visuals.window_fill = style.visuals.panel_fill;
        style.visuals.extreme_bg_color = style.visuals.panel_fill;
        let foreground = color(Color32::WHITE);
        style.visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
            foreground.r(), foreground.g(), foreground.b(), 45,
        );
        style.visuals.selection.stroke = Stroke::new(1.2_f32, foreground);
        style.visuals.text_cursor.stroke = style.visuals.selection.stroke;
        style.visuals.hyperlink_color = color(Color32::LIGHT_GRAY);
        style.visuals.warn_fg_color = color(Color32::LIGHT_GRAY);
        style.visuals.error_fg_color = foreground;
        style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, color(FOCUS));
        style.visuals.widgets.inactive.bg_fill = color(SURFACE);
        style.visuals.widgets.hovered.bg_fill = color(HOVER);
        style.visuals.widgets.hovered.weak_bg_fill = color(HOVER);
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, color(BORDER));
        style.visuals.window_rounding = 14.0.into();
        style.spacing.item_spacing = vec2(6.0, 5.0);
        ctx.set_style_of(egui_theme, style);
        ctx.set_theme(egui_theme);
    }

    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        browser: &Browser,
        actions: &mut Vec<Action>,
        fullscreen: bool,
    ) {
        ctx.data_mut(|d| d.insert_temp(Id::new("moving"), false));
        if !ctx.input(|i| i.pointer.primary_down() || i.pointer.primary_released()) {
            self.cancel_drags();
        }

        let active = browser.active_tab();
        let current = (active.id, active.page.url.clone());
        if self.shown_address.as_ref() != Some(&current)
            && (self
                .shown_address
                .as_ref()
                .is_none_or(|prior| prior.0 != active.id)
                || !ctx.memory(|memory| memory.has_focus(address_id())))
        {
            self.address = if current.1 == NEW_TAB {
                String::new()
            } else {
                current.1.clone()
            };
            self.shown_address = Some(current);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                let screen = ui.max_rect();
                let top = Rect::from_min_size(
                    screen.min,
                    vec2(
                        screen.width(),
                        chrome_height(browser.data.settings.bookmarks_bar),
                    ),
                );
                let body = Rect::from_min_max(pos2(screen.left(), top.bottom()), screen.max);
                if fullscreen {
                    if browser.on_new_tab() {
                        self.start_page(ui, screen, browser, actions);
                    }
                    return;
                }
                draw_silent_logo(
                    ui.painter(),
                    top.min + vec2(18.0, 18.0),
                    6.8,
                    chrome(ui, Color32::WHITE),
                );
                self.tab_strip(ui, top, browser, actions);
                self.navigation(ui, top, browser, actions);
                if browser.data.settings.bookmarks_bar {
                    self.bookmark_bar(ui, top, browser, actions);
                }
                ui.painter().hline(
                    top.x_range(),
                    top.bottom() - 0.5,
                    Stroke::new(1.0_f32, chrome(ui, Color32::from_rgb(20, 20, 24))),
                );

                let loading = browser.active_tab().loading
                    && !browser.on_new_tab()
                    && !browser.active_tab().is_sleeping;
                let alpha = motion(ctx, Id::new("loading-line"), loading, true);
                if loading || alpha > 0.001 {
                    let t = ctx.input(|i| (i.time / 1.15).fract()) as f32;
                    let w = top.width() * 0.28;
                    let left = top.left() + (top.width() + w) * t - w;
                    ui.painter().with_clip_rect(top).rect_filled(
                        Rect::from_min_size(pos2(left, top.bottom() - 1.5), vec2(w, 1.5)),
                        0.,
                        chrome(ui, Color32::from_gray(212)).gamma_multiply(alpha),
                    );
                    if loading {
                        ctx.request_repaint();
                    }
                }
                if browser.on_new_tab() {
                    self.start_page(ui, body, browser, actions);
                }
                if let Some((_, path, status)) = &browser.download {
                    let right = body.right() - if browser.on_new_tab() { 126. } else { 12. };
                    let r = Rect::from_min_size(
                        pos2(
                            right - 250.,
                            body.top() + if browser.on_new_tab() { 12. } else { 5. },
                        ),
                        vec2(250., 26.),
                    );
                    ui.painter()
                        .rect(r, 14., chrome(ui, SURFACE), Stroke::new(1.0_f32, chrome(ui, BORDER)));
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let name = if name.chars().count() > 20 {
                        format!("{}…", name.chars().take(19).collect::<String>())
                    } else {
                        name.into_owned()
                    };
                    let caption = format!(
                        "{} · {}",
                        name,
                        match status {
                            None => "Загрузка…",
                            Some(true) => "Готово",
                            Some(false) => "Ошибка",
                        }
                    );
                    let c = r.left_center() + vec2(14., 0.);
                    let pen = Stroke::new(1.4_f32, chrome(ui, MUTED));
                    ui.painter()
                        .line_segment([c - vec2(0., 6.), c + vec2(0., 4.)], pen);
                    ui.painter().add(egui::Shape::line(
                        vec![c + vec2(-4., 0.), c + vec2(0., 4.), c + vec2(4., 0.)],
                        pen,
                    ));
                    let clickable = Rect::from_min_max(r.min, pos2(r.right() - 24., r.bottom()));
                    ui.painter().with_clip_rect(clickable).text(
                        c + vec2(10., 0.),
                        Align2::LEFT_CENTER,
                        caption,
                        FontId::proportional(11.5),
                        chrome(ui, Color32::WHITE),
                    );
                    if ui
                        .interact(clickable, Id::new("download"), Sense::click())
                        .clicked()
                        && *status == Some(true)
                    {
                        actions.push(Action::RevealDownload);
                    }
                    if control(
                        ui,
                        pos2(r.right() - 25., r.top()),
                        24.,
                        "×",
                        "Скрыть загрузку",
                        false,
                        false,
                    )
                    .clicked()
                    {
                        actions.push(Action::HideDownload);
                    }
                }
            });
        if self.drag_tab.is_some()
            || self.drag_bookmark.is_some()
            || ctx.data(|d| d.get_temp::<bool>(Id::new("moving")).unwrap_or(false))
        {
            ctx.request_repaint();
        }
    }

    fn tab_strip(&mut self, ui: &mut Ui, top: Rect, browser: &Browser, actions: &mut Vec<Action>) {
        let y = top.top() + 5.0;
        let mut right = top.right() - 4.0;
        for (label, hint, width, action) in [
            ("×", "Закрыть окно", 32.0, Action::CloseWindow),
            ("□", "Развернуть / восстановить", 32.0, Action::Maximize),
            ("_", "Свернуть окно", 32.0, Action::Minimize),
        ] {
            let selected = false;
            if control(
                ui,
                pos2(right - width, y),
                width,
                label,
                hint,
                selected,
                false,
            )
            .clicked()
            {
                actions.push(action);
            }
            right -= width + 4.0;
        }
        ui.painter().text(
            pos2(top.left() + 33.0, top.top() + 18.0),
            Align2::LEFT_CENTER,
            "Silent",
            FontId::proportional(14.0),
            chrome(ui, Color32::WHITE),
        );
        let left = top.left() + 88.0;
        let available = (right - left - 76.0).max(42.0);
        let now = std::time::Instant::now();

        let mut total = 0.;
        for tab in &browser.tabs {
            let transition = self.tab_transitions.entry(tab.id).or_insert(TabTransition {
                start: now,
                from: if self.shown_active.is_none() { 1. } else { 0. },
                closing: false,
            });
            let (fraction, t) = transition.sample(now);
            total += if tab.pinned { 0. } else { fraction };
            if transition.closing && t >= 1. {
                actions.push(Action::FinishClose(tab.id));
            } else if t < 1. && (transition.closing || transition.from < 1.) {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new("moving"), true));
            }
        }
        let pinned: f32 = browser
            .tabs
            .iter()
            .filter(|t| t.pinned)
            .map(|t| 38. * self.tab_transitions[&t.id].width(now))
            .sum();
        let target = ((available - pinned) / total.max(1.) - 4.).clamp(84., 160.);
        let extent = total * (target + 4.) + pinned;
        let displayed = available.min(extent).max(1.);
        self.tab_rects.clear();
        let mut pin_boundary = left + pinned;
        let tab_area = Rect::from_min_size(pos2(left, y - 4.), vec2(displayed, 34.));
        let active = browser.active_tab().id;
        let switched = self.shown_active != Some(active);
        self.shown_active = Some(active);
        ui.scope_builder(UiBuilder::new().max_rect(tab_area), |ui| {
            ui.set_clip_rect(tab_area.intersect(ui.clip_rect()));
            if ui.rect_contains_pointer(tab_area) && available + 0.5 < extent {
                ui.input_mut(|i| {
                    i.smooth_scroll_delta.x += i.smooth_scroll_delta.y;
                    i.smooth_scroll_delta.y = 0.;
                });
            }
            egui::ScrollArea::horizontal()
                .id_salt("tabs")
                .drag_to_scroll(false)
                .max_width(displayed)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.;
                        for (index, tab) in browser.tabs.iter().enumerate() {
                            let selected = tab.id == active;
                            let fraction = self.tab_transitions[&tab.id].width(now);
                            let width = if tab.pinned { 34. } else { target } * fraction;
                            let (slot, _) = ui.allocate_exact_size(
                                vec2(width + TAB_GAP * fraction, 34.),
                                Sense::hover(),
                            );
                            let height = if tab.pinned { 34. } else { LINE };
                            let slot = Rect::from_min_size(
                                slot.min + vec2(0., (34. - height) / 2.),
                                vec2(width, height),
                            );
                            if index == 0 {
                                pin_boundary = slot.left() + pinned;
                            }
                            self.tab_rects.push(slot);
                            let axis = slot.left();
                            let hit = ui.interact(
                                slot,
                                Id::new(("tab-hit", tab.id)),
                                Sense::click_and_drag(),
                            );
                            let pointer = ui.input(|i| i.pointer.interact_pos());
                            if hit.is_pointer_button_down_on()
                                && ui.input(|i| i.pointer.primary_down())
                                && ui.input(|i| i.pointer.press_origin().zip(pointer).is_some_and(|(a,b)| a.distance(b) > 4.))
                                && self.drag_tab.is_none()
                            {
                                let grab = pointer
                                    .map_or(width / 2., |p| p.x - drag_distance(ui) - axis)
                                    .clamp(0., width);
                                self.drag_tab = Some((tab.id, grab));
                            }
                            let dragged_x = self
                                .drag_tab
                                .filter(|(id, _)| *id == tab.id)
                                .and_then(|(_, grab)| pointer.map(|p| p.x - grab))
                                .map(|x| {
                                    let (left, right) =
                                        tab_drag_limits(tab_area, pin_boundary, tab.pinned);
                                    clamp_drag(x, width, left, right)
                                });
                            let x = ui.ctx().animate_value_with_time(
                                Id::new(("tab-slot", tab.id)),
                                dragged_x.unwrap_or(axis),
                                if self.drag_tab.is_some() || self.dock_marker.is_some() { 0. } else { 0.15 },
                            );
                            let row = slot.translate(vec2(dragged_x.unwrap_or(x) - axis, 0.));
                            if hit.secondary_clicked() {
                                actions.push(Action::Popup(Popup::Tab(tab.id), pointer));
                            }
                            let hovered = ui.rect_contains_pointer(row);
                            let ui = &mut ui.new_child(UiBuilder::new().max_rect(row).layer_id(
                                if self.drag_tab.is_some_and(|(id, _)| id == tab.id) {
                                    egui::LayerId::new(
                                        egui::Order::Foreground,
                                        Id::new("dragged-tab"),
                                    )
                                } else {
                                    ui.layer_id()
                                },
                            ));
                            let is_hovered = hovered;
                            let hover =
                                motion(ui.ctx(), Id::new(("tab-hover", tab.id)), is_hovered, false);
                            let active_t =
                                motion(ui.ctx(), Id::new(("tab-active", tab.id)), selected, true);
                            let (idle, over, active, edge) = if ui.visuals().dark_mode {
                                (Color32::from_gray(11), HOVER, Color32::from_rgb(36,36,42), Color32::from_gray(62))
                            } else {
                                (Color32::from_gray(244), Color32::from_gray(232), Color32::WHITE, Color32::from_gray(172))
                            };
                            ui.painter().rect(row, 8., mix(mix(idle, over, hover), active, active_t),
                                Stroke::new(1.0_f32, edge.gamma_multiply(active_t * fraction)));
                            if dragged_x.is_some() {
                                ui.painter().rect_stroke(row.shrink(0.5), 8., Stroke::new(1.2_f32, edge));
                            }
                            if width < 18. {
                                continue;
                            }
                            let reveal = ui.ctx().animate_bool_with_time(
                                Id::new(("tab_close", tab.id)),
                                is_hovered,
                                0.12,
                            );
                            let symbol = pos2(
                                if tab.pinned {
                                    row.center().x
                                } else {
                                    row.left() + 13.
                                },
                                row.center().y,
                            );
                            if tab.page.url == NEW_TAB {
                                draw_silent_logo(
                                    ui.painter(),
                                    symbol,
                                    6.,
                                    chrome(ui, Color32::WHITE).gamma_multiply(fraction),
                                );
                            } else {
                                site_icon(&mut self.icons, ui, symbol, &tab.page);
                            }
                            let title_right = row.right() - 5. - 22. * reveal;
                            let show_mute =
                                tab.muted && (tab.pinned || title_right - row.left() >= 36.);
                            if !tab.pinned && width > 35. {
                                let mute_space = if show_mute { 17. } else { 0. };
                                let tab_body = Rect::from_min_max(
                                    row.min + vec2(24., 0.),
                                    pos2(
                                        (title_right - mute_space).max(row.left() + 25.),
                                        row.bottom(),
                                    ),
                                );
                                let label = if tab.is_sleeping {
                                    format!("· {}", tab.page.title)
                                } else {
                                    tab.page.title.clone()
                                };
                                let opacity = if tab.is_sleeping { 0.55 } else { 1.0 };
                                let text_color = chrome(ui, Color32::WHITE).gamma_multiply(fraction * opacity);
                                let mut job = egui::text::LayoutJob::simple_singleline(
                                    label,
                                    FontId::proportional(12.),
                                    text_color,
                                );
                                job.wrap =
                                    egui::text::TextWrapping::truncate_at_width(tab_body.width());
                                let galley = ui.fonts(|f| f.layout_job(job));
                                ui.painter().galley(
                                    pos2(tab_body.left(), row.center().y - galley.size().y / 2.),
                                    galley,
                                    text_color,
                                );
                            }
                            if show_mute {
                                let center = if tab.pinned {
                                    pos2(row.left() + 7., row.bottom() - 7.)
                                } else {
                                    pos2(title_right - 7., row.center().y)
                                };
                                if tab.pinned {
                                    ui.painter().circle_filled(center, 7., chrome(ui, SURFACE));
                                }
                                draw_muted_speaker(
                                    ui.painter(),
                                    center,
                                    chrome(ui, Color32::WHITE).gamma_multiply(fraction),
                                );
                            }
                            let action = tab_action(ui, row, tab.id, reveal, &hit, true);
                            if let Some(action) = action {
                                actions.push(action);
                            }
                            let button = hit.on_hover_text(&tab.page.url);
                            if selected
                                && (switched
                                    || (!self.tab_transitions[&tab.id].closing && fraction < 1.))
                            {
                                button.scroll_to_me(Some(Align::Center));
                            }
                        }
                    });
                });
        });
        let mut marker = self.dock_marker;
        if let Some((id, grab)) = self.drag_tab {
            if let Some((index, tab)) = browser.tabs.iter().enumerate().find(|(_, t)| t.id == id) {
                if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
                    if pointer.y < tab_area.top() - 32. || pointer.y > tab_area.bottom() + 32.
                        || pointer.x < top.left() - 32. || pointer.x > top.right() + 32. {
                        if ui.input(|i| i.pointer.primary_down()) {
                            self.drag_tab = None;
                            actions.push(Action::Detach(id, pointer, left + grab));
                        }
                    } else {
                        let pinned_count = browser.tabs.iter().take_while(|tab| tab.pinned).count();
                        let insert = tab_insert_index(&self.tab_rects, pointer.x, pinned_count, tab.pinned);
                        marker = Some(insert);
                        let dest = insert - usize::from(insert > index);
                        if dest != index {
                            actions.push(Action::MoveTab(id, dest));
                        }
                    }
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.drag_tab = None;
            }
        }
        if let Some(index) = marker {
            let x = tab_insert_x(&self.tab_rects, index, tab_area.left());
            let rect = Rect::from_center_size(
                pos2(x, tab_area.center().y), vec2(2., LINE - 8.),
            );
            ui.painter().with_clip_rect(tab_area.expand2(vec2(3., 0.)))
                .rect_filled(rect, 1., chrome(ui, Color32::WHITE));
        }
        let plus = tab_area.right() + 3.0;
        if control(
            ui,
            pos2(plus, y),
            28.0,
            "+",
            "Новая вкладка (Ctrl+T)",
            false,
            false,
        )
        .clicked()
        {
            actions.push(Action::AddTab);
        }
        let drag = Rect::from_min_max(
            pos2(plus + 30.0, top.top()),
            pos2(right, top.top() + TAB_HEIGHT),
        );
        if drag.is_positive() {
            let response = ui.interact(drag, Id::new("drag-strip"), Sense::click_and_drag());
            if response.double_clicked_by(egui::PointerButton::Primary) {
                actions.push(Action::Maximize);
            } else if response.drag_started_by(egui::PointerButton::Primary)
                && ui.input(|i| i.pointer.press_origin().is_some_and(|pos| drag.contains(pos)))
            {
                actions.push(Action::Drag);
            }
        }
    }

    fn navigation(&mut self, ui: &mut Ui, top: Rect, browser: &Browser, actions: &mut Vec<Action>) {
        let y = top.top() + TAB_HEIGHT + 4.0;
        let mut x = top.left() + 6.0;
        for (label, hint, width, action) in [
            ("Назад", "Назад", 28.0, Action::Navigate(-1)),
            ("Вперёд", "Вперёд", 28.0, Action::Navigate(1)),
            ("Обновить", "Обновить (F5)", 28.0, Action::Navigate(0)),
            ("Домой", "Домой", 28.0, Action::Home),
        ] {
            if control(ui, pos2(x, y), width, label, hint, false, true).clicked() {
                actions.push(action);
            }
            x += width + 5.0;
        }

        let mut right = top.right() - 6.0;
        let address_frame =
            Rect::from_min_max(pos2(x, y - 3.0), pos2(right - 74.0, y + LINE + 3.0));
        ui.painter()
            .rect_filled(address_frame, 16.0, chrome(ui, Color32::from_rgb(10, 10, 12)));
        let bookmarked = browser
            .data
            .bookmarks
            .iter()
            .any(|entry| entry.url == browser.active_tab().page.url);
        for (label, hint, width, action, selected) in [
            (
                "⋯",
                "Меню и настройки",
                36.0,
                Action::SetMenu(if self.menu.is_some() {
                    None
                } else {
                    Some(Menu::Bookmarks)
                }),
                self.menu.is_some(),
            ),
            (
                "Усыпить фоновые",
                "Усыпить фоновые вкладки",
                28.0,
                Action::Sleep,
                false,
            ),
            ("★", "В закладки", 34.0, Action::Bookmark, bookmarked),
        ] {
            if control(
                ui,
                pos2(right - width, y),
                width,
                label,
                hint,
                selected,
                true,
            )
            .clicked()
            {
                actions.push(action);
            }
            right -= width + 5.0;
        }
        let zoom = browser.active_tab().zoom_level();
        if (zoom - 1.).abs() > 0.0001 {
            let badge = Rect::from_min_size(pos2(right - 50., y + 3.), vec2(48., 20.));
            let response = ui
                .interact(badge, Id::new("page-zoom"), Sense::click())
                .on_hover_text("Сбросить масштаб");
            let hover = motion(ui.ctx(), response.id, response.hovered(), false);
            ui.painter().rect_filled(
                badge,
                8.,
                mix(chrome(ui, Color32::from_rgb(24, 24, 31)), chrome(ui, Color32::from_gray(45)), hover),
            );
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                format!("{:.0}%", zoom * 100.),
                FontId::proportional(11.5),
                chrome(ui, Color32::from_rgb(161, 161, 170)),
            );
            if response.clicked() {
                actions.push(Action::ResetZoom);
            }
            right -= 54.;
        }
        let bar = Rect::from_min_max(pos2(x, y), pos2(right, y + LINE));
        let hint = format!(
            "Поиск в {} или введите адрес",
            browser.data.settings.search.label()
        );
        let change_focus = std::mem::take(&mut self.next_address_focus);
        let ctx = ui.ctx().clone();
        let focused_before = ctx.memory(|m| m.has_focus(address_id()));
        let direction = if focused_before && browser.suggestions {
            ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    1
                } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    -1
                } else {
                    0
                }
            })
        } else {
            0
        };
        let submit = text_box(
            ui,
            bar,
            address_id(),
            &mut self.address,
            &hint,
            change_focus,
        );
        let focused = ctx.memory(|m| m.has_focus(address_id()));
        if self.last_query != self.address || change_focus {
            self.suggestion_index = None;
            self.last_query = self.address.clone();
        }
        let candidates = if (focused || browser.suggestions || submit) && self.menu.is_none() {
            suggestions(&browser.data, &self.address)
        } else {
            Vec::new()
        };
        let count = candidates.len();
        let popup = Rect::from_min_size(
            pos2(bar.left(), address_frame.bottom() + 3.),
            vec2(address_frame.width(), count as f32 * 38. + 12.),
        );
        let inside = ctx.input(|i| i.pointer.interact_pos().is_some_and(|p| popup.contains(p)));
        let mut show = count > 0 && (focused || (browser.suggestions && inside)) && !submit;
        if direction != 0 && count > 0 && !submit {
            self.suggestion_index = Some(match self.suggestion_index {
                None if direction < 0 => count - 1,
                None => 0,
                Some(n) => (n as isize + direction).rem_euclid(count as isize) as usize,
            });
        }
        if submit {
            if let Some(e) = self.suggestion_index.and_then(|i| candidates.get(i)) {
                actions.push(Action::Open(e.url.clone()));
            } else {
                actions.push(Action::Address(self.address.clone()));
            }
        }
        if show && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            show = false;
            ctx.memory_mut(|m| m.surrender_focus(address_id()));
        }
        if show {
            egui::Area::new(Id::new("suggestions"))
                .order(egui::Order::Foreground)
                .fixed_pos(popup.min)
                .show(&ctx, |ui| {
                    egui::Frame::none()
                        .fill(chrome(ui, Color32::from_rgb(11, 11, 14)))
                        .stroke(Stroke::new(1.0_f32, chrome(ui, BORDER)))
                        .inner_margin(5.)
                        .rounding(12.)
                        .show(ui, |ui| {
                            ui.set_width(popup.width() - 12.);
                            ui.spacing_mut().item_spacing.y = 0.;
                            for (index, e) in candidates.iter().enumerate() {
                                let (r, hit) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 38.),
                                    Sense::click(),
                                );
                                if hit.hovered() || self.suggestion_index == Some(index) {
                                    ui.painter().rect_filled(r, 7., chrome(ui, HOVER));
                                }
                                site_icon(
                                    &mut self.icons,
                                    ui,
                                    pos2(r.left() + 14., r.center().y),
                                    e,
                                );
                                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                                for (y, text, size, color) in [
                                    (10., &e.title, 13., chrome(ui, Color32::from_gray(228))),
                                    (27., &e.url, 11.5, chrome(ui, DIM)),
                                ] {
                                    p.text(
                                        pos2(r.left() + 29., r.top() + y),
                                        Align2::LEFT_CENTER,
                                        text,
                                        FontId::proportional(size),
                                        color,
                                    );
                                }
                                if hit.clicked() {
                                    actions.push(Action::Open(e.url.clone()));
                                    show = false;
                                    ctx.memory_mut(|m| m.surrender_focus(address_id()));
                                }
                            }
                        });
                });
        }
        if browser.suggestions != show {
            actions.push(Action::Suggest(show));
        }
        let focus = motion(&ctx, Id::new("address-focus"), focused, false);
        if focused
            && ctx.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Text(_) | egui::Event::Paste(_)))
            })
        {
            ctx.request_repaint();
        }
        ui.painter().rect_stroke(
            address_frame,
            16.0,
            Stroke::new(1.0_f32, mix(chrome(ui, BORDER), chrome(ui, FOCUS), focus)),
        );
    }

    fn start_page(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        browser: &Browser,
        actions: &mut Vec<Action>,
    ) {
        let y = body.top() + 12.0;
        let right = body.right() - 16.0;
        let memory = Rect::from_min_size(pos2(right - 102.0, y), vec2(102.0, LINE));
        let ram = browser.ram_mib();
        let memory_text = if ram == 0 { "RAM: …".into() } else { format!("RAM: {ram} MB") };
        let memory_button = Button::new(
            RichText::new(memory_text)
                .monospace()
                .size(12.0),
        )
        .rounding(14.0)
        .fill(chrome(ui, SURFACE))
        .stroke(Stroke::new(1.0_f32, chrome(ui, BORDER)));
        ui.put(memory, memory_button.sense(Sense::hover()))
            .on_hover_text("Физическая память Silent и его процессов WebView2 (Private Working Set)");
        let center = pos2(body.center().x, body.top() + body.height() * 0.435);
        let width = (body.width() - 60.0).clamp(240.0, 560.0);
        let search_rect =
            Rect::from_center_size(pos2(center.x, center.y + 53.0), vec2(width, 32.0));
        let key = Id::new("start-logo-ssaa");
        let cached = ui.ctx().data(|data| data.get_temp::<egui::TextureHandle>(key));
        let logo = cached.unwrap_or_else(|| {
            let texture = start_logo(ui.ctx());
            ui.ctx().data_mut(|data| data.insert_temp(key, texture.clone()));
            texture
        });
        ui.painter().image(logo.id(), Rect::from_center_size(
            pos2(center.x, search_rect.top() - 80.), vec2(68., 68.)),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), chrome(ui, Color32::WHITE));
        ui.painter().text(
            pos2(center.x, search_rect.top() - 26.0),
            Align2::CENTER_CENTER,
            "Silent",
            FontId::proportional(25.0),
            chrome(ui, Color32::WHITE),
        );
        let hint = format!("Поиск в {}", browser.data.settings.search.label());
        if text_box(
            ui,
            search_rect,
            Id::new("start-search"),
            &mut self.search,
            &hint,
            false,
        ) {
            let query = std::mem::take(&mut self.search);
            if !query.trim().is_empty() {
                actions.push(Action::Address(query));
            }
        }
    }

    fn bookmark_bar(
        &mut self,
        ui: &mut Ui,
        top: Rect,
        browser: &Browser,
        actions: &mut Vec<Action>,
    ) {
        let items: Vec<_> = browser
            .data
            .bookmarks
            .iter()
            .filter(|e| e.firefox_toolbar != Some(false))
            .map(|e| {
                let title = if browser.data.bookmark_icons_only.contains(&e.url) {
                    String::new()
                } else if e.title.chars().count() > 18 {
                    format!("{}…", e.title.chars().take(17).collect::<String>())
                } else {
                    e.title.clone()
                };
                let label =
                    ui.painter()
                        .layout_no_wrap(title, FontId::proportional(12.), chrome(ui, Color32::WHITE));
                (e, label)
            })
            .collect();
        let y = top.bottom() - 25.;
        let left = top.left() + 8.;
        let right = top.right() - 12.;
        let width: f32 = items.iter().map(|(_, g)| g.size().x + 35.).sum();
        let overflow = width > right - left;
        let bar = Rect::from_min_max(
            pos2(left, y),
            pos2(right - if overflow { 30. } else { 0. }, y + 22.),
        );
        let scroll_limit = (width - bar.width()).max(0.);
        if ui.rect_contains_pointer(bar) {
            self.bar_scroll -= ui.input_mut(|i| {
                let delta = i.smooth_scroll_delta.x + i.smooth_scroll_delta.y;
                i.smooth_scroll_delta = egui::Vec2::ZERO;
                delta
            });
        }
        self.bar_scroll = self.bar_scroll.clamp(0., scroll_limit);
        let mut x = left - self.bar_scroll;
        let mut occupied = false;
        let mut slots = Vec::new();
        self.overflow_start = items.len();
        ui.scope(|ui| {
            ui.set_clip_rect(bar.intersect(ui.clip_rect()));
            for (index, (e, label)) in items.iter().enumerate() {
                let rect = Rect::from_min_size(pos2(x, y), vec2(label.size().x + 31., 22.));
                x += rect.width() + 4.;
                slots.push((index, false, rect.center().x));
                if rect.right() > bar.right() && self.overflow_start == items.len() {
                    self.overflow_start = index;
                }
                let id = Id::new(("bar", &e.url));
                let hit = ui.interact(rect, id, Sense::click_and_drag());
                let pointer = ui.input(|i| i.pointer.interact_pos());
                occupied |= ui.rect_contains_pointer(rect);
                if hit.is_pointer_button_down_on()
                    && ui.input(|i| i.pointer.primary_down())
                    && drag_distance(ui).abs() > 4.
                    && self.drag_bookmark.is_none()
                {
                    self.drag_bookmark = Some((
                        e.url.clone(),
                        pointer.map_or(0., |p| p.x - drag_distance(ui) - rect.left()),
                    ));
                }
                let mut display_x =
                    ui.ctx()
                        .animate_value_with_time(id.with("x"), rect.left(), 0.15);
                if let Some((_, grab)) =
                    self.drag_bookmark.as_ref().filter(|(url, _)| url == &e.url)
                {
                    if let Some(p) = pointer {
                        display_x = clamp_drag(p.x - grab, rect.width(), bar.left(), bar.right());
                        ui.ctx()
                            .animate_value_with_time(id.with("x"), display_x, 0.);
                    }
                }
                let r = rect.translate(vec2(display_x - rect.left(), 0.));
                let ui = &mut ui.new_child(
                    UiBuilder::new().max_rect(r).layer_id(
                        if self
                            .drag_bookmark
                            .as_ref()
                            .is_some_and(|(url, _)| url == &e.url)
                        {
                            egui::LayerId::new(egui::Order::Foreground, Id::new("dragged-bookmark"))
                        } else {
                            ui.layer_id()
                        },
                    ),
                );
                if r.intersects(bar) {
                    let h = motion(ui.ctx(), hit.id, hit.hovered() || hit.dragged(), false);
                    ui.painter()
                        .rect_filled(r, 6., mix(chrome(ui, Color32::BLACK), chrome(ui, HOVER), h));
                    site_icon(&mut self.icons, ui, pos2(r.left() + 12., r.center().y), e);
                    ui.painter().galley(
                        pos2(r.left() + 24., r.center().y - label.size().y / 2.),
                        label.clone(),
                        chrome(ui, Color32::WHITE),
                    );
                }
                if hit.secondary_clicked() {
                    actions.push(Action::Popup(Popup::Bookmark(Some(e.url.clone())), pointer));
                } else if hit.middle_clicked() {
                    actions.push(Action::OpenBackground(e.url.clone()));
                } else if hit.clicked() {
                    actions.push(Action::Open(e.url.clone()));
                }
            }
        });
        if let Some((url, grab)) = &self.drag_bookmark {
            if let Some(index) = items.iter().position(|(e, _)| e.url == *url) {
                if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                    let width = items[index].1.size().x + 31.;
                    let center = (p.x - grab + width / 2.).clamp(bar.left(), bar.right());
                    if let Some(dest) = drag_destination(&slots, index, false, center) {
                        let half_width = (items[dest].1.size().x + 35.) * 0.5;
                        let marker = slots[dest].2
                            + if dest > index {
                                half_width
                            } else {
                                -half_width
                            };
                        draw_insertion(ui, bar, Id::new("bookmark-insertion"), marker);
                        actions.push(Action::MoveBookmark(url.clone(), items[dest].0.url.clone()));
                    }
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.drag_bookmark = None;
            }
        }
        if !occupied {
            let empty = ui.interact(bar, Id::new("empty-bookmarks"), Sense::click());
            if empty.secondary_clicked() {
                actions.push(Action::Popup(
                    Popup::Bookmark(None),
                    empty.interact_pointer_pos(),
                ));
            }
        }
        if overflow {
            let rect = Rect::from_min_size(pos2(right - 26., y), vec2(26., 22.));
            let hit = ui.interact(rect, Id::new("overflow"), Sense::click());
            ui.painter()
                .rect_filled(rect, 6., if hit.hovered() { chrome(ui, HOVER) } else { chrome(ui, Color32::BLACK) });
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "»",
                FontId::proportional(17.),
                chrome(ui, MUTED),
            );
            if hit.clicked() {
                actions.push(Action::SetMenu(Some(Menu::Overflow)));
            }
        }
    }
    pub fn draw_popup(
        &mut self,
        ctx: &egui::Context,
        browser: &Browser,
        actions: &mut Vec<Action>,
    ) {
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if escape {
            actions.push(Action::SetMenu(None));
            return;
        }
        if let Some(menu) = self.menu {
            self.overlay(ctx, ctx.screen_rect(), menu, browser, actions, 1.);
            return;
        }
        let Some(popup) = self.popup.clone() else {
            return;
        };
        let dark = ctx.style().visuals.dark_mode;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(chrome_color(dark, SURFACE))
                    .stroke(Stroke::new(1.0_f32, chrome_color(dark, BORDER)))
                    .inner_margin(8.),
            )
            .show(ctx, |ui| {
                let line = |ui: &mut Ui, label: &str, enabled: bool| {
                    ui.add_enabled(
                        enabled,
                        Button::new(label)
                            .frame(false)
                            .min_size(vec2(ui.available_width(), 24.))
                            .rounding(6.),
                    )
                    .clicked()
                };
                match popup {
                    Popup::Tab(id) => {
                        let Some(tab) = browser.tabs.iter().find(|t| t.id == id) else {
                            return;
                        };
                        for (label, cmd, enabled) in [
                            ("Новая вкладка справа", TabCommand::New, true),
                            (
                                "Обновить вкладку",
                                TabCommand::Reload,
                                tab.page.url != NEW_TAB,
                            ),
                            (
                                if tab.muted {
                                    "Включить звук"
                                } else {
                                    "Отключить звук"
                                },
                                TabCommand::Mute,
                                true,
                            ),
                            (
                                if tab.pinned {
                                    "Открепить вкладку"
                                } else {
                                    "Закрепить вкладку"
                                },
                                TabCommand::Pin,
                                true,
                            ),
                            (
                                "Выгрузить вкладку",
                                TabCommand::Sleep,
                                browser.active_tab().id != id
                                    && !tab.is_sleeping
                                    && tab.page.url != NEW_TAB,
                            ),
                            ("Дублировать вкладку", TabCommand::Duplicate, true),
                            (
                                "Добавить вкладку в закладки",
                                TabCommand::Bookmark,
                                tab.page.url != NEW_TAB,
                            ),
                        ] {
                            if line(ui, label, enabled) {
                                actions.push(Action::SetMenu(None));
                                actions.push(Action::TabCommand(id, cmd));
                            }
                        }
                        ui.separator();
                        for (label, mode) in [
                            ("Закрыть вкладку", 0),
                            ("Закрыть вкладки справа", 1),
                            ("Закрыть другие вкладки", 2),
                        ] {
                            let targets = browser
                                .tabs
                                .iter()
                                .enumerate()
                                .filter(|(i, t)| match mode {
                                    0 => t.id == id,
                                    1 => {
                                        !t.pinned
                                            && *i
                                                > browser
                                                    .tabs
                                                    .iter()
                                                    .position(|t| t.id == id)
                                                    .unwrap()
                                    }
                                    _ => !t.pinned && t.id != id,
                                })
                                .map(|(_, t)| t.id)
                                .collect::<Vec<_>>();
                            if line(ui, label, !targets.is_empty()) {
                                actions.push(Action::SetMenu(None));
                                actions.extend(targets.into_iter().map(Action::CloseTab));
                            }
                        }
                        if line(
                            ui,
                            "Восстановить закрытую вкладку",
                            !browser.data.closed_tabs.is_empty(),
                        ) {
                            actions.push(Action::SetMenu(None));
                            actions.push(Action::Reopen);
                        }
                    }
                    Popup::Bookmark(url) => {
                        if let Some(url) = url {
                            if line(ui, "Открыть в новой вкладке", true) {
                                actions.push(Action::SetMenu(None));
                                actions.push(Action::AddTab);
                                actions.push(Action::Open(url.clone()));
                            }
                            let compact = browser.data.bookmark_icons_only.contains(&url);
                            if line(
                                ui,
                                if compact {
                                    "Показать название"
                                } else {
                                    "Только значок"
                                },
                                true,
                            ) {
                                actions.push(Action::SetMenu(None));
                                actions.push(Action::BookmarkIconsOnly(url.clone()));
                            }
                            if line(ui, "Обновить иконку", true) {
                                actions.push(Action::SetMenu(None));
                                actions.push(Action::RefreshBookmarkIcon(url.clone()));
                            }
                            if line(ui, "Изменить закладку…", true) {
                                actions.push(Action::Popup(Popup::Edit(Some(url.clone())), None));
                            }
                            if line(ui, "Удалить закладку", true) {
                                actions.push(Action::SetMenu(None));
                                actions.push(Action::RemoveBookmark(url));
                            }
                            ui.separator();
                            if line(ui, "Добавить страницу в закладки…", !browser.on_new_tab())
                            {
                                actions.push(Action::Popup(Popup::Edit(Some(String::new())), None));
                            }
                        } else {
                            if line(ui, "Добавить закладку…", true) {
                                actions.push(Action::Popup(Popup::Edit(None), None));
                            }
                            if line(ui, "Синхронизировать закладки", !self.busy) {
                                actions.push(Action::SetMenu(None));
                                actions.push(Action::Sync);
                            }
                        }
                        if line(ui, "Скрыть панель закладок", true) {
                            actions.push(Action::SetMenu(None));
                            actions.push(Action::BookmarksBar);
                        }
                    }
                    Popup::Edit(original) => {
                        ui.label("Название");
                        ui.text_edit_singleline(&mut self.edit_title);
                        ui.label("Адрес");
                        ui.text_edit_singleline(&mut self.edit_url);
                        if let Some(error) = &self.edit_error {
                            ui.label(error);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Сохранить").clicked() {
                                actions.push(Action::EditBookmark(
                                    original.filter(|u| !u.is_empty()),
                                    self.edit_title.clone(),
                                    self.edit_url.clone(),
                                ));
                            }
                            if ui.button("Отмена").clicked() {
                                actions.push(Action::SetMenu(None));
                            }
                        });
                    }
                    Popup::Find => {
                        ui.horizontal(|ui| {
                            let id = Id::new("find-in-page");
                            let enter = ui.memory(|m| m.has_focus(id))
                                && ui.input_mut(|i| {
                                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                });
                            let input = ui.add(
                                TextEdit::singleline(&mut self.find_query)
                                    .id(id)
                                    .desired_width(207.)
                                    .hint_text("Найти на странице"),
                            );
                            if ui.memory(|m| m.focused().is_none()) {
                                input.request_focus();
                            }
                            if input.changed() || enter {
                                actions.push(Action::Find(self.find_query.clone(), false));
                            }
                            if find_arrow(ui, true).clicked() {
                                actions.push(Action::Find(self.find_query.clone(), true));
                            }
                            if find_arrow(ui, false).clicked() {
                                actions.push(Action::Find(self.find_query.clone(), false));
                            }
                            if small_icon(ui, "×", "Закрыть поиск", 24.).clicked() {
                                actions.push(Action::SetMenu(None));
                            }
                        });
                    }
                }
            });
    }

    fn overlay(
        &mut self,
        ctx: &egui::Context,
        body: Rect,
        menu: Menu,
        browser: &Browser,
        actions: &mut Vec<Action>,
        opacity: f32,
    ) {
        let size = body.size();
        let popup = body;
        egui::Area::new(Id::new("browser-menu"))
            .default_size(size)
            .fixed_pos(popup.min)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                if self.menu.is_none() {
                    ui.disable();
                }
                egui::Frame::none()
                    .fill(chrome(ui, Color32::from_rgb(11, 11, 14)))
                    .stroke(Stroke::new(1.0_f32, chrome(ui, Color32::from_rgb(30, 30, 38))))
                    .rounding(0.)
                    .inner_margin(16.0)
                    .show(ui, |ui| {
                        ui.set_width(size.x - 34.0);
                        ui.set_height(size.y - 34.);
                        ui.visuals_mut().widgets.inactive.rounding = 8.0.into();
                        if menu == Menu::Passwords {
                            self.password_manager(ui, actions);
                            return;
                        }
                        if menu == Menu::Overflow {
                            ui.strong("Ещё закладки");
                            let entries = browser
                                .data
                                .bookmarks
                                .iter()
                                .filter(|e| e.firefox_toolbar != Some(false))
                                .skip(self.overflow_start)
                                .enumerate()
                                .map(|(i, e)| (i, e, None))
                                .collect();
                            entry_list(&mut self.icons, ui, entries, "", true, actions);
                            return;
                        }
                        ui.horizontal(|ui| {
                            egui::Frame::none()
                                .fill(chrome(ui, SURFACE))
                                .rounding(10.)
                                .inner_margin(3.)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 1.;
                                        for (section, label) in [
                                            (Menu::Bookmarks, "Закладки"),
                                            (Menu::History, "История"),
                                            (Menu::Settings, "Настройки"),
                                        ] {
                                            let font = FontId::proportional(12.5);
                                            let w = ui
                                                .painter()
                                                .layout_no_wrap(
                                                    label.into(),
                                                    font.clone(),
                                                    chrome(ui, Color32::WHITE),
                                                )
                                                .size()
                                                .x
                                                + 24.;
                                            let (r, response) = ui
                                                .allocate_exact_size(vec2(w, 25.), Sense::click());
                                            let active = menu == section;
                                            if active {
                                                ui.painter().rect_filled(
                                                    r,
                                                    8.,
                                                    chrome(ui, Color32::from_rgb(36, 36, 43)),
                                                );
                                            }
                                            ui.painter().text(
                                                r.center(),
                                                Align2::CENTER_CENTER,
                                                label,
                                                font,
                                                if active {
                                                    chrome(ui, Color32::WHITE)
                                                } else if response.hovered() {
                                                    chrome(ui, Color32::from_gray(228))
                                                } else {
                                                    chrome(ui, MUTED)
                                                },
                                            );
                                            if response.clicked() {
                                                actions.push(Action::SetMenu(Some(section)));
                                            }
                                        }
                                    });
                                });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if small_icon(ui, "×", "Закрыть меню", 26.).clicked() {
                                    actions.push(Action::SetMenu(None));
                                }
                            });
                        });
                        ui.add_space(8.);
                        if menu == Menu::Settings {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, true])
                                .show(ui, |ui| self.settings(ui, &browser.data.settings, actions));
                        } else {
                            let bookmarks = menu == Menu::Bookmarks;
                            let filter = &mut self.filters[usize::from(!bookmarks)];
                            ui.add(
                                TextEdit::singleline(filter)
                                    .hint_text("Поиск по названию или адресу")
                                    .desired_width(f32::INFINITY),
                            );
                            let entries: Vec<_> = if bookmarks {
                                browser
                                    .data
                                    .bookmarks
                                    .iter()
                                    .enumerate()
                                    .rev()
                                    .map(|(i, e)| (i, e, None))
                                    .collect()
                            } else {
                                browser
                                    .data
                                    .history
                                    .iter()
                                    .enumerate()
                                    .rev()
                                    .map(|(i, v)| (i, &v.page, Some(v.visited_at)))
                                    .collect()
                            };
                            entry_list(&mut self.icons, ui, entries, filter, bookmarks, actions);
                        }
                    });
            });
    }
    fn password_manager(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            if ui.button("← Назад").clicked() {
                actions.push(Action::SetMenu(Some(Menu::Settings)));
            }
            ui.strong("Менеджер паролей");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_icon(ui, "×", "Закрыть меню", 26.).clicked() {
                    actions.push(Action::SetMenu(None));
                }
            });
        });
        ui.add_space(8.);
        ui.add(TextEdit::singleline(&mut self.vault_search)
            .hint_text("Поиск по сайту или логину").desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.button("+ Добавить").clicked() {
                self.adding_login = true;
            }
            if ui.add_enabled(!self.vault_importing, Button::new("Импорт CSV")).clicked() {
                self.vault_message = Some("Выберите файл CSV.".into());
                actions.push(Action::ImportLogins);
            }
        });
        if let Some(message) = &self.vault_message {
            ui.small(message);
        }
        egui::ScrollArea::vertical().id_salt("password-list").show(ui, |ui| {
            if self.adding_login {
                egui::Frame::none().fill(chrome(ui, SURFACE)).rounding(12.).inner_margin(12.)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for (field, hint, password) in [
                            (&mut self.login_site, "Сайт", false),
                            (&mut self.login_username, "Логин", false),
                            (&mut self.login_password, "Пароль", true),
                        ] {
                            ui.add(TextEdit::singleline(field).hint_text(hint)
                                .password(password).desired_width(f32::INFINITY));
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Сохранить").clicked() {
                                actions.push(Action::SaveLogin(crate::vault::Draft {
                                    site: self.login_site.clone(),
                                    username: self.login_username.clone(),
                                    password: std::mem::take(&mut self.login_password),
                                }));
                            }
                            if ui.button("Отмена").clicked() {
                                self.reset_login_form();
                            }
                        });
                    });
            }
            let query = self.vault_search.trim().to_lowercase();
            let mut displayed = false;
            for login in self.logins.iter().filter(|login| {
                login.site.to_lowercase().contains(&query) || login.username.to_lowercase().contains(&query)
            }) {
                displayed = true;
                let secret = self.visible_login.as_ref().filter(|(id, _)| *id == login.id);
                let mut hide = false;
                egui::Frame::none().fill(chrome(ui, SURFACE)).rounding(12.).inner_margin(12.)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(&login.site).strong()).truncate());
                        ui.add(egui::Label::new(RichText::new(&login.username).color(chrome(ui, DIM))).truncate());
                        ui.add(egui::Label::new(RichText::new(secret.map_or("••••••••", |(_, s)| s.as_str())).monospace()).truncate());
                        ui.horizontal(|ui| {
                            if ui.button(if secret.is_some() { "Скрыть" } else { "Показать" }).clicked() {
                                if secret.is_some() {
                                    hide = true;
                                } else {
                                    actions.push(Action::RevealLogin(login.id));
                                }
                            }
                            let copy_tip = if self.copied_login == Some(login.id) {
                                "Скопировано"
                            } else {
                                "Копировать пароль"
                            };
                            if ui.button("Копировать").on_hover_text(copy_tip).clicked() {
                                actions.push(Action::CopyLogin(login.id));
                            }
                            if ui.button("Удалить").clicked() {
                                actions.push(Action::RemoveLogin(login.id));
                            }
                        });
                    });
                if hide {
                    self.visible_login = None;
                }
            }
            if !displayed {
                ui.label(if query.is_empty() { "В хранилище Silent пока нет записей." } else { "Ничего не найдено." });
            }
        });
    }

    fn settings(
        &mut self,
        ui: &mut Ui,
        settings: &crate::storage::Settings,

        actions: &mut Vec<Action>,
    ) {
        let card = egui::Frame::none()
            .fill(chrome(ui, Color32::from_rgb(17, 17, 22)))
            .rounding(12.)
            .inner_margin(14.);
        ui.style_mut().visuals.widgets.inactive.rounding = 8.0.into();
        ui.style_mut().visuals.widgets.hovered.rounding = 8.0.into();
        ui.style_mut().visuals.widgets.active.rounding = 8.0.into();
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("Общие");
            let mut engine = settings.search;
            setting_row(
                ui,
                "Открывать вкладки из прошлой сессии",
                "При запуске Silent",
                38.,
                |ui| {
                    if switch(ui, settings.restore_tabs) {
                        actions.push(Action::RestoreTabs);
                    }
                },
            );
            setting_row(
                ui,
                "Поисковая система",
                "Поиск из адресной строки и новой вкладки",
                140.,
                |ui| {
                    egui::ComboBox::from_id_salt("search-engine")
                        .width(140.)
                        .selected_text(engine.label())
                        .show_ui(ui, |ui| {
                            for e in SearchEngine::ALL {
                                ui.selectable_value(&mut engine, e, e.label());
                            }
                        });
                },
            );
            if engine != settings.search {
                actions.push(Action::SearchEngine(engine));
            }
            let mut theme = settings.theme;
            setting_row(
                ui,
                "Тема оформления",
                "Цвет интерфейса Silent",
                140.,
                |ui| {
                    egui::ComboBox::from_id_salt("browser-theme")
                        .width(140.)
                        .selected_text(theme.label())
                        .show_ui(ui, |ui| {
                            for value in Theme::ALL {
                                ui.selectable_value(&mut theme, value, value.label());
                            }
                        });
                },
            );
            if theme != settings.theme {
                actions.push(Action::Theme(theme));
            }
            setting_row(
                ui,
                "Сохранять пароли сайтов",
                "Предлагать сохранение при входе на сайт",
                38.,
                |ui| {
                    if switch(ui, settings.save_passwords) {
                        actions.push(Action::PasswordToggle);
                    }
                },
            );
            if self.confirm_clear && !self.vault_importing {
                ui.label("Очистить хранилище Silent и сохранённые пароли WebView2?");
                ui.horizontal(|ui| {
                    if ui.button("Удалить пароли").clicked() {
                        self.confirm_clear = false;
                        self.password_status = Some("Очистка…".into());
                        actions.push(Action::ClearPasswords);
                    }
                    if ui.button("Отмена").clicked() {
                        self.confirm_clear = false;
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    if ui.button("Менеджер паролей").clicked() {
                        actions.push(Action::PasswordManager);
                    }
                    if ui.add_enabled(
                        !self.clear_pending && !self.vault_importing,
                        Button::new("Очистить пароли").rounding(8.),
                    ).clicked() {
                        self.confirm_clear = true;
                    }
                });
            }
            if let Some(msg) = &self.password_status {
                egui::Frame::none()
                    .fill(chrome(ui, HOVER))
                    .inner_margin(6.)
                    .rounding(8.)
                    .show(ui, |ui| {
                        ui.small(msg);
                    });
            }
            setting_row(
                ui,
                "Встроенный AdBlock",
                "Блокировка рекламы и трекеров в фоне",
                38.,
                |ui| {
                    if switch(ui, settings.adblock) {
                        actions.push(Action::AdBlock);
                    }
                },
            );
            setting_row(
                ui,
                "Очищать историю при выходе",
                "Удалять список посещённых сайтов при закрытии",
                38.,
                |ui| {
                    if switch(ui, settings.clear_history_on_exit) {
                        actions.push(Action::ClearHistory(!settings.clear_history_on_exit));
                    }
                },
            );
            setting_row(
                ui,
                "Показывать панель закладок",
                "Отдельная строка под адресной строкой",
                38.,
                |ui| {
                    if switch(ui, settings.bookmarks_bar) {
                        actions.push(Action::BookmarksBar);
                    }
                },
            );
        });
        ui.add_space(8.);
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            use crate::bookmarks::Source;
            ui.strong("Синхронизация закладок");
            let found = self.sources.as_deref().unwrap_or_default();
            let selected = Source::select(found, settings.bookmark_source);
            let mut source = selected;
            setting_row(ui, "Источник", "Профиль браузера", 140., |ui| {
                ui.add_enabled_ui(!self.busy && !found.is_empty(), |ui| {
                    egui::ComboBox::from_id_salt("bookmark-source")
                        .width(140.)
                        .selected_text(source.map_or("—", Source::label))
                        .show_ui(ui, |ui| {
                            for item in found {
                                ui.selectable_value(&mut source, Some(*item), item.label());
                            }
                        });
                });
            });
            if let Some(value) = source.filter(|_| source != selected) {
                actions.push(Action::BookmarkSource(value));
            }
            let color = chrome(ui, if selected.is_some() { Color32::WHITE } else { DIM });
            let status = match (self.sources.as_ref(), selected, self.synced) {
                (None, _, _) => "Поиск профилей…".into(),
                (_, None, _) => "Установленные браузеры не найдены".into(),
                (_, Some(source), Some((synced, count))) if source == synced =>
                    format!("Синхронизировано: {count} закладок"),
                _ => "Профиль найден".into(),
            };
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(9., 12.), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, color);
                ui.colored_label(color, status);
                if selected.is_some() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(!self.busy, Button::new("Синхронизировать").rounding(8.)).clicked() {
                            actions.push(Action::Sync);
                        }
                    });
                }
            });
            if let Some(source) = selected {
                setting_row(
                    ui,
                    "Автосинхронизация при запуске",
                    "Подтягивать новые закладки из этого профиля",
                    38.,
                    |ui| {
                        if switch(ui, settings.auto_sync_for(source)) {
                            actions.push(Action::AutoSync(source));
                        }
                    },
                );
            }
            ui.add_enabled_ui(!self.busy, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Импорт из bookmarks.html").clicked() {
                        actions.push(Action::Import);
                    }
                    if ui.button("Экспорт HTML").clicked() {
                        actions.push(Action::Export);
                    }
                });
            });
            if let Some(text) = &self.feedback {
                egui::Frame::none()
                    .fill(chrome(ui, HOVER))
                    .rounding(8.)
                    .inner_margin(8.)
                    .show(ui, |ui| {
                        ui.label(text);
                    });
            }
        });
    }
}

const DIM: Color32 = Color32::from_rgb(113, 113, 122);

fn chrome(ui: &Ui, color: Color32) -> Color32 {
    chrome_color(ui.visuals().dark_mode, color)
}

fn chrome_color(dark: bool, color: Color32) -> Color32 {
    if dark {
        return color;
    }
    // Custom chrome colors use dark-theme values. Map surfaces and text separately
    // so secondary text stays readable on the light surfaces.
    let level = color.r();
    let light = if level < 64 {
        250 - level
    } else {
        (255 - level).min(105)
    };
    Color32::from_gray(light)
}
fn small_icon(ui: &mut Ui, label: &str, hint: &str, size: f32) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(r, 8., chrome(ui, Color32::from_rgb(26, 26, 34)));
    }
    icon(
        ui,
        r.center(),
        label,
        false,
        if response.hovered() {
            chrome(ui, Color32::WHITE)
        } else {
            chrome(ui, MUTED)
        },
    );
    response.on_hover_text(hint)
}
fn setting_row(ui: &mut Ui, title: &str, detail: &str, width: f32, control: impl FnOnce(&mut Ui)) {
    ui.add_space(4.);
    ui.horizontal(|ui| {
        let left = ui.available_width() - width - ui.spacing().item_spacing.x;
        ui.allocate_ui_with_layout(vec2(left, 35.), Layout::top_down(Align::Min), |ui| {
            ui.label(title);
            ui.label(RichText::new(detail).size(11.).color(chrome(ui, DIM)));
        });
        control(ui);
    });
}
fn switch(ui: &mut Ui, on: bool) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(38., 20.), Sense::click());
    let t = motion(ui.ctx(), response.id.with("switch"), on, true);
    ui.painter().rect_filled(
        r,
        10.,
        egui::lerp(
            egui::Rgba::from(chrome(ui, Color32::from_gray(24)))
                ..=egui::Rgba::from(chrome(ui, Color32::from_rgb(39, 39, 42))),
            t,
        ),
    );
    ui.painter().circle_filled(
        pos2(r.left() + 10. + 18. * t, r.center().y),
        7.5,
        chrome(ui, Color32::WHITE),
    );
    response.clicked()
}
fn suggestions<'a>(data: &'a crate::storage::Data, query: &str) -> Vec<&'a Entry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut best: Vec<(u8, &Entry)> = Vec::new();
    for (bookmark, e) in data
        .bookmarks
        .iter()
        .map(|e| (true, e))
        .chain(data.history.iter().rev().map(|v| (false, &v.page)))
    {
        let title = e.title.to_lowercase();
        let url = e.url.to_lowercase();
        let host = url
            .split_once("://")
            .map_or(url.as_str(), |(_, s)| s)
            .trim_start_matches("www.");
        let rank = if url == query || title == query {
            0
        } else if title.starts_with(&query) || host.starts_with(&query) || url.starts_with(&query) {
            2
        } else if title.contains(&query) || url.contains(&query) {
            4
        } else {
            continue;
        } + u8::from(!bookmark);
        let pos = best.partition_point(|(r, _)| *r <= rank);
        if pos < 6 && !best.iter().any(|(_, b)| b.url == e.url) {
            best.insert(pos, (rank, e));
            best.truncate(6);
        }
    }
    best.into_iter().map(|(_, e)| e).collect()
}
fn local_time(timestamp: u64) -> Option<String> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    let ticks = timestamp
        .checked_add(11_644_473_600)?
        .checked_mul(10_000_000)?;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(format!(
        "{:02}.{:02}.{}  {:02}:{:02}",
        local.wDay, local.wMonth, local.wYear, local.wHour, local.wMinute
    ))
}
fn site_icon(icons: &mut crate::favicon::Favicons, ui: &Ui, center: egui::Pos2, e: &Entry) {
    let size = 16.0;
    let scale = ui.ctx().pixels_per_point();
    let min = center - vec2(size * 0.5, size * 0.5);
    let min = pos2(
        (min.x * scale).round() / scale,
        (min.y * scale).round() / scale,
    );
    let physical_size = (size * scale).round() / scale;
    let rect = Rect::from_min_size(min, vec2(physical_size, physical_size));
    let parsed = url::Url::parse(&e.url).ok();
    if let Some((id, pale)) = parsed
        .as_ref()
        .and_then(|page| icons.lookup(page, &e.title))
    {
        if pale && !ui.visuals().dark_mode {
            ui.painter().rect_filled(rect.expand(0.5), 4., Color32::from_gray(90));
        }
        egui::Image::new((id, rect.size()))
            .rounding(4.0)
            .tint(Color32::WHITE)
            .paint_at(ui, rect);
    } else {
        ui.painter().rect_filled(rect, 2.5, chrome(ui, Color32::from_gray(30)));
        let initial = e
            .title
            .trim()
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            initial,
            FontId::proportional(size * 0.72),
            chrome(ui, Color32::WHITE),
        );
    }
}
fn entry_list(
    icons: &mut crate::favicon::Favicons,
    ui: &mut Ui,
    entries: Vec<(usize, &Entry, Option<u64>)>,
    query: &str,
    bookmarks: bool,
    actions: &mut Vec<Action>,
) {
    let q = query.trim().to_lowercase();
    let mut entries = entries;
    if !q.is_empty() {
        entries.retain(|(_, e, _)| {
            e.title.to_lowercase().contains(&q) || e.url.to_lowercase().contains(&q)
        });
    }
    if entries.is_empty() {
        ui.add_space((ui.available_height() * 0.45).max(8.));
        ui.vertical_centered(|ui| {
            ui.colored_label(
                chrome(ui, MUTED),
                if !q.is_empty() {
                    "Ничего не найдено"
                } else if bookmarks {
                    "Закладок пока нет"
                } else {
                    "История пока пуста"
                },
            );
        });
        return;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, 42., entries.len(), |ui, range| {
            for &(i, e, timestamp) in &entries[range] {
                ui.push_id(i, |ui| {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
                    let hovered = ui.rect_contains_pointer(r);
                    let mut body = r;
                    body.max.x -= 32.;
                    let response = ui.interact(body, ui.id().with("open"), Sense::click());
                    let h = motion(ui.ctx(), response.id.with("hover"), hovered, false);
                    ui.painter().rect_filled(
                        r,
                        8.,
                        mix(
                            chrome(ui, Color32::from_rgb(11, 11, 14)),
                            chrome(ui, Color32::from_rgb(22, 22, 28)),
                            h,
                        ),
                    );
                    let c = pos2(r.left() + 16., r.center().y);
                    site_icon(icons, ui, c, e);
                    let p = ui.painter().with_clip_rect(body.intersect(ui.clip_rect()));
                    let left = r.left() + 38.;
                    let mut detail_right = body.right();
                    if let Some(stamp) = timestamp.and_then(local_time) {
                        let time = p.text(
                            pos2(body.right(), r.top() + 29.),
                            Align2::RIGHT_CENTER,
                            stamp,
                            FontId::proportional(11.5),
                            chrome(ui, DIM),
                        );
                        detail_right = time.left() - 10.;
                    }
                    for (dy, text, size, color, right) in [
                        (
                            11.,
                            &e.title,
                            13.,
                            chrome(ui, Color32::from_rgb(228, 228, 231)),
                            body.right(),
                        ),
                        (29., &e.url, 11.5, chrome(ui, DIM), detail_right),
                    ] {
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            text.replace(['\r', '\n'], " "),
                            FontId::proportional(size),
                            color,
                        );
                        job.wrap =
                            egui::text::TextWrapping::truncate_at_width((right - left).max(1.));
                        let galley = ui.fonts(|f| f.layout_job(job));
                        p.galley(
                            pos2(left, r.top() + dy - galley.size().y / 2.),
                            galley,
                            color,
                        );
                    }
                    if response.middle_clicked() {
                        actions.push(Action::OpenBackground(e.url.clone()));
                    } else if response.clicked() {
                        actions.push(Action::Open(e.url.clone()));
                    }
                    if hovered
                        && control(
                            ui,
                            pos2(r.right() - 28., r.top() + 8.),
                            26.,
                            "×",
                            "Удалить",
                            false,
                            false,
                        )
                        .clicked()
                    {
                        actions.push(if bookmarks {
                            Action::RemoveBookmark(e.url.clone())
                        } else {
                            Action::RemoveVisit(i)
                        });
                    }
                });
            }
        });
}
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    egui::lerp(egui::Rgba::from(a)..=egui::Rgba::from(b), t).into()
}
fn draw_muted_speaker(painter: &Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.25_f32, color);
    let outline = [
        vec2(-6., -2.),
        vec2(-4., -2.),
        vec2(-1., -4.5),
        vec2(-1., 4.5),
        vec2(-4., 2.),
        vec2(-6., 2.),
        vec2(-6., -2.),
    ];
    painter.add(egui::Shape::line(
        outline.into_iter().map(|point| center + point).collect(),
        stroke,
    ));
    let cross = center + vec2(3.5, 0.);
    for direction in [vec2(1.75, 1.75), vec2(1.75, -1.75)] {
        painter.line_segment([cross - direction, cross + direction], stroke);
    }
}

#[cfg(test)]
fn tab_control(
    ui: &Ui,
    row: Rect,
    id: u64,
    alpha: f32,
    _url: &str,
) -> (egui::Response, Option<Action>) {
    let response = ui.interact(row, Id::new(("tab-test", id)), Sense::click());
    let action = tab_action(ui, row, id, alpha, &response, true);
    (response, action)
}
fn tab_action(
    ui: &Ui,
    row: Rect,
    id: u64,
    alpha: f32,
    response: &egui::Response,
    has_close: bool,
) -> Option<Action> {
    let close = Rect::from_center_size(pos2(row.right() - 15., row.center().y), vec2(18., 18.));
    let over_close = ui.rect_contains_pointer(close);
    if alpha > 0.01 {
        if over_close {
            ui.painter().rect_filled(
                close,
                6.,
                chrome(ui, Color32::from_rgb(39, 39, 42)).gamma_multiply(alpha),
            );
        }
        let color = if over_close {
            chrome(ui, Color32::WHITE)
        } else {
            chrome(ui, Color32::from_rgb(161, 161, 170))
        };
        let stroke = Stroke::new(1.5_f32, color.gamma_multiply(alpha));
        let c = close.center();
        for d in [vec2(4., 4.), vec2(4., -4.)] {
            ui.painter().line_segment([c - d, c + d], stroke);
        }
    }
    if response.middle_clicked()
        || (has_close
            && response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|p| close.contains(p)))
    {
        Some(Action::CloseTab(id))
    } else if response.clicked() {
        Some(Action::SelectTab(id))
    } else {
        None
    }
}
fn find_arrow(ui: &mut Ui, back: bool) -> egui::Response {
    let (rect, hit) = ui.allocate_exact_size(vec2(24., 24.), Sense::click());
    let p = ui.painter();
    if hit.hovered() {
        p.rect_filled(rect, 6., chrome(ui, HOVER));
    }
    let c = rect.center();
    let direction = if back { -1. } else { 1. };
    let stroke = Stroke::new(1.4_f32, if hit.hovered() { chrome(ui, Color32::WHITE) } else { chrome(ui, MUTED) });
    p.line_segment([c - vec2(0., 5.), c + vec2(0., 5.)], stroke);
    p.add(egui::Shape::line(
        vec![
            c + vec2(-4., direction),
            c + vec2(0., 5. * direction),
            c + vec2(4., direction),
        ],
        stroke,
    ));
    hit.on_hover_text(if back {
        "Предыдущее совпадение"
    } else {
        "Следующее совпадение"
    })
}
fn clamp_drag(x: f32, width: f32, left: f32, right: f32) -> f32 {
    x.clamp(left, (right - width).max(left))
}

fn tab_drag_limits(bounds: Rect, pin_boundary: f32, pinned: bool) -> (f32, f32) {
    let boundary = pin_boundary.clamp(bounds.left(), bounds.right());
    if pinned {
        (bounds.left(), boundary)
    } else {
        (boundary, bounds.right())
    }
}
fn drag_distance(ui: &Ui) -> f32 {
    ui.input(|i| {
        i.pointer
            .interact_pos()
            .zip(i.pointer.press_origin())
            .map_or(0., |(now, start)| now.x - start.x)
    })
}
const TAB_GAP: f32 = 4.0;

pub(crate) fn tab_insert_index(rects: &[Rect], cursor_x: f32, pinned_count: usize, pinned: bool) -> usize {
    let index = rects.partition_point(|rect| rect.center().x < cursor_x);
    let boundary = pinned_count.min(rects.len());
    if pinned { index.min(boundary) } else { index.max(boundary) }
}

fn tab_insert_x(rects: &[Rect], index: usize, empty_left: f32) -> f32 {
    let index = index.min(rects.len());
    match (rects[..index].last(), rects.get(index)) {
        (Some(left), Some(right)) => (left.right() + right.left()) * 0.5,
        (None, Some(first)) => first.left() - TAB_GAP * 0.5,
        (Some(last), None) => last.right() + TAB_GAP * 0.5,
        (None, None) => empty_left,
    }
}

#[test]
fn insertion_uses_the_gap_between_unequal_scrolled_tabs() {
    let rects = [
        Rect::from_min_size(pos2(-12., 0.), vec2(34., 26.)),
        Rect::from_min_size(pos2(26., 0.), vec2(160., 26.)),
        Rect::from_min_size(pos2(190., 0.), vec2(84., 26.)),
    ];
    for (cursor, index, x) in [(-20., 0, -14.), (80., 1, 24.), (120., 2, 188.), (270., 3, 276.)] {
        assert_eq!(tab_insert_index(&rects, cursor, 0, false), index);
        assert_eq!(tab_insert_x(&rects, index, 88.), x);
    }
    assert_eq!(tab_insert_index(&rects, -20., 1, false), 1);
    assert_eq!(tab_insert_index(&rects, 270., 1, true), 1);
    assert_eq!(tab_insert_x(&[], 0, 88.), 88.);
}

fn drag_destination(
    slots: &[(usize, bool, f32)],
    current: usize,
    pinned: bool,
    center: f32,
) -> Option<usize> {
    let left = slots
        .iter()
        .find(|(i, b, x)| *b == pinned && *i < current && center < *x);
    let right = slots
        .iter()
        .rev()
        .find(|(i, b, x)| *b == pinned && *i > current && center > *x);
    left.or(right).map(|(i, _, _)| *i)
}
fn draw_insertion(ui: &Ui, strip: Rect, id: Id, x: f32) {
    let x = ui
        .ctx()
        .animate_value_with_time(id, x.clamp(strip.left(), strip.right()), 0.12);
    let painter = ui.painter().with_clip_rect(strip);
    painter.line_segment(
        [pos2(x, strip.top() + 3.), pos2(x, strip.bottom() - 3.)],
        Stroke::new(2.0_f32, chrome(ui, Color32::from_gray(210))),
    );
}

fn motion(ctx: &egui::Context, id: Id, target: bool, value: bool) -> f32 {
    let t = if value {
        ctx.animate_value_with_time(id, if target { 1. } else { 0. }, 0.12)
    } else {
        ctx.animate_bool_with_time(id, target, 0.12)
    };
    if t > 0. && t < 1. {
        ctx.data_mut(|d| d.insert_temp(Id::new("moving"), true));
    }
    ease_out_cubic(t)
}
fn control(
    ui: &mut Ui,
    point: egui::Pos2,
    width: f32,
    label: &str,
    hint: &str,
    selected: bool,
    outline: bool,
) -> egui::Response {
    let rect = Rect::from_min_size(point, vec2(width, LINE));
    let response = ui.interact(
        rect,
        ui.make_persistent_id((hint, point.x.to_bits(), point.y.to_bits())),
        Sense::click(),
    );
    let _ = outline;
    let hover = motion(ui.ctx(), response.id, response.hovered(), false);
    if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            10.0,
            chrome(ui, Color32::from_rgb(22, 22, 28)).gamma_multiply(hover),
        );
    }
    let color = if selected {
        chrome(ui, Color32::WHITE)
    } else {
        mix(chrome(ui, MUTED), chrome(ui, Color32::WHITE), hover)
    };
    icon(ui, rect.center(), label, selected, color);
    response.on_hover_text(hint)
}

fn icon(ui: &Ui, center: egui::Pos2, label: &str, selected: bool, color: Color32) {
    let index = match label {
        "Назад" => 0,
        "Вперёд" => 1,
        "Обновить" => 2,
        "Домой" => 3,
        "★" if selected => 5,
        "★" => 4,
        "Усыпить фоновые" => 6,
        "⋯" => 7,
        "_" => 8,
        "□" => 9,
        "+" => 11,
        _ => 10,
    };
    let id = Id::new(("toolbar-texture", index));
    let texture = ui
        .ctx()
        .data(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let start = index * 72 * 72;
            let pixels = &include_bytes!("../assets/toolbar.alpha")[start..start + 72 * 72];
            let image = egui::ColorImage {
                size: [72, 72],
                pixels: pixels
                    .iter()
                    .map(|&a| Color32::from_white_alpha(a))
                    .collect(),
            };
            let texture = ui.ctx().load_texture(
                format!("toolbar-{index}"),
                image,
                egui::TextureOptions::LINEAR,
            );
            ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    ui.painter().image(
        texture.id(),
        Rect::from_center_size(center, vec2(18., 18.)),
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        color,
    );
}

fn address_id() -> Id {
    Id::new("address")
}

fn text_box(ui: &mut Ui, bounds: Rect, id: Id, text: &mut String, hint: &str, focus: bool) -> bool {
    if id != address_id() {
        ui.painter()
            .rect_filled(bounds.shrink(1.0), 16.0, chrome(ui, Color32::from_rgb(10, 10, 12)));
    }
    let height = ui.fonts(|f| f.row_height(&FontId::proportional(13.)));
    let input = Rect::from_center_size(bounds.center(), vec2(bounds.width() - 16., height));
    let padding = [
        Rect::from_min_max(bounds.min, pos2(bounds.right(), input.top())),
        Rect::from_min_max(pos2(bounds.left(), input.bottom()), bounds.max),
        Rect::from_min_max(
            pos2(bounds.left(), input.top()),
            pos2(input.left(), input.bottom()),
        ),
        Rect::from_min_max(
            pos2(input.right(), input.top()),
            pos2(bounds.right(), input.bottom()),
        ),
    ];
    let mut padding_clicked = false;
    for (index, rect) in padding.into_iter().enumerate() {
        padding_clicked |= ui
            .interact(rect, id.with(("padding", index)), Sense::click())
            .clicked();
    }
    if focus || padding_clicked {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    // TextEdit consumes Enter and releases focus after applying the pending text events.
    let had_focus = ui.memory(|memory| memory.has_focus(id));
    let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let mut output = TextEdit::singleline(text)
        .id(id)
        .frame(false)
        .margin(vec2(0.0, 0.0))
        .desired_width(input.width())
        .font(FontId::proportional(13.))
        .vertical_align(Align::Center)
        .hint_text(hint)
        .show(&mut ui.new_child(UiBuilder::new().max_rect(input)));
    let focused = output.response.has_focus();
    let submit = enter_pressed && (had_focus || output.response.lost_focus());
    if focus {
        let range = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(text.chars().count()),
        );
        output.state.cursor.set_char_range(Some(range));
        output.state.store(ui.ctx(), id);
    }
    if id != address_id() {
        ui.painter().rect_stroke(
            bounds.shrink(0.5),
            16.0,
            Stroke::new(1.0_f32, if focused { chrome(ui, FOCUS) } else { chrome(ui, BORDER) }),
        );
    }
    if submit {
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    submit
}

const LOGO_SIZE: usize = 256;

fn logo_alpha() -> Vec<u8> {
    const SIZE: usize = LOGO_SIZE;
    const PAD: usize = 6;
    let radius = (SIZE / 2 - PAD) as f32;
    let mut alpha = vec![0u8; SIZE * SIZE];
    for (i, pixel) in alpha.iter_mut().enumerate() {
        if !(PAD..SIZE-PAD).contains(&(i % SIZE)) || !(PAD..SIZE-PAD).contains(&(i / SIZE)) {
            continue;
        }
        let mut coverage = 0.0;
        for sy in 0..4 {
            for sx in 0..4 {
                let x = ((i % SIZE) as f32 + (sx as f32 + 0.5) / 4. - SIZE as f32 / 2.).abs();
                let y = ((i / SIZE) as f32 + (sy as f32 + 0.5) / 4. - SIZE as f32 / 2.).abs();
                let distance = (radius - x).hypot(radius - y) - radius;
                if x <= radius && y <= radius {
                    coverage += (0.5 + distance / 1.25).clamp(0., 1.);
                }
            }
        }
        *pixel = (coverage * (255. / 16.)).round() as u8;
    }
    alpha
}

#[test]
fn ssaa_logo_has_clear_padding() {
    let alpha = logo_alpha();
    assert!(alpha.contains(&255));
    assert!(alpha.iter().any(|&a| a > 0 && a < 255));
    for (i, &a) in alpha.iter().enumerate() {
        if !(6..LOGO_SIZE-6).contains(&(i % LOGO_SIZE)) || !(6..LOGO_SIZE-6).contains(&(i / LOGO_SIZE)) {
            assert_eq!(a, 0);
        }
    }
}

fn start_logo(ctx: &egui::Context) -> egui::TextureHandle {
    ctx.load_texture("Silent star", egui::ColorImage { size: [LOGO_SIZE, LOGO_SIZE], pixels: logo_alpha().into_iter().map(Color32::from_white_alpha).collect() },
        egui::TextureOptions { wrap_mode: egui::TextureWrapMode::ClampToEdge, ..egui::TextureOptions::LINEAR })
}

pub fn draw_silent_logo(painter: &Painter, center: egui::Pos2, radius: f32, color: Color32) {
    // Two cubic segments per quadrant form the concave side and rounded tip.
    let curves = [
        [
            vec2(0.035, -0.946),
            vec2(0.18, -0.54),
            vec2(0.54, -0.15),
            vec2(0.946, -0.035),
        ],
        [
            vec2(0.946, -0.035),
            vec2(1.018, -0.012),
            vec2(1.018, 0.012),
            vec2(0.946, 0.035),
        ],
    ];
    let feather = 1.25 / painter.ctx().pixels_per_point();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for quarter in 0..4 {
        for [a, b, c, d] in curves {
            for step in 0..20 {
                let t = step as f32 / 20.0;
                let u = 1.0 - t;
                let mut point = a * (u * u * u)
                    + b * (3.0 * u * u * t)
                    + c * (3.0 * u * t * t)
                    + d * (t * t * t);
                for _ in 0..quarter {
                    point = vec2(-point.y, point.x);
                }
                let mut tangent = (b-a)*(u*u) + (c-b)*(2.*u*t) + (d-c)*(t*t);
                for _ in 0..quarter { tangent = vec2(-tangent.y, tangent.x); }
                let edge = vec2(tangent.y, -tangent.x).normalized() * feather;
                mesh.colored_vertex(center + point * radius - edge * 0.5, color);
                mesh.colored_vertex(center + point * radius + edge * 0.5, Color32::TRANSPARENT);
            }
        }
    }
    let count = (mesh.vertices.len() as u32 - 1) / 2;
    for index in 0..count {
        let a = 1 + 2 * index;
        let b = 1 + 2 * ((index + 1) % count);
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(b, a + 1, b + 1);
    }
    painter.add(mesh);
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]
    fn drag_stays_inside_its_own_tab_group() {
        let strip = Rect::from_min_max(pos2(88., 0.), pos2(550., 34.));
        let (left, right) = tab_drag_limits(strip, 164., true);
        assert_eq!(clamp_drag(-500., 34., left, right), 88.);
        assert_eq!(clamp_drag(900., 34., left, right), 130.);
        let (left, right) = tab_drag_limits(strip, 164., false);
        assert_eq!(clamp_drag(-500., 160., left, right), 164.);
        assert_eq!(clamp_drag(900., 160., left, right), 390.);
    }
    #[test]
    fn tab_hover_paints_cross_and_routes_clicks() {
        let ctx = egui::Context::default();
        let row = Rect::from_min_size(pos2(20., 20.), vec2(160., 26.));
        let frame = |time, events| {
            let mut action = None;
            let result = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let a = ctx.animate_bool_with_time(
                            Id::new(("tab_close", 0)),
                            ui.rect_contains_pointer(row),
                            0.12,
                        );
                        action = tab_control(ui, row, 0, a, "test").1;
                    });
                },
            );
            let lines = result
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::LineSegment { .. }))
                .count();
            (lines, action)
        };
        assert_eq!(frame(0., vec![]).0, 0);
        let on_close = pos2(row.right() - 15., row.center().y);
        frame(0.01, vec![egui::Event::PointerMoved(on_close)]);
        for i in 1..12 {
            frame(0.01 + i as f64 * 0.016, vec![]);
        }
        assert_eq!(frame(0.21, vec![]).0, 2);
        let click = |time: f64, pos, button| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            };
            frame(time, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            frame(time + 0.01, vec![pointer(false)]).1
        };
        assert!(matches!(
            click(0.3, on_close, egui::PointerButton::Primary),
            Some(Action::CloseTab(0))
        ));
        assert!(matches!(
            click(0.5, row.center(), egui::PointerButton::Middle),
            Some(Action::CloseTab(0))
        ));
        assert!(matches!(
            click(0.7, row.center(), egui::PointerButton::Primary),
            Some(Action::SelectTab(0))
        ));
    }
    #[test]
    fn autocomplete_ranks_matches_and_caps_unique_results() {
        let mut data = crate::storage::Data::default();
        for n in 0..10 {
            data.bookmarks.push(Entry {
                url: format!("https://example.test/{n}"),
                title: format!("Link {n}"),
                firefox_toolbar: None,
            });
        }
        let exact = Entry {
            url: "https://link.example/".into(),
            title: "Link".into(),
            firefox_toolbar: None,
        };
        data.history.push(crate::storage::Visit {
            page: exact.clone(),
            visited_at: 0,
        });
        data.bookmarks.push(exact.clone());
        let result = suggestions(&data, "link");
        assert_eq!(result.len(), 6);
        assert_eq!(result[0].url, exact.url);
        assert_eq!(result.iter().filter(|e| e.url == exact.url).count(), 1);
        assert!(suggestions(&data, " ").is_empty());
    }
    #[test]
    fn closing_mid_open_keeps_current_width_and_finishes_after_140_ms() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let open = TabTransition {
            start,
            from: 0.,
            closing: false,
        };
        assert_eq!(open.width(start), 0.);
        assert_eq!(open.width(start + Duration::from_millis(170)), 1.);
        let halfway = start + Duration::from_millis(85);
        let close = TabTransition {
            start: halfway,
            from: open.width(halfway),
            closing: true,
        };
        assert!((close.width(halfway) - 0.875).abs() < 0.001);
        assert!(close.width(halfway + Duration::from_millis(70)) > 0.);
        assert_eq!(close.sample(halfway + Duration::from_millis(140)), (0., 1.));
    }
    #[test]
    fn address_editor_is_centered_at_font_height() {
        let ctx = egui::Context::default();
        Shell::install_style(&ctx, Theme::Dark);
        let mut text = String::from("silent");
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let bounds = Rect::from_min_size(pos2(10., 10.), vec2(240., 32.));
                text_box(ui, bounds, address_id(), &mut text, "", false);
                let rect = ctx.read_response(address_id()).unwrap().rect;
                assert!(rect.height() < 20. && (rect.center().y - bounds.center().y).abs() < 1.);
                assert_eq!(
                    ui.visuals().text_cursor.stroke,
                    Stroke::new(1.2_f32, Color32::WHITE)
                );
            });
        });
    }
    #[test]
    fn menu_animates_on_timed_frames_and_settles() {
        let ctx = egui::Context::default();
        let frame = |time: f64, open: bool| {
            let mut value = 0.;
            let _ = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    ctx.data_mut(|d| d.insert_temp(Id::new("moving"), false));
                    value = motion(ctx, Id::new("menu-test"), open, true);
                },
            );
            (
                value,
                ctx.data(|d| d.get_temp::<bool>(Id::new("moving")).unwrap()),
            )
        };
        assert_eq!(frame(0., false), (0., false));
        frame(1., true);
        let (opening, moving) = frame(1.08, true);
        assert!(opening > 0. && opening < 1. && moving);
        assert_eq!(frame(1.30, true), (1., false));
        frame(2., false);
        let (closing, moving) = frame(2.08, false);
        assert!(closing > 0. && closing < 1. && moving);
        assert_eq!(frame(2.30, false), (0., false));
    }
    #[test]
    fn changing_theme_updates_chrome_palette() {
        let ctx = egui::Context::default();
        for (theme, dark, background) in [
            (Theme::Dark, true, Color32::BLACK),
            (Theme::Light, false, Color32::from_gray(250)),
            (Theme::Dark, true, Color32::BLACK),
        ] {
            Shell::install_style(&ctx, theme);
            let _ = ctx.run(Default::default(), |ctx| {
                let style = ctx.style();
                assert_eq!(style.visuals.dark_mode, dark);
                assert_eq!(style.visuals.panel_fill, background);
                assert_eq!(
                    style.visuals.text_cursor.stroke.color,
                    chrome_color(dark, Color32::WHITE),
                );
            });
        }
    }

    #[test]
    fn settings_text_fits_card_and_scroll_clip() {
        let ctx = egui::Context::default();
        Shell::install_style(&ctx, Theme::Dark);
        let settings = crate::storage::Settings::default();
        let mut shell = Shell::default();
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(460., 576.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().inner_margin(16.))
                    .show(ctx, |ui| {
                        ui.allocate_space(vec2(1., 34.));
                        egui::ScrollArea::vertical()
                            .show(ui, |ui| shell.settings(ui, &settings, &mut Vec::new()));
                    });
            },
        );
        let mut search = false;
        for clipped in out.shapes {
            if let egui::Shape::Text(t) = clipped.shape {
                let text = t.galley.job.text.as_str();
                if text == "DuckDuckGo" {
                    search = true;
                }
                if !text.is_empty() {
                    let bounds = t.galley.rect.translate(t.pos.to_vec2());
                    assert!(
                        clipped.clip_rect.expand(1.).contains_rect(bounds),
                        "clipped {text}: {bounds:?} {:?}",
                        clipped.clip_rect
                    );
                }
            }
        }
        assert!(search);
    }
}
