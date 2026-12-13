//! Files › Disk Usage in its own window: a folder's biggest folders and files, listed and drawn as a map.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use sc_core::usage::{self, Counted, Item, Row, Usage};
use sc_core::{grouped, human_size, t};

use crate::{Commander, MainWindow};

const CONTEXT: &str = "DiskUsage";
const ROW_HEIGHT: f32 = 24.;
/// The list's share of the width; the map has the rest.
const LIST_SHARE: f32 = 0.42;

actions!(disk_usage, [StopOrClose, SelectPrevious, SelectNext, OpenSelected, GoUp]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", StopOrClose, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("enter", OpenSelected, Some(CONTEXT)),
        KeyBinding::new("backspace", GoUp, Some(CONTEXT)),
    ]);
}

impl Commander {
    /// The cursor's folder, else the panel's, on this computer.
    pub(crate) fn disk_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panels[self.active].tabs.current();
        if panel.remote().is_some() || panel.in_archive() || panel.is_found() {
            return window.push_notification(Notification::warning(t!("usage.error.local_only")), cx);
        }
        let root = match panel.current_entry().filter(|entry| entry.is_dir && !entry.is_parent()) {
            Some(entry) => panel.folder().join(&entry.name),
            None => panel.folder().to_owned(),
        };
        let main = window.bounds();
        let size = size(px(1000.), px(680.)).min(&main.size);
        let origin = main.origin + point((main.size.width - size.width) / 2., (main.size.height - size.height) / 2.);
        let over = crate::Over::at(WindowBounds::Windowed(Bounds { origin, size }), window, cx);
        let name = root.file_name().map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned());
        let options = crate::over_main_window(t!("usage.title", folder = name), over, cx);
        let main = window.window_handle();
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            crate::menus::lend(window, main, cx);
            cx.new(|cx| DiskUsage::new(root, window, cx))
        });
        if let Err(err) = opened {
            window.push_notification(Notification::error(err.to_string()), cx);
        }
    }

    /// A scan's folder sizes in the Size column of the panels showing its folders, until they move.
    fn take_sizes(&mut self, usage: &Usage, cx: &mut Context<Self>) {
        for side in &mut self.panels {
            let panel = side.tabs.current_mut();
            if panel.remote().is_some() || panel.in_archive() || panel.is_found() {
                continue;
            }
            let Some(at) = usage.find(panel.folder()) else { continue };
            for &id in &usage.folders[at].folders {
                panel.set_measured(usage.folders[id].name.clone(), usage.folders[id].bytes);
            }
        }
        cx.notify();
    }
}

struct DiskUsage {
    root: PathBuf,
    /// While scanning: its stop and what it met so far.
    scanning: Option<(Arc<AtomicBool>, Arc<Counted>)>,
    usage: Option<Arc<Usage>>,
    error: Option<String>,
    /// The folder shown, its rows, and the one chosen.
    at: usize,
    rows: Vec<Row>,
    selected: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

impl DiskUsage {
    fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { root, scanning: None, usage: None, error: None, at: 0, rows: Vec::new(), selected: 0, scroll: UniformListScrollHandle::new(), focus: cx.focus_handle() };
        this.scan(window, cx);
        window.focus(&this.focus, cx);
        this
    }

    fn scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scanning.is_some() {
            return;
        }
        let (stop, counted) = (Arc::new(AtomicBool::new(false)), Arc::new(Counted::default()));
        self.scanning = Some((stop.clone(), counted.clone()));
        self.error = None;
        let root = self.root.clone();
        let scanned = cx.background_executor().spawn(async move { usage::scan(&root, &stop, &counted) });
        cx.spawn_in(window, async move |this, cx| {
            let mut scanned = std::pin::pin!(scanned);
            // Its counts shown meanwhile.
            let found = loop {
                let tick = cx.background_executor().timer(Duration::from_millis(200));
                match futures::future::select(scanned, std::pin::pin!(tick)).await {
                    futures::future::Either::Left((found, _)) => break found,
                    futures::future::Either::Right((_, pending)) => {
                        scanned = pending;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }
            };
            let _ = this.update(cx, |this, cx| this.scanned(found, cx));
        })
        .detach();
        cx.notify();
    }

