#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

mod convert;

use convert::{Done, FORMATS, Handle, ILLEGAL, Info, Quality, Settings};
use eframe::egui::{self, Align, Button, Checkbox, Color32, ComboBox, Layout, ProgressBar, RichText, TextEdit, vec2};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::Instant,
};

const KEEPS_FILES: &str = "Only clears it from this list. No video is deleted.";
const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);
/// A file for the reader thread, and where to put what it finds.
type ToRead = (PathBuf, Arc<OnceLock<Info>>, Arc<Mutex<State>>);
/// Only for the file picker and for dropped folders. A dropped file may have any extension.
#[rustfmt::skip]
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "wmv", "m4v", "flv", "ts", "mts", "m2ts", "mpg", "mpeg", "vob", "3gp", "3g2",
    "ogv", "gif", "asf", "f4v", "divx", "mxf", "rm", "rmvb", "dv", "y4m",
];
const QUALITIES: &[(Quality, &str, &str)] = &[
    (
        Quality::Original,
        "Same as original",
        "Copies the video without any loss when the new format allows it, which takes seconds. Otherwise it is rebuilt at high quality.",
    ),
    (
        Quality::High,
        "High",
        "Always rebuilds the video. Looks the same as the original. Pick this if a converted video does not play somewhere.",
    ),
    (Quality::Medium, "Medium", "Smaller file. The difference is hard to see. Good for sharing."),
    (Quality::Small, "Small file", "Smallest file, visibly softer. Good for sending in chats and email."),
];

enum State {
    Reading,
    Ready,
    Waiting,
    Running { since: Instant, progress: f32 },
    Done(Done),
    Failed(String),
    Stopped,
}

struct Item {
    src: PathBuf,
    name: String,
    bytes: u64,
    info: Arc<OnceLock<Info>>,
    state: Arc<Mutex<State>>,
}

