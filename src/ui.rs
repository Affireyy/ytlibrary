use crate::downloader::{self, Job, JobState, SharedJobs, Task};
use crate::library::{self, human_duration, human_size, Video};
use crate::settings::{Quality, Settings};
use eframe::egui::{
    self, text::LayoutJob, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin,
    Rect, RichText, Sense, Stroke, StrokeKind, TextFormat, Ui, Vec2,
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
    time::Duration,
};

const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);
const DANGER: Color32 = Color32::from_rgb(255, 69, 58);
const SUCCESS: Color32 = Color32::from_rgb(48, 209, 88);

#[derive(Clone, PartialEq)]
enum View {
    All,
    Creator(String),
    Downloads,
    Settings,
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Newest,
    Oldest,
    Title,
    Largest,
}

impl Sort {
    const ALL: [Sort; 4] = [Sort::Newest, Sort::Oldest, Sort::Title, Sort::Largest];
    fn label(self) -> &'static str {
        match self {
            Sort::Newest => "Newest first",
            Sort::Oldest => "Oldest first",
            Sort::Title => "Title A–Z",
            Sort::Largest => "Largest first",
        }
    }
}

pub struct App {
    settings: Settings,
    saved_settings: Settings,

    videos: Vec<Video>,
    scan_result: Arc<Mutex<Option<Vec<Video>>>>,
    scanning: Arc<AtomicBool>,
    rescan: Arc<AtomicBool>,

    jobs: SharedJobs,
    tx: Sender<Task>,
    next_id: u64,

    view: View,
    url_input: String,
    search: String,
    sort: Sort,
    pending_delete: Option<Video>,
    delete_error: Option<String>,

    ytdlp_check: Arc<Mutex<Option<Result<String, String>>>>,
}

// ───────────────────────────── setup ─────────────────────────────

/// Bundle JetBrains Mono (SIL OFL, see assets/OFL.txt) and use it for all text.
/// egui's built-in fonts stay behind it as fallbacks for any missing glyphs.
fn install_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "jb-mono".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/JetBrainsMono-Regular.ttf"))),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.entry(family).or_default().insert(0, "jb-mono".into());
    }
    ctx.set_fonts(fonts);
}