    fn scanned(&mut self, found: std::io::Result<Usage>, cx: &mut Context<Self>) {
        self.scanning = None;
        match found {
            Ok(usage) => {
                let usage = Arc::new(usage);
                if let Some(MainWindow(_, commander)) = cx.try_global::<MainWindow>().cloned() {
                    let _ = commander.update(cx, |this, cx| this.take_sizes(&usage, cx));
                }
                self.usage = Some(usage);
                self.enter(0, None, cx);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => self.error = Some(t!("usage.stopped")),
            Err(err) => self.error = Some(t!("usage.error.scan", err = err)),
        }
        cx.notify();
    }

    /// Shows the folder `id`, the row of `from` chosen (the folder gone up from), else the first.
    fn enter(&mut self, id: usize, from: Option<usize>, cx: &mut Context<Self>) {
        let Some(usage) = &self.usage else { return };
        self.at = id;
        self.rows = usage.rows(id);
        self.selected = from.and_then(|from| self.rows.iter().position(|row| row.item == Item::Folder(from))).unwrap_or(0);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        cx.notify();
    }

    fn go_up(&mut self, cx: &mut Context<Self>) {
        let parent = self.usage.as_ref().and_then(|usage| usage.folders[self.at].parent);
        if let Some(parent) = parent {
            self.enter(parent, Some(self.at), cx);
        }
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if row < self.rows.len() {
            self.selected = row;
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// A folder opens here; a file is shown in the panel.
    fn open(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(row).map(|row| row.item.clone()) {
            Some(Item::Folder(id)) => self.enter(id, None, cx),
            Some(_) => self.show_in_panel(window, cx),
            None => {}
        }
    }

    /// The chosen file or folder under the cursor in the active panel, the main window in front.
    fn show_in_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(usage) = &self.usage else { return };
        let folder = usage.path(self.at);
        let path = match self.rows.get(self.selected).map(|row| &row.item) {
            Some(Item::Folder(id)) => usage.path(*id),
            Some(Item::File(name)) => folder.join(name),
            Some(Item::Others(_)) | None => folder,
        };
        let Some(MainWindow(main, commander)) = cx.try_global::<MainWindow>().cloned() else { return };
        let _ = main.update(cx, |_, main, cx| {
            main.activate_window();
            commander.update(cx, |this, cx| this.navigate(move |panel| panel.go_to_file(&path, None), main, cx))
        });
        let _ = window;
    }

    fn stop_or_close(&mut self, window: &mut Window) {
        match &self.scanning {
            Some((stop, _)) => stop.store(true, Ordering::Relaxed),
            None => window.remove_window(),
        }
    }

    /// A row's name: a file's or folder's, or how many other files.
    fn name(&self, row: &Row) -> String {
        match (&row.item, &self.usage) {
            (Item::Folder(id), Some(usage)) => usage.folders[*id].name.to_string_lossy().into_owned(),
            (Item::File(name), _) => name.to_string_lossy().into_owned(),
            (Item::Others(count), _) => t!("usage.others", count = grouped(*count)),
            (Item::Folder(_), None) => String::new(),
        }
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let row = &self.rows[ix];
        let total = self.usage.as_ref().map_or(0, |usage| usage.folders[self.at].bytes);
        let share = if total > 0 { row.bytes as f32 / total as f32 } else { 0. };
        let dark = theme.mode.is_dark();
        let name = self.name(row);
        let icon = match &row.item {
            Item::Others(_) => Icon::new(Lucide::Files).size(px(16.)).text_color(theme.muted_foreground).into_any_element(),
            item => {
                let icon = sc_core::icons::material().icon(&name, matches!(item, Item::Folder(_)), !dark);
                img(crate::material_icon(icon, dark)).size(px(16.)).flex_none().into_any_element()
            }
        };
        let selected = ix == self.selected;
        h_flex()
            .id(("usage-row", ix))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_2()
            .gap_2()
            .rounded(theme.radius)
            .when(selected, |el| el.bg(theme.list_active))
            .when(!selected, |el| el.hover(|style| style.bg(theme.list_hover)))
            .child(icon)
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(div().w(px(64.)).flex_none().h(px(6.)).rounded_full().bg(theme.muted).child(div().h_full().rounded_full().bg(colour(row, ix, cx)).w(relative(share.clamp(0., 1.)))))
            .child(div().w(px(44.)).flex_none().text_right().text_color(if selected { theme.foreground } else { theme.muted_foreground }).child(format!("{:.0}%", share * 100.)))
            .child(div().w(px(80.)).flex_none().text_right().child(human_size(row.bytes)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(ix, cx);
                if event.click_count() > 1 {
                    this.open(ix, window, cx);
                }
            }))
    }

    /// The rows as a map; `size` is about the map's, for the blocks' shapes, which then fill it whatever it is.
    fn render_map(&self, size: Size<Pixels>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (width, height) = (f32::from(size.width).max(1.), f32::from(size.height).max(1.));
        let rects = usage::treemap(&self.rows.iter().map(|row| row.bytes).collect::<Vec<_>>(), width, height);
        let blocks: Vec<AnyElement> = self
            .rows
            .iter()
            .zip(rects)
            .enumerate()
            .filter(|(_, (_, rect))| rect[2] >= 1. && rect[3] >= 1.)
            .map(|(ix, (row, [x, y, w, h]))| {
                let label = (w > 48. && h > 20.).then(|| {
                    v_flex()
                        .p_1()
                        .overflow_hidden()
                        .child(div().truncate().text_xs().child(self.name(row)))
                        .when(h > 36., |el| el.child(div().truncate().text_xs().text_color(theme.muted_foreground).child(human_size(row.bytes))))
                });
                div()
                    .id(("usage-block", ix))
                    .absolute()
                    .left(relative(x / width))
                    .top(relative(y / height))
                    .w(relative(w / width))
                    .h(relative(h / height))
                    .bg(colour(row, ix, cx))
                    .border_1()
                    .border_color(if ix == self.selected { theme.foreground } else { theme.background })
                    .overflow_hidden()
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.85))
                    .children(label)
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.select(ix, cx);
                        if event.click_count() > 1 {
                            this.open(ix, window, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        div().relative().size_full().children(blocks)
    }
}

/// A folder's colour by its place, a file's grey, the other files' lighter.
fn colour(row: &Row, ix: usize, cx: &App) -> Hsla {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    match row.item {
        Item::Folder(_) => hsla((0.58 + ix as f32 * 0.137) % 1., 0.45, if dark { 0.36 } else { 0.74 }, 1.),
        Item::File(_) => hsla(0., 0., if dark { 0.30 } else { 0.82 }, 1.),
        Item::Others(_) => hsla(0., 0., if dark { 0.24 } else { 0.9 }, 1.),
    }
}

impl Render for DiskUsage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = t!("usage.title", folder = self.root.file_name().map_or_else(|| self.root.display().to_string(), |name| name.to_string_lossy().into_owned()));
        let header = crate::header::window_bar(title, window, cx);
        let theme = cx.theme().clone();
        let usage = self.usage.clone();
        let folder = usage.as_ref().map_or_else(|| self.root.clone(), |usage| usage.path(self.at));
        let at_root = usage.as_ref().is_none_or(|usage| usage.folders[self.at].parent.is_none());
        let totals = usage.as_ref().map(|usage| {
            let folder = &usage.folders[self.at];
            t!("usage.total", size = human_size(folder.bytes), files = grouped(folder.files))
        });
        let unreadable = usage.as_ref().map_or(0, |usage| usage.folders.iter().filter(|folder| folder.unreadable).count());
        let bar = h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .child(Button::new("usage-up").small().ghost().icon(Icon::new(Lucide::ArrowUp)).tooltip(t!("usage.up")).disabled(at_root).on_click(cx.listener(|this, _, _, cx| this.go_up(cx))))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis_start().child(folder.display().to_string()))
            .children(totals.map(|totals| div().flex_none().text_color(theme.muted_foreground).child(totals)))
            .child(Button::new("usage-show").small().label(t!("usage.show_in_panel")).disabled(usage.is_none()).on_click(cx.listener(|this, _, window, cx| this.show_in_panel(window, cx))))
            .child(match self.scanning.is_some() {
                true => Button::new("usage-stop").small().label(t!("usage.stop")).on_click(cx.listener(|this, _, window, _| this.stop_or_close(window))),
                false => Button::new("usage-rescan").small().icon(Icon::new(Lucide::RotateCcw)).tooltip(t!("usage.rescan")).on_click(cx.listener(|this, _, window, cx| this.scan(window, cx))),
            });
        let body = match (&self.scanning, &self.error, &usage) {
            (Some((_, counted)), _, _) => {
                let text = t!("usage.counting", files = grouped(counted.files.load(Ordering::Relaxed)), size = human_size(counted.bytes.load(Ordering::Relaxed)));
                v_flex().flex_1().items_center().justify_center().text_color(theme.muted_foreground).child(text).into_any_element()
            }
            (None, Some(error), _) => v_flex().flex_1().items_center().justify_center().text_color(theme.muted_foreground).child(error.clone()).into_any_element(),
            (None, None, Some(_)) => {
                let list = uniform_list("usage-rows", self.rows.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.map(|row| this.render_row(row, cx)).collect()))
                    .track_scroll(&self.scroll)
                    .flex_1();
                // About the map's size: the window's, less the list and the bars.
                let viewport = window.viewport_size();
                let map_size = size(viewport.width * (1. - LIST_SHARE) - px(36.), viewport.height - px(110.));
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pb_3()
                    .gap_3()
                    .child(v_flex().w(relative(LIST_SHARE)).flex_none().h_full().child(list))
                    .child(div().flex_1().h_full().rounded(theme.radius).overflow_hidden().child(self.render_map(map_size, cx)))
                    .into_any_element()
            }
            (None, None, None) => div().flex_1().into_any_element(),
        };
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_sm()
            .children(header)
            .on_action(cx.listener(|this, _: &StopOrClose, window, _| this.stop_or_close(window)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.select(this.selected.saturating_sub(1), cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)))
            .on_action(cx.listener(|this, _: &OpenSelected, window, cx| this.open(this.selected, window, cx)))
            .on_action(cx.listener(|this, _: &GoUp, _, cx| this.go_up(cx)))
            .child(bar)
            .child(body)
            .when(unreadable > 0, |el| el.child(div().px_3().pb_2().text_color(theme.warning).child(t!("usage.unreadable", count = unreadable))))
    }
}