struct App {
    items: Vec<Item>,
    settings: Settings,
    /// None = next to the original video.
    folder: Option<PathBuf>,
    current: Option<(Arc<Handle>, JoinHandle<()>)>,
    was_busy: bool,
    to_read: mpsc::Sender<ToRead>,
    ffmpeg: Arc<OnceLock<bool>>,
    gpu: Arc<OnceLock<bool>>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        style(&cc.egui_ctx);
        let (ffmpeg, gpu) = (Arc::new(OnceLock::new()), Arc::new(OnceLock::new()));
        let (ctx, f, g) = (cc.egui_ctx.clone(), ffmpeg.clone(), gpu.clone());
        thread::spawn(move || {
            let _ = f.set(convert::ffmpeg_installed());
            let _ = g.set(convert::gpu_works());
            convert::smooth_on_gpu();
            ctx.request_repaint();
        });
        // One reader thread, so dropping 500 files does not start 500 processes.
        let (to_read, inbox) = mpsc::channel::<ToRead>();
        let ctx = cc.egui_ctx.clone();
        thread::spawn(move || {
            for (path, info, state) in inbox {
                *state.lock().unwrap() = match convert::probe(&path) {
                    Ok(found) => {
                        let _ = info.set(found);
                        State::Ready
                    }
                    Err(e) => State::Failed(e),
                };
                ctx.request_repaint();
            }
        });
        let mut app = App {
            items: vec![],
            settings: Settings { format: &FORMATS[0], quality: Quality::Original, gpu: false, enhance: false, smooth: false },
            folder: None,
            current: None,
            was_busy: false,
            to_read,
            ffmpeg,
            gpu,
        };
        // Files dropped on the program's icon arrive as arguments.
        app.add(std::env::args_os().skip(1).filter_map(|a| std::path::absolute(a).ok()).collect());
        app
    }

    fn add(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if path.is_dir() {
                let is_video = |p: &PathBuf| {
                    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
                    p.is_file() && VIDEO_EXTENSIONS.contains(&ext.as_str())
                };
                let inside = std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path());
                self.add(inside.filter(is_video).collect());
                continue;
            }
            if self.items.iter().any(|i| i.src == path) {
                continue;
            }
            let item = Item {
                name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                bytes: path.metadata().map_or(0, |m| m.len()),
                info: Default::default(),
                state: Arc::new(Mutex::new(State::Reading)),
                src: path,
            };
            let _ = self.to_read.send((item.src.clone(), item.info.clone(), item.state.clone()));
            self.items.push(item);
        }
    }

    fn start(&mut self, index: usize, ctx: &egui::Context) {
        let item = &self.items[index];
        let folder = self.folder.clone().unwrap_or_else(|| item.src.parent().unwrap_or(Path::new(".")).to_owned());
        let (src, name, settings) = (item.src.clone(), item.name.clone(), self.settings);
        let (info, state, ctx) = (item.info.clone(), item.state.clone(), ctx.clone());
        let handle = Arc::new(Handle::default());
        let since = Instant::now();
        *state.lock().unwrap() = State::Running { since, progress: 0.0 };
        let h = handle.clone();
        let worker = thread::spawn(move || {
            let result = convert::convert(&src, info.get().unwrap(), settings, &folder, &name, &h, |progress| {
                *state.lock().unwrap() = State::Running { since, progress };
                ctx.request_repaint();
            });
            *state.lock().unwrap() = match result {
                Ok(done) => State::Done(done),
                Err(_) if h.stopped() => State::Stopped,
                Err(e) => State::Failed(e),
            };
            ctx.request_repaint();
        });
        self.current = Some((handle, worker));
    }

    fn is_busy(&self) -> bool {
        self.items.iter().any(|i| matches!(*i.state.lock().unwrap(), State::Waiting | State::Running { .. }))
    }

    fn settings_bar(&mut self, ui: &mut egui::Ui, busy: bool) {
        // Everything here is switched off during a conversion, so say that instead of the usual reason.
        let why = |reason: &'static str| if busy { "Locked while a video is converting" } else { reason };
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Convert to");
            ComboBox::from_id_salt("format")
                .selected_text(RichText::new(self.settings.format.ext.to_uppercase()).strong())
                .width(90.0)
                .height(520.0)
                .show_ui(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0; // so all formats fit without scrolling
                    ui.spacing_mut().interact_size.y = 24.0;
                    ui.spacing_mut().button_padding.y = 1.0;
                    for audio_only in [false, true] {
                        ui.weak(if audio_only { "Sound only" } else { "Video" });
                        for f in FORMATS.iter().filter(|f| f.audio_only() == audio_only) {
                            let text = format!("{}   {}", f.ext.to_uppercase(), f.about);
                            let row = ui.selectable_label(f.ext == self.settings.format.ext, text);
                            help_beside(&row, f.help);
                            if row.clicked() {
                                self.settings.format = f;
                            }
                        }
                    }
                })
                .response
                .on_hover_text(self.settings.format.help)
                .on_disabled_hover_text(why(""))
                .labelled_by(label.id);

            ui.add_space(12.0);
            let label = ui.label("Quality");
            let current = QUALITIES.iter().find(|q| q.0 == self.settings.quality).unwrap();
            ComboBox::from_id_salt("quality")
                .selected_text(current.1)
                .width(140.0)
                .show_ui(ui, |ui| {
                    for (quality, name, about) in QUALITIES {
                        help_beside(&ui.selectable_value(&mut self.settings.quality, *quality, *name), about);
                    }
                })
                .response
                .on_hover_text(current.2)
                .on_disabled_hover_text(why(""))
                .labelled_by(label.id);

            ui.add_space(12.0);
            let gpu = self.gpu.get().copied().unwrap_or(false);
            ui.add_enabled(gpu, Checkbox::new(&mut self.settings.gpu, "Use graphics card"))
                .on_hover_text(
                    "Rebuilds the video on your graphics card. About 2 to 4 times faster, but the file is often bigger. \
                     Works for MP4, MKV, MOV, M4V, FLV, TS and 3GP. It changes nothing when the video is only copied.",
                )
                .on_disabled_hover_text(why(match self.gpu.get() {
                    None => "Checking your graphics card…",
                    _ => "No working video encoder was found on the graphics card",
                }));
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let f = self.settings.format;
            ui.add_enabled(!f.audio_only(), Checkbox::new(&mut self.settings.enhance, "Enhance picture"))
                .on_hover_text(
                    "Removes light grain and makes edges a little sharper. Colours stay the same. It cannot add detail that was \
                     never filmed, so a blurry video stays blurry. The video is always rebuilt.",
                )
                .on_disabled_hover_text(why("Only for formats with a picture"));
            ui.add_space(12.0);
            let speed = match convert::SMOOTH_ON_GPU.get() {
                Some(true) => {
                    "Allow about 2 minutes for each minute of 1080p video and 6 for 4K, or more together with Enhance picture. \
                     Ticking \"Use graphics card\" too makes it much faster."
                }
                _ => "Without a supported NVIDIA card this is slow: 10 minutes or more for each minute of video.",
            };
            ui.add_enabled(!f.audio_only() && f.ext != "gif", Checkbox::new(&mut self.settings.smooth, "Smoother motion (2x frames)"))
                .on_hover_text(format!(
                    "Doubles the frame rate, for example 25 to 50 or 30 to 60 frames per second, by making a new frame between every \
                     two real ones. The speed and length stay the same. Very fast movement can look slightly warped. Videos that \
                     already have more than 30 are left as they are. {speed}"
                ))
                .on_disabled_hover_text(why("Not available for GIF and sound-only formats"));
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Save in").on_hover_text("Where the new videos go. Your original videos are never changed or replaced.");
            match &self.folder {
                Some(folder) => ui.strong(folder.display().to_string()),
                None => ui.strong("the same folder as each video"),
            };
            if ui.button("Change…").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                self.folder = Some(folder);
            }
            if self.folder.is_some() && ui.button("Reset").clicked() {
                self.folder = None;
            }
        });
    }

    fn pick_files(&mut self) {
        let dialog = rfd::FileDialog::new().add_filter("Videos", VIDEO_EXTENSIONS).add_filter("All files", &["*"]);
        self.add(dialog.pick_files().unwrap_or_default());
    }

    /// Indexes that the Convert button would start.
    fn convertible(&self) -> Vec<usize> {
        let ok = |i: &Item| {
            matches!(*i.state.lock().unwrap(), State::Ready | State::Failed(_) | State::Stopped)
                && i.info.get().is_some_and(|info| convert::plan(info, self.settings, None, false).is_ok())
        };
        (0..self.items.len()).filter(|&i| ok(&self.items[i])).collect()
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.horizontal(|ui| {
            if ui.button("Add videos…").clicked() {
                self.pick_files();
            }
            if ui.add_enabled(!busy && !self.items.is_empty(), Button::new("Clear list")).on_hover_text(KEEPS_FILES).clicked() {
                self.items.clear();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = self.convertible();
                let text = match ready.len() {
                    0 | 1 => "Convert".to_owned(),
                    n => format!("Convert {n} videos"),
                };
                let button = Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(ACCENT);
                if ui.add_enabled(!ready.is_empty(), button.min_size(vec2(130.0, 34.0))).clicked() {
                    for i in ready {
                        *self.items[i].state.lock().unwrap() = State::Waiting;
                    }
                }
                if busy && ui.button("Stop all").clicked() {
                    for item in &self.items {
                        let mut state = item.state.lock().unwrap();
                        if matches!(*state, State::Waiting) {
                            *state = State::Ready;
                        }
                    }
                    self.stop_current();
                }
            });
        });
    }

    fn stop_current(&self) {
        if let Some((handle, _)) = &self.current {
            handle.stop();
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for i in 0..self.items.len() {
            let frame = egui::Frame::group(ui.style()).fill(ui.visuals().faint_bg_color).inner_margin(12);
            frame.show(ui, |ui| {
                ui.push_id(self.items[i].src.clone(), |ui| {
                    if self.row(ui, i) {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            self.items.remove(i);
        }
    }

    /// One video. Returns true when it should be removed from the list.
    fn row(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        let (settings, item) = (self.settings, &mut self.items[index]);
        let (mut remove, mut stop) = (false, false);
        let state_cell = item.state.clone();
        let mut state = state_cell.lock().unwrap();
        let active = matches!(*state, State::Waiting | State::Running { .. });

        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if active {
                    stop = ui.button("Stop").clicked();
                } else {
                    remove = ui.button("Remove").on_hover_text(KEEPS_FILES).clicked();
                }
                if let State::Done(done) = &*state {
                    if ui.button("Show in folder").clicked() {
                        show_in_folder(&done.path);
                    }
                    if ui.button("Again").on_hover_text("Convert this video once more, for example to another format").clicked() {
                        *state = State::Ready;
                    }
                }
                ui.label(format!(".{}", settings.format.ext));
                let field = TextEdit::singleline(&mut item.name).desired_width(ui.available_width()).hint_text("Name of the new file");
                if ui.add_enabled(!active, field).on_hover_text("Name of the new file. Leave it to keep the same name.").changed() {
                    item.name.retain(|c| !ILLEGAL.contains(&c));
                }
            });
        });

        let mut facts = vec![extension(&item.src)];
        let mut facts_help = String::from("The original video: picture size, how the picture is stored, frames per second, length and file size.");
        if let Some(info) = item.info.get() {
            if let Some(v) = &info.video {
                facts.push(format!("{}×{}", v.width, v.height));
                facts.push(v.codec.to_uppercase());
                if v.fps > 0.0 {
                    facts.push(format!("{:.0} fps", v.fps));
                }
                facts_help += codec_help(&v.codec);
            }
            facts.extend(info.duration.map(clock));
        }
        facts.push(megabytes(item.bytes));
        let weak = ui.visuals().weak_text_color();
        file_line(ui, "", &item.src, &facts.join("  ·  "), &facts_help, weak);

        let good = if ui.visuals().dark_mode { Color32::from_rgb(110, 210, 140) } else { Color32::from_rgb(20, 120, 60) };
        let bad = ui.visuals().error_fg_color;
        match &*state {
            State::Reading => drop(ui.weak("Reading…")),
            State::Waiting => drop(ui.label("Waiting for its turn")),
            State::Stopped => drop(ui.label("Stopped")),
            State::Failed(e) => drop(ui.add(egui::Label::new(RichText::new(e).color(bad)).wrap())),
            State::Ready => match convert::plan(item.info.get().unwrap(), settings, None, false) {
                Ok(plan) => drop(ui.label(format!("Ready: {}", plan.summary)).on_hover_text(plan.help)),
                Err(e) => drop(ui.colored_label(bad, e)),
            },
            State::Running { since, progress } => {
                let known = item.info.get().is_some_and(|i| i.duration.is_some());
                let spent = since.elapsed().as_secs_f64();
                let text = if !known {
                    format!("Converting, {} so far", clock(spent))
                } else if *progress > 0.02 && spent > 1.0 {
                    let left = spent * (1.0 / *progress as f64 - 1.0);
                    format!("{:.0}%, about {} left", progress * 100.0, clock(left))
                } else {
                    format!("{:.0}%", progress * 100.0)
                };
                ui.label(text);
                ui.add(ProgressBar::new(if known { *progress } else { 1.0 }).desired_height(8.0).fill(ACCENT).animate(!known));
            }
            State::Done(done) => {
                let size = megabytes(done.path.metadata().map_or(0, |m| m.len()));
                file_line(ui, "Saved as ", &done.path, &format!("{}  ·  {size}  ·  {}", extension(&done.path), done.note), done.help, good);
            }
        }

        if stop && matches!(*state, State::Waiting) {
            *state = State::Ready;
        } else if stop {
            drop(state);
            self.stop_current();
        }
        remove
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let position = |want: fn(&State) -> bool| self.items.iter().position(|i| want(&i.state.lock().unwrap()));
        if position(|s| matches!(s, State::Running { .. })).is_none()
            && let Some(next) = position(|s| matches!(s, State::Waiting))
        {
            self.start(next, ctx);
        }
        let busy = self.is_busy();
        if self.was_busy && !busy {
            // Flashes the taskbar button if you are in another window.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
        self.was_busy = busy;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let (dropped, hovering) = ui.input(|i| {
            let paths: Vec<_> = i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect();
            (paths, !i.raw.hovered_files.is_empty())
        });
        self.add(dropped);
        let busy = self.is_busy();
        let panel = egui::Frame::central_panel(ui.style()).inner_margin(16);

        egui::Panel::top("settings").frame(panel).show(ui, |ui| {
            if self.ffmpeg.get() == Some(&false) {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ui.visuals().error_fg_color, "FFmpeg is missing. Run this in a terminal, then reopen this app:");
                    ui.code("winget install Gyan.FFmpeg");
                    if ui.button("Copy").clicked() {
                        ui.copy_text("winget install Gyan.FFmpeg".into());
                    }
                });
                ui.add_space(8.0);
            }
            ui.add_enabled_ui(!busy, |ui| self.settings_bar(ui, busy));
        });
        egui::Panel::bottom("actions").frame(panel).show(ui, |ui| self.bottom_bar(ui, busy));
        egui::CentralPanel::default().frame(panel).show(ui, |ui| {
            if self.items.is_empty() {
                self.empty(ui);
            } else {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.list(ui));
            }
        });

        if hovering {
            let area = ui.ctx().content_rect();
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
            painter.rect_filled(area, 0, ACCENT);
            painter.text(area.center(), egui::Align2::CENTER_CENTER, "Drop to add", egui::FontId::proportional(30.0), Color32::WHITE);
        }
    }

    fn on_exit(&mut self) {
        if let Some((handle, worker)) = self.current.take() {
            handle.stop();
            let _ = worker.join(); // it deletes the unfinished file
        }
    }
}