fn apply_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        use egui::TextStyle::*;
        style.text_styles.insert(Heading, FontId::proportional(23.0));
        style.text_styles.insert(Body, FontId::proportional(13.0));
        style.text_styles.insert(Button, FontId::proportional(13.0));
        style.text_styles.insert(Small, FontId::proportional(11.0));

        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(14.0, 7.0);

        let r = CornerRadius::same(9);
        let w = &mut style.visuals.widgets;
        w.noninteractive.corner_radius = r;
        w.inactive.corner_radius = r;
        w.hovered.corner_radius = r;
        w.active.corner_radius = r;
        w.open.corner_radius = r;
        style.visuals.window_corner_radius = CornerRadius::same(14);
        style.visuals.menu_corner_radius = CornerRadius::same(10);
        style.visuals.selection.bg_fill = ACCENT;
        style.visuals.hyperlink_color = ACCENT;
    });
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        install_fonts(&cc.egui_ctx);
        apply_style(&cc.egui_ctx);

        let settings = Settings::load();
        let jobs: SharedJobs = Arc::new(Mutex::new(Vec::new()));
        let rescan = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        downloader::spawn_worker(rx, jobs.clone(), cc.egui_ctx.clone(), rescan.clone());

        let app = Self {
            saved_settings: settings.clone(),
            settings,
            videos: Vec::new(),
            scan_result: Arc::new(Mutex::new(None)),
            scanning: Arc::new(AtomicBool::new(false)),
            rescan,
            jobs,
            tx,
            next_id: 1,
            view: View::All,
            url_input: String::new(),
            search: String::new(),
            sort: Sort::Newest,
            pending_delete: None,
            delete_error: None,
            ytdlp_check: Arc::new(Mutex::new(None)),
        };
        app.start_scan(&cc.egui_ctx);
        app.start_ytdlp_check(&cc.egui_ctx);
        app
    }

    fn start_scan(&self, ctx: &egui::Context) {
        if self.scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        let root = self.settings.library_dir.clone();
        let out = self.scan_result.clone();
        let flag = self.scanning.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let videos = library::scan_library(&root);
            *out.lock().unwrap() = Some(videos);
            flag.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    fn start_ytdlp_check(&self, ctx: &egui::Context) {
        let path = self.settings.ytdlp_path.clone();
        let out = self.ytdlp_check.clone();
        let ctx = ctx.clone();
        *out.lock().unwrap() = None;
        std::thread::spawn(move || {
            let r = downloader::check_ytdlp(&path);
            *out.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
    }

    fn enqueue_urls(&mut self) {
        let urls: Vec<String> = self
            .url_input
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if urls.is_empty() {
            return;
        }
        for url in urls {
            let id = self.next_id;
            self.next_id += 1;
            self.jobs.lock().unwrap().push(Job::new(id, url.clone()));
            let _ = self.tx.send(Task {
                id,
                url,
                settings: self.settings.clone(),
            });
        }
        self.url_input.clear();
        self.view = View::Downloads;
    }

    fn active_jobs(&self) -> usize {
        self.jobs
            .lock()
            .map(|l| l.iter().filter(|j| j.state.is_active()).count())
            .unwrap_or(0)
    }

    fn filtered_videos(&self) -> Vec<&Video> {
        let q = self.search.trim().to_lowercase();
        let mut list: Vec<&Video> = self
            .videos
            .iter()
            .filter(|v| match &self.view {
                View::Creator(c) => &v.creator == c,
                _ => true,
            })
            .filter(|v| {
                q.is_empty()
                    || v.title.to_lowercase().contains(&q)
                    || v.creator.to_lowercase().contains(&q)
            })
            .collect();
        match self.sort {
            Sort::Newest => list.sort_by(|a, b| b.modified.cmp(&a.modified)),
            Sort::Oldest => list.sort_by(|a, b| a.modified.cmp(&b.modified)),
            Sort::Title => list.sort_by_key(|v| v.title.to_lowercase()),
            Sort::Largest => list.sort_by(|a, b| b.size.cmp(&a.size)),
        }
        list
    }
}

// ───────────────────────────── theme helpers ─────────────────────────────

fn page_bg(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(28, 28, 31) } else { Color32::from_rgb(247, 247, 249) }
}
fn sidebar_bg(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(38, 38, 43) } else { Color32::from_rgb(236, 236, 241) }
}
fn card_bg(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(42, 42, 47) } else { Color32::WHITE }
}
fn card_border(dark: bool, hovered: bool) -> Stroke {
    match (dark, hovered) {
        (_, true) => Stroke::new(1.5, ACCENT),
        (true, false) => Stroke::new(1.0, Color32::from_white_alpha(14)),
        (false, false) => Stroke::new(1.0, Color32::from_black_alpha(18)),
    }
}
fn muted(ui: &Ui) -> Color32 {
    ui.visuals().text_color().gamma_multiply(0.6)
}

fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, max_w: f32, rows: usize) -> Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat { font_id: font, color, ..Default::default() },
    );
    job.wrap.max_width = max_w;
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = true;
    ui.painter().layout_job(job)
}

fn accent_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
            .fill(ACCENT)
            .corner_radius(CornerRadius::same(9))
            .min_size(Vec2::new(110.0, 34.0)),
    )
}

// ───────────────────────────── sidebar ─────────────────────────────