impl App {
    fn empty(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let corners = [area.left_top(), area.right_top(), area.right_bottom(), area.left_bottom(), area.left_top()];
        let stroke = egui::Stroke::new(1.5, ui.visuals().weak_text_color());
        ui.painter().extend(egui::Shape::dashed_line(&corners, stroke, 8.0, 6.0));
        ui.vertical_centered(|ui| {
            ui.add_space((area.height() / 2.0 - 60.0).max(0.0));
            ui.label(RichText::new("Drop videos here").size(26.0).strong());
            ui.add_space(4.0);
            ui.weak("Any video type, one or many, or a whole folder");
            ui.add_space(12.0);
            if ui.button("Choose videos…").clicked() {
                self.pick_files();
            }
        });
    }
}

/// Hover text to the right of a menu row, so it does not hide the rows below.
fn help_beside(row: &egui::Response, help: &str) {
    let mut tip = egui::Tooltip::for_enabled(row).gap(12.0);
    tip.popup = tip.popup.align(egui::RectAlign::RIGHT_START);
    tip.show(|ui| {
        ui.set_max_width(300.0);
        ui.label(help);
    });
}

/// The name gets its own label: egui scrambles Arabic or Hebrew when it shares one with Latin text.
fn file_line(ui: &mut egui::Ui, before: &str, path: &Path, after: &str, help: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.colored_label(color, before);
        let after = ui.painter().layout_no_wrap(after.to_owned(), egui::TextStyle::Body.resolve(ui.style()), color);
        ui.scope(|ui| {
            ui.set_max_width((ui.available_width() - after.size().x).max(40.0));
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            ui.add(egui::Label::new(RichText::new(name).color(color)).truncate()).on_hover_text(path.display().to_string());
        });
        ui.label(after).on_hover_text(help);
    });
}