fn sidebar_item(ui: &mut Ui, label: &str, badge: Option<String>, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    if selected {
        ui.painter().rect_filled(rect, CornerRadius::same(8), ACCENT);
    } else if resp.hovered() {
        let c = if ui.visuals().dark_mode {
            Color32::from_white_alpha(14)
        } else {
            Color32::from_black_alpha(12)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), c);
    }
    let fg = if selected { Color32::WHITE } else { ui.visuals().text_color() };
    let mut text_w = rect.width() - 24.0;

    if let Some(b) = badge {
        let g = ui.painter().layout_no_wrap(b, FontId::proportional(12.0), if selected { Color32::WHITE } else { muted(ui) });
        let pos = egui::pos2(rect.right() - 12.0 - g.size().x, rect.center().y - g.size().y / 2.0);
        text_w -= g.size().x + 8.0;
        ui.painter().galley(pos, g, fg);
    }
    let g = one_line(ui, label, FontId::proportional(13.0), fg, text_w, 1);
    let pos = egui::pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0);
    ui.painter().galley(pos, g, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn section_label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text.to_uppercase()).size(11.0).strong().color(muted(ui)));
}

// ───────────────────────────── cards ─────────────────────────────

fn draw_play_glyph(ui: &Ui, center: egui::Pos2, r: f32, color: Color32) {
    let pts = vec![
        egui::pos2(center.x - r * 0.35, center.y - r * 0.5),
        egui::pos2(center.x - r * 0.35, center.y + r * 0.5),
        egui::pos2(center.x + r * 0.55, center.y),
    ];
    ui.painter().add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn file_uri(p: &std::path::Path) -> String {
    format!("file://{}", p.to_string_lossy().replace('\\', "/"))
}

fn video_card(ui: &mut Ui, v: &Video, w: f32, dark: bool) -> egui::Response {
    let thumb_h = (w * 9.0 / 16.0).round();
    let text_h = 66.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, thumb_h + text_h), Sense::click());
    let hovered = resp.hovered();
    let radius = 12u8;

    ui.painter().rect_filled(rect, CornerRadius::same(radius), card_bg(dark));

    // thumbnail
    let thumb_rect = Rect::from_min_size(rect.min, Vec2::new(w, thumb_h));
    let top_round = CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 };
    ui.painter().rect_filled(
        thumb_rect,
        top_round,
        if dark { Color32::from_rgb(24, 24, 27) } else { Color32::from_rgb(226, 226, 232) },
    );
    match &v.thumb {
        Some(t) => {
            egui::Image::new(file_uri(t))
                .fit_to_exact_size(thumb_rect.size())
                .maintain_aspect_ratio(false)
                .corner_radius(top_round)
                .paint_at(ui, thumb_rect);
        }
        None => draw_play_glyph(ui, thumb_rect.center(), 22.0, Color32::from_gray(140)),
    }

    // hover play button
    if hovered {
        ui.painter().rect_filled(thumb_rect, top_round, Color32::from_black_alpha(70));
        ui.painter().circle_filled(thumb_rect.center(), 26.0, Color32::from_white_alpha(235));
        draw_play_glyph(ui, thumb_rect.center(), 22.0, Color32::from_rgb(30, 30, 33));
    }

    // duration badge
    if let Some(d) = v.duration {
        let g = ui.painter().layout_no_wrap(human_duration(d), FontId::proportional(10.5), Color32::WHITE);
        let pad = Vec2::new(6.0, 3.0);
        let size = g.size() + pad * 2.0;
        let r = Rect::from_min_size(thumb_rect.right_bottom() - size - Vec2::splat(8.0), size);
        ui.painter().rect_filled(r, CornerRadius::same(6), Color32::from_black_alpha(185));
        ui.painter().galley(r.min + pad, g, Color32::WHITE);
    }

    // text
    let tx = rect.left() + 12.0;
    let tw = w - 24.0;
    let text_col = ui.visuals().text_color();
    let title = one_line(ui, &v.title, FontId::proportional(12.5), text_col, tw, 2);
    let title_h = title.size().y;
    ui.painter().galley(egui::pos2(tx, thumb_rect.bottom() + 9.0), title, text_col);

    let sub = format!("{} · {}", v.creator, human_size(v.size));
    let sub_g = one_line(ui, &sub, FontId::proportional(11.0), muted(ui), tw, 1);
    ui.painter().galley(egui::pos2(tx, thumb_rect.bottom() + 11.0 + title_h.max(34.0) - 2.0 + 4.0 - 4.0), sub_g, muted(ui));

    ui.painter().rect_stroke(rect, CornerRadius::same(radius), card_border(dark, hovered), StrokeKind::Inside);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ───────────────────────────── views ─────────────────────────────

impl App {
    fn ui_sidebar(&mut self, ui: &mut Ui) {
        if cfg!(target_os = "macos") {
            ui.add_space(22.0); // room for the traffic-light buttons
        }
        ui.label(RichText::new("YT Library").size(18.0).strong());
        ui.add_space(4.0);

        let mut creators: BTreeMap<String, usize> = BTreeMap::new();
        for v in &self.videos {
            *creators.entry(v.creator.clone()).or_default() += 1;
        }

        if sidebar_item(ui, "All Videos", Some(self.videos.len().to_string()), self.view == View::All).clicked() {
            self.view = View::All;
        }
        let active = self.active_jobs();
        if sidebar_item(
            ui,
            "Downloads",
            (active > 0).then(|| active.to_string()),
            self.view == View::Downloads,
        )
        .clicked()
        {
            self.view = View::Downloads;
        }

        section_label(ui, "Creators");
        let avail = ui.available_height() - 44.0;
        egui::ScrollArea::vertical()
            .max_height(avail.max(60.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                if creators.is_empty() {
                    ui.label(RichText::new("Nothing here yet").color(muted(ui)));
                }
                for (name, count) in &creators {
                    let sel = matches!(&self.view, View::Creator(c) if c == name);
                    if sidebar_item(ui, name, Some(count.to_string()), sel).clicked() {
                        self.view = View::Creator(name.clone());
                    }
                }
            });

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if sidebar_item(ui, "Settings", None, self.view == View::Settings).clicked() {
                self.view = View::Settings;
            }
        });
    }

    fn ui_download_bar(&mut self, ui: &mut Ui) {
        let mut submit = false;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 126.0).max(100.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.url_input)
                    .hint_text("Paste a YouTube link (or several, separated by spaces)…")
                    .desired_width(w)
                    .margin(Margin::symmetric(12, 9)),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if accent_button(ui, "Download").clicked() {
                submit = true;
            }
        });
        if submit {
            self.enqueue_urls();
        }
    }

    fn ui_library(&mut self, ui: &mut Ui) {
        let dark = ui.visuals().dark_mode;
        let title = match &self.view {
            View::Creator(c) => c.clone(),
            _ => "All Videos".to_string(),
        };

        ui.horizontal(|ui| {
            ui.heading(title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    self.rescan.store(true, Ordering::Relaxed);
                }
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(self.sort.label())
                    .show_ui(ui, |ui| {
                        for s in Sort::ALL {
                            ui.selectable_value(&mut self.sort, s, s.label());
                        }
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search")
                        .desired_width(190.0)
                        .margin(Margin::symmetric(10, 6)),
                );
            });
        });

        self.ui_download_bar(ui);
        ui.add_space(4.0);

        let videos: Vec<Video> = self.filtered_videos().into_iter().cloned().collect();
        if videos.is_empty() {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                let msg = if self.videos.is_empty() {
                    "Your library is empty"
                } else {
                    "No matches"
                };
                ui.label(RichText::new(msg).size(20.0).strong());
                ui.label(
                    RichText::new(if self.videos.is_empty() {
                        "Paste a YouTube link above — videos are filed into a folder per creator."
                    } else {
                        "Try a different search."
                    })
                    .color(muted(ui)),
                );
            });
            return;
        }

        let gap = 16.0;
        let min_card = 250.0;
        let mut to_play = None;
        let mut to_folder = None;
        let mut to_delete = None;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let avail = ui.available_width();
            let cols = (((avail + gap) / (min_card + gap)).floor() as usize).max(1);
            let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
            ui.spacing_mut().item_spacing = Vec2::splat(gap);

            for row in videos.chunks(cols) {
                ui.horizontal(|ui| {
                    for v in row {
                        let resp = video_card(ui, v, card_w, dark);
                        if resp.clicked() {
                            to_play = Some(v.path.clone());
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Play").clicked() {
                                to_play = Some(v.path.clone());
                                ui.close();
                            }
                            if ui.button("Show in folder").clicked() {
                                to_folder = v.path.parent().map(|p| p.to_path_buf());
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(RichText::new("Delete…").color(DANGER)).clicked() {
                                to_delete = Some(v.clone());
                                ui.close();
                            }
                        });
                    }
                });
            }
            ui.add_space(20.0);
        });

        if let Some(p) = to_play {
            let _ = open::that_detached(p);
        }
        if let Some(p) = to_folder {
            let _ = open::that_detached(p);
        }
        if let Some(v) = to_delete {
            self.pending_delete = Some(v);
        }
    }

    fn ui_downloads(&mut self, ui: &mut Ui) {
        let dark = ui.visuals().dark_mode;
        ui.horizontal(|ui| {
            ui.heading("Downloads");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Clear finished").clicked() {
                    self.jobs.lock().unwrap().retain(|j| j.state.is_active());
                }
            });
        });
        self.ui_download_bar(ui);
        ui.add_space(4.0);

        let jobs: Vec<Job> = self.jobs.lock().unwrap().clone();
        if jobs.is_empty() {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("No downloads").size(20.0).strong());
                ui.label(RichText::new("Links you paste show up here with live progress.").color(muted(ui)));
            });
            return;
        }

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for j in jobs.iter().rev() {
                Frame::new()
                    .fill(card_bg(dark))
                    .stroke(card_border(dark, false))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let name = if j.title.is_empty() { j.url.clone() } else { j.title.clone() };
                            let g = one_line(ui, &name, FontId::proportional(13.5), ui.visuals().text_color(), ui.available_width() - 90.0, 1);
                            ui.label(RichText::new(g.text()).strong().size(13.5));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if j.state.is_active() && ui.small_button("Cancel").clicked() {
                                    j.cancel.store(true, Ordering::Relaxed);
                                }
                            });
                        });

                        let (status, color) = match &j.state {
                            JobState::Queued => ("Queued".to_string(), muted(ui)),
                            JobState::Downloading => {
                                let mut s = format!("{:.0}%", j.percent * 100.0);
                                if !j.speed.is_empty() { s += &format!("  ·  {}", j.speed); }
                                if !j.eta.is_empty() && j.eta != "Unknown" { s += &format!("  ·  {} left", j.eta); }
                                (s, ACCENT)
                            }
                            JobState::Processing => ("Processing…".to_string(), ACCENT),
                            JobState::Done => ("Saved to library".to_string(), SUCCESS),
                            JobState::Failed(e) => (e.clone(), DANGER),
                            JobState::Cancelled => ("Cancelled".to_string(), muted(ui)),
                        };
                        if j.state.is_active() {
                            ui.add(
                                egui::ProgressBar::new(if j.state == JobState::Queued { 0.0 } else { j.percent })
                                    .fill(ACCENT)
                                    .corner_radius(CornerRadius::same(4))
                                    .desired_height(8.0),
                            );
                        }
                        ui.label(RichText::new(status).color(color).size(13.0));
                    });
                ui.add_space(2.0);
            }
        });
    }

    fn ui_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.heading("Settings");
        ui.add_space(6.0);
        let dark = ui.visuals().dark_mode;

        Frame::new()
            .fill(card_bg(dark))
            .stroke(card_border(dark, false))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                ui.label(RichText::new("Library folder").strong());
                ui.label(RichText::new("Videos are saved as  <folder> / <creator> / <title>").color(muted(ui)).size(12.5));
                ui.horizontal(|ui| {
                    let mut text = self.settings.library_dir.to_string_lossy().to_string();
                    let w = (ui.available_width() - 100.0).max(100.0);
                    if ui
                        .add(egui::TextEdit::singleline(&mut text).desired_width(w).margin(Margin::symmetric(10, 7)))
                        .changed()
                    {
                        self.settings.library_dir = text.into();
                    }
                    if ui.button("Browse…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_directory(&self.settings.library_dir).pick_folder() {
                            self.settings.library_dir = p;
                            self.rescan.store(true, Ordering::Relaxed);
                        }
                    }
                });

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                ui.label(RichText::new("yt-dlp").strong());
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 100.0).max(100.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.ytdlp_path)
                            .desired_width(w)
                            .margin(Margin::symmetric(10, 7)),
                    );
                    if ui.button("Check").clicked() {
                        self.start_ytdlp_check(ctx);
                    }
                });
                match self.ytdlp_check.lock().unwrap().clone() {
                    Some(Ok(v)) => { ui.label(RichText::new(format!("Found yt-dlp {v}")).color(SUCCESS)); }
                    Some(Err(e)) => { ui.label(RichText::new(format!("{e} — install yt-dlp and ffmpeg, or point to the binary")).color(DANGER)); }
                    None => { ui.label(RichText::new("Checking…").color(muted(ui))); }
                }
                ui.label(RichText::new("ffmpeg must also be installed (used for merging video + audio and thumbnails).").color(muted(ui)).size(12.5));

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                ui.label(RichText::new("Download quality").strong());
                egui::ComboBox::from_id_salt("quality")
                    .selected_text(self.settings.quality.label())
                    .show_ui(ui, |ui| {
                        for q in Quality::ALL {
                            ui.selectable_value(&mut self.settings.quality, q, q.label());
                        }
                    });
                ui.checkbox(&mut self.settings.download_playlists, "Download the whole playlist when a link contains one");
            });
    }
}