fn codec_help(codec: &str) -> &'static str {
    match codec {
        "h264" => "\n\nH264 is the most common kind. It plays almost everywhere.",
        "hevc" => "\n\nHEVC (H.265) makes smaller files and is what iPhones record. Some Windows apps and browsers cannot play it. Quality \"High\" turns it into H264.",
        "av1" | "vp9" | "vp8" => "\n\nThis kind is used by YouTube and web pages. Older TVs and phones may not play it.",
        "prores" | "dnxhd" => "\n\nThis kind is made for editing: very high quality and very large files.",
        _ => "",
    }
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
}

fn show_in_folder(path: &Path) {
    let mut explorer = Command::new("explorer");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(&mut explorer, format!("/select,\"{}\"", path.display()));
    let _ = explorer.spawn();
}

fn clock(seconds: f64) -> String {
    let s = seconds.round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn megabytes(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        mb if mb >= 1000.0 => format!("{:.2} GB", mb / 1000.0),
        mb if mb >= 10.0 => format!("{mb:.0} MB"),
        mb => format!("{mb:.1} MB"),
    }
}

fn style(ctx: &egui::Context) {
    if let Ok(segoe) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(segoe)));
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "segoe".into());
        ctx.set_fonts(fonts);
    }
    ctx.all_styles_mut(|s| {
        let (weak, error) = if s.visuals.dark_mode { (165, [255, 125, 115]) } else { (90, [185, 28, 28]) };
        if !s.visuals.dark_mode {
            s.visuals.text_edit_bg_color = Some(Color32::from_gray(232)); // white on white hides the name box
        }
        s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(if s.visuals.dark_mode { 205 } else { 50 });
        s.visuals.weak_text_color = Some(Color32::from_gray(weak));
        s.visuals.error_fg_color = Color32::from_rgb(error[0], error[1], error[2]);
        for font in s.text_styles.values_mut() {
            font.size *= 1.15;
        }
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.default_area_size.y = 520.0; // the format menu is taller than the default limit
    });
}

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("bundled icon");
    let window = egui::ViewportBuilder::default().with_inner_size([820.0, 620.0]).with_min_inner_size([560.0, 420.0]).with_icon(icon);
    let options = eframe::NativeOptions { viewport: window, ..Default::default() };
    eframe::run_native("Video Converter", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