// ───────────────────────────── main loop ─────────────────────────────

impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        let ctx = &ctx;
        // pick up scan results
        if let Some(v) = self.scan_result.lock().unwrap().take() {
            self.videos = v;
            if let View::Creator(c) = &self.view {
                if !self.videos.iter().any(|v| &v.creator == c) {
                    self.view = View::All;
                }
            }
        }
        if self.rescan.swap(false, Ordering::Relaxed) {
            self.start_scan(ctx);
        }
        // persist settings when they change
        if self.settings != self.saved_settings {
            if self.settings.library_dir != self.saved_settings.library_dir {
                self.rescan.store(true, Ordering::Relaxed);
            }
            self.settings.save();
            self.saved_settings = self.settings.clone();
        }
        if self.active_jobs() > 0 || self.scanning.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        let dark = ctx.global_style().visuals.dark_mode;

        egui::Panel::left("sidebar")
            .exact_size(236.0)
            .resizable(false)
            .frame(Frame::new().fill(sidebar_bg(dark)).inner_margin(Margin::symmetric(12, 14)))
            .show(root, |ui| self.ui_sidebar(ui));

        egui::CentralPanel::default()
            .frame(Frame::new().fill(page_bg(dark)).inner_margin(Margin::symmetric(24, 20)))
            .show(root, |ui| match self.view.clone() {
                View::Downloads => self.ui_downloads(ui),
                View::Settings => self.ui_settings(ui, ctx),
                _ => self.ui_library(ui),
            });

        // delete confirmation
        if let Some(v) = self.pending_delete.clone() {
            let mut close = false;
            egui::Window::new("Delete video?")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(360.0);
                    ui.label(format!("“{}” and its thumbnail will be permanently deleted from disk.", v.title));
                    if let Some(e) = &self.delete_error {
                        ui.colored_label(DANGER, e);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("Delete").color(Color32::WHITE).strong()).fill(DANGER))
                            .clicked()
                        {
                            match library::delete_video(&v) {
                                Ok(()) => {
                                    self.delete_error = None;
                                    self.rescan.store(true, Ordering::Relaxed);
                                    close = true;
                                }
                                Err(e) => self.delete_error = Some(e.to_string()),
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            self.delete_error = None;
                            close = true;
                        }
                    });
                });
            if close {
                self.pending_delete = None;
            }
        }
    }
}
