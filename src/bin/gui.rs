#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(dead_code)]

#[path = "../model.rs"]
mod model;
#[path = "../ffmpeg.rs"]
mod ffmpeg;
#[path = "../server.rs"]
mod server;
#[path = "../engine.rs"]
mod engine;
#[path = "../tools.rs"]
mod tools;

use eframe::egui;
use model::*;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const STREAM_PORT: u16 = 8080;

fn stream_url() -> String {
    format!("http://127.0.0.1:{STREAM_PORT}/stream.ts")
}

enum Action {
    Up(usize),
    Down(usize),
    Duplicate(usize),
    Remove(usize),
    Edit(usize),
}

/// The pop-up where the watermark is placed on a 16:9 screen.
/// It works on its own copy of the numbers until OK is pressed.
struct WmEditor {
    texture: egui::TextureHandle,
    aspect: f32, // image width / height
    x: f32,      // left edge, 0..1 of the screen width
    y: f32,      // top edge, 0..1 of the screen height
    width: f32,  // fraction of the screen width
}

/// The still picture shown in the preview for the selected video.
#[derive(Default)]
struct PreviewState {
    frac: f32,                // how far through the (trimmed) video to look, 0..1
    texture: Option<egui::TextureHandle>,
    asked_key: String,        // what the last picture request was for
    rx: Option<mpsc::Receiver<Result<Vec<u8>, String>>>, // a picture being fetched
    error: Option<String>,
}

struct App {
    profile: Profile,
    file: Option<PathBuf>,
    selected: Option<usize>,
    editing: Option<usize>,
    status: String,
    last_title: String,
    engine: Option<engine::Engine>,
    clients: Option<server::Clients>,
    wm_editor: Option<WmEditor>,
    preview: PreviewState,
    wm_tex: Option<(egui::TextureHandle, f32)>, // watermark picture for the preview
    wm_tex_path: Option<PathBuf>,
}

fn blank_profile() -> Profile {
    Profile {
        resolution: Resolution::Hd720,
        watermark: None,
        clips: Vec::new(),
    }
}

/// Loads the watermark image as a (small) texture.
fn load_texture(ctx: &egui::Context, path: &Path) -> Result<(egui::TextureHandle, f32), String> {
    let img = image::open(path).map_err(|e| format!("Could not open the watermark image: {e}"))?;
    let aspect = img.width().max(1) as f32 / img.height().max(1) as f32;
    // Keep it light on memory: shrink big images
    let img = if img.width() > 768 || img.height() > 768 {
        img.thumbnail(768, 768)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    let texture = ctx.load_texture("watermark", color, egui::TextureOptions::LINEAR);
    Ok((texture, aspect))
}

/// Keeps the watermark fully inside the screen.
fn clamp_wm(ed: &mut WmEditor, cw: f32, ch: f32) {
    ed.width = ed.width.clamp(0.02, 1.0);
    let mut hfrac = ed.width * cw / ed.aspect / ch;
    if hfrac > 1.0 {
        // very tall image: shrink so the height fits too
        ed.width = ed.aspect * ch / cw;
        hfrac = 1.0;
    }
    ed.x = ed.x.clamp(0.0, (1.0 - ed.width).max(0.0));
    ed.y = ed.y.clamp(0.0, (1.0 - hfrac).max(0.0));
}

/// Asks ffprobe how long a video is.
fn probe_duration(path: &Path) -> Option<f64> {
    let out = crate::tools::command("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Grabs one picture (PNG bytes) from inside the trimmed part of a video.
fn extract_frame(clip: &Clip, frac: f32) -> Result<Vec<u8>, String> {
    if !clip.path.exists() {
        return Err("This video file is missing.".into());
    }
    let start = clip.trim_start.unwrap_or(0.0);
    let end = match clip.trim_end {
        Some(e) => e,
        None => probe_duration(&clip.path).unwrap_or(start + 10.0),
    };
    let span = (end - start).max(0.0);
    let t = start + span * (frac as f64) * 0.98; // stay a little before the very end
    let out = crate::tools::command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{t:.3}")])
        .arg("-i")
        .arg(&clip.path)
        .args([
            "-frames:v", "1",
            "-vf", "scale=640:360:force_original_aspect_ratio=decrease",
            "-f", "image2pipe", "-vcodec", "png", "pipe:1",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    if out.stdout.is_empty() {
        Err("Could not read a picture from this video.".into())
    } else {
        Ok(out.stdout)
    }
}

/// Plays one video in its own window, exactly as it will go out in the stream.
fn play_clip_preview(profile: &Profile, clip: &Clip) -> Result<(), String> {
    if !clip.path.exists() {
        return Err(format!("Missing video: {}", clip.path.display()));
    }
    let mut feeder = ffmpeg::clip_command(profile, clip)
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    let Some(out) = feeder.stdout.take() else {
        let _ = feeder.kill();
        return Err("ffmpeg output is not available.".into());
    };
    let mut player = match crate::tools::command("ffplay")
        .args([
            "-hide_banner", "-loglevel", "error", "-autoexit",
            "-window_title", "APM preview", "-i", "pipe:0",
        ])
        .stdin(Stdio::from(out)).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn()
    {
        Ok(p) => p,
        Err(e) => {
            let _ = feeder.kill();
            let _ = feeder.wait();
            return Err(format!("Could not start ffplay (it comes with ffmpeg): {e}"));
        }
    };
    // When the preview window is closed, stop the video feed too
    thread::spawn(move || {
        let _ = player.wait();
        let _ = feeder.kill();
        let _ = feeder.wait();
    });
    Ok(())
}

impl App {
    fn new() -> Self {
        Self {
            profile: blank_profile(),
            file: None,
            selected: None,
            editing: None,
            status: "Ready. Click \"Add videos...\" to get started.".into(),
            last_title: String::new(),
            engine: None,
            clients: None,
            wm_editor: None,
            preview: PreviewState { frac: 0.1, ..Default::default() },
            wm_tex: None,
            wm_tex_path: None,
        }
    }

    fn new_file(&mut self) {
        self.profile = blank_profile();
        self.file = None;
        self.selected = None;
        self.editing = None;
        self.wm_editor = None;
        self.status = "Started a new profile.".into();
    }

    fn open_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("APM profile", &["apm"])
            .pick_file()
        else {
            return;
        };
        match Profile::load(&path.to_string_lossy()) {
            Ok(p) => {
                self.profile = p;
                self.status = format!("Opened {}", path.display());
                self.file = Some(path);
                self.selected = None;
                self.editing = None;
                self.wm_editor = None;
            }
            Err(e) => self.status = e,
        }
    }

    fn save_file(&mut self) {
        match self.file.clone() {
            Some(path) => self.write_to(path),
            None => self.save_file_as(),
        }
    }

    fn save_file_as(&mut self) {
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter("APM profile", &["apm"])
            .set_file_name("playlist.apm")
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("apm");
        }
        self.write_to(path);
    }

    fn write_to(&mut self, path: PathBuf) {
        match self.profile.save(&path.to_string_lossy()) {
            Ok(()) => {
                self.status = format!("Saved {}", path.display());
                self.file = Some(path);
            }
            Err(e) => self.status = e,
        }
    }

    fn add_videos(&mut self) {
        let Some(files) = rfd::FileDialog::new()
            .add_filter(
                "Videos",
                &["mp4", "mkv", "mov", "avi", "webm", "m4v", "flv", "wmv", "ts"],
            )
            .pick_files()
        else {
            return;
        };
        let n = files.len();
        for path in files {
            self.profile.clips.push(Clip {
                path,
                trim_start: None,
                trim_end: None,
                show_watermark: true,
            });
        }
        if self.selected.is_none() && !self.profile.clips.is_empty() {
            self.selected = Some(0); // so the preview has something to show
        }
        self.status = format!("Added {n} video(s).");
    }

    /// Pick an image, then straight away open the editor so it can be placed.
    fn choose_watermark(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp"])
            .pick_file()
        else {
            return;
        };
        match &mut self.profile.watermark {
            Some(wm) => wm.path = path,
            None => {
                self.profile.watermark = Some(Watermark {
                    path,
                    x: 0.78,
                    y: 0.05,
                    width: 0.18,
                })
            }
        }
        self.open_wm_editor(ctx);
    }

    fn open_wm_editor(&mut self, ctx: &egui::Context) {
        let Some(wm) = &self.profile.watermark else {
            return;
        };
        match load_texture(ctx, &wm.path) {
            Ok((texture, aspect)) => {
                self.wm_editor = Some(WmEditor {
                    texture,
                    aspect,
                    x: wm.x,
                    y: wm.y,
                    width: wm.width,
                });
            }
            Err(e) => self.status = e,
        }
    }

    /// Keeps the preview's copy of the watermark picture in step with the profile.
    fn update_wm_texture(&mut self, ctx: &egui::Context) {
        match &self.profile.watermark {
            Some(wm) => {
                if self.wm_tex_path.as_ref() != Some(&wm.path) {
                    self.wm_tex_path = Some(wm.path.clone());
                    self.wm_tex = load_texture(ctx, &wm.path).ok();
                }
            }
            None => {
                self.wm_tex = None;
                self.wm_tex_path = None;
            }
        }
    }

    /// Fetches a new preview picture when the selected video, its trim or the position changes.
    /// Only one picture is fetched at a time; the newest request wins.
    fn update_preview(&mut self, ctx: &egui::Context) {
        // 1. Collect a finished picture
        if let Some(rx) = self.preview.rx.take() {
            match rx.try_recv() {
                Ok(Ok(png)) => match image::load_from_memory(&png) {
                    Ok(img) => {
                        let rgba = img.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                        self.preview.texture =
                            Some(ctx.load_texture("preview", color, egui::TextureOptions::LINEAR));
                        self.preview.error = None;
                    }
                    Err(e) => {
                        self.preview.error = Some(format!("Could not read the preview picture: {e}"))
                    }
                },
                Ok(Err(e)) => self.preview.error = Some(e),
                Err(mpsc::TryRecvError::Empty) => self.preview.rx = Some(rx),
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }

        // 2. Which video are we looking at?
        let Some(clip) = self.selected.and_then(|i| self.profile.clips.get(i).cloned()) else {
            self.preview.texture = None; // frees the picture from memory
            self.preview.error = None;
            self.preview.asked_key.clear();
            return;
        };

        // 3. Ask for a new picture if needed
        let key = format!(
            "{}|{:?}|{:?}|{:.3}",
            clip.path.display(),
            clip.trim_start,
            clip.trim_end,
            self.preview.frac
        );
        if key != self.preview.asked_key && self.preview.rx.is_none() {
            let frac = self.preview.frac;
            let (tx, rx) = mpsc::channel();
            let ctx2 = ctx.clone();
            thread::spawn(move || {
                let result = extract_frame(&clip, frac);
                let _ = tx.send(result);
                ctx2.request_repaint();
            });
            self.preview.rx = Some(rx);
            self.preview.asked_key = key;
        }
    }

    fn play_preview(&mut self, i: usize) {
        let Some(clip) = self.profile.clips.get(i) else {
            return;
        };
        match play_clip_preview(&self.profile, clip) {
            Ok(()) => self.status = "Preview window opened. Close it when you're done.".into(),
            Err(e) => self.status = e,
        }
    }

    fn start_stream(&mut self) {
        if self.clients.is_none() {
            match server::start(STREAM_PORT) {
                Ok(c) => self.clients = Some(c),
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        }
        let clients = self.clients.clone().unwrap();
        match engine::Engine::start(self.profile.clone(), clients) {
            Ok(e) => {
                self.engine = Some(e);
                self.status = "Stream started. Open the address in VLC.".into();
            }
            Err(e) => self.status = e,
        }
    }

    fn save_m3u(&mut self) {
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter("Playlist", &["m3u"])
            .set_file_name("stream.m3u")
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("m3u");
        }
        let text = format!("#EXTM3U\n#EXTINF:-1,APM Stream\n{}\n", stream_url());
        match std::fs::write(&path, text) {
            Ok(()) => self.status = format!("Saved {}", path.display()),
            Err(e) => self.status = format!("Could not write the file: {e}"),
        }
    }

    fn apply(&mut self, action: Action) {
        let n = self.profile.clips.len();
        match action {
            Action::Up(i) if i > 0 && i < n => {
                self.profile.clips.swap(i, i - 1);
                self.selected = Some(i - 1);
                self.editing = None;
            }
            Action::Down(i) if i + 1 < n => {
                self.profile.clips.swap(i, i + 1);
                self.selected = Some(i + 1);
                self.editing = None;
            }
            Action::Duplicate(i) if i < n => {
                let copy = self.profile.clips[i].clone();
                self.profile.clips.insert(i + 1, copy);
                self.editing = None;
            }
            Action::Remove(i) if i < n => {
                self.profile.clips.remove(i);
                self.selected = None;
                self.editing = None;
            }
            Action::Edit(i) if i < n => {
                self.selected = Some(i);
                self.editing = Some(i);
            }
            _ => {}
        }
    }
}

/// A "Trim ..." row: a checkbox to turn it on, and a seconds box when it's on.
fn trim_row(ui: &mut egui::Ui, label: &str, value: &mut Option<f64>, default: f64) {
    ui.horizontal(|ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, label).changed() {
            *value = if on { Some(default) } else { None };
        }
        if let Some(v) = value {
            ui.add(
                egui::DragValue::new(v)
                    .speed(0.1)
                    .range(0.0..=86400.0)
                    .suffix(" s"),
            );
        }
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Window title shows the open file (only sent when it changes)
        let title = match &self.file {
            Some(p) => format!(
                "APM - {}",
                p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
            ),
            None => "APM - Aya Playlist Maker".to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        // Keep a running stream up to date, and notice when it has ended
        let mut ended: Option<String> = None;
        if let Some(e) = &self.engine {
            if e.is_running() {
                e.set_profile(self.profile.clone());
                ctx.request_repaint_after(Duration::from_millis(500));
            } else {
                ended = Some(e.take_error().unwrap_or_else(|| "Stream ended.".to_string()));
            }
        }
        if let Some(msg) = ended {
            self.engine = None;
            self.status = msg;
        }

        // Preview pictures
        self.update_wm_texture(ctx);
        self.update_preview(ctx);

        let n = self.profile.clips.len();
        let selected = self.selected;
        let streaming = self.engine.is_some();
        let on_air = self.engine.as_ref().map(|e| e.current_clip());
        // (index, shows the watermark) of the video being previewed
        let preview_clip: Option<(usize, bool)> = self
            .selected
            .and_then(|i| self.profile.clips.get(i).map(|c| (i, c.show_watermark)));
        let mut action: Option<Action> = None;
        let mut new_selected: Option<usize> = None;

        // Top bar
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("New").clicked() {
                    self.new_file();
                }
                if ui.button("Open...").clicked() {
                    self.open_file();
                }
                if ui.button("Save").clicked() {
                    self.save_file();
                }
                if ui.button("Save as...").clicked() {
                    self.save_file_as();
                }
            });
        });

        // Status bar
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.label(&self.status);
        });

        // Playlist (right side)
        egui::SidePanel::right("playlist")
            .default_width(360.0)
            .min_width(260.0)
            .show(ctx, |ui| {
                ui.heading("Playlist");
                ui.label(format!("{n} video(s). Plays top to bottom, then loops."));
                if ui.button("Add videos...").clicked() {
                    self.add_videos();
                }
                ui.separator();
                if n == 0 {
                    ui.weak("No videos yet.");
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (i, clip) in self.profile.clips.iter().enumerate() {
                        let name = clip
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| clip.path.display().to_string());
                        let mut label = format!("{}. {}", i + 1, name);
                        if on_air == Some(i) {
                            label.push_str("  [on air]");
                        }
                        if clip.trim_start.is_some() || clip.trim_end.is_some() {
                            label.push_str("  [trimmed]");
                        }
                        if !clip.show_watermark {
                            label.push_str("  [no watermark]");
                        }
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let r = ui.selectable_label(selected == Some(i), label);
                            if r.clicked() {
                                new_selected = Some(i);
                            }
                            if r.double_clicked() {
                                action = Some(Action::Edit(i));
                            }
                            ui.horizontal(|ui| {
                                if ui.small_button("Up").clicked() {
                                    action = Some(Action::Up(i));
                                }
                                if ui.small_button("Down").clicked() {
                                    action = Some(Action::Down(i));
                                }
                                if ui.small_button("Copy").clicked() {
                                    action = Some(Action::Duplicate(i));
                                }
                                if ui.small_button("Remove").clicked() {
                                    action = Some(Action::Remove(i));
                                }
                            });
                        });
                    }
                });
            });

        // Preview + stream + settings (left / middle)
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading("Preview");
                let w = ui.available_width().min(480.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(w, w * 9.0 / 16.0), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 4.0, egui::Color32::BLACK);
                let full = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                match (&self.preview.texture, preview_clip) {
                    (Some(tex), Some((_, show_wm))) => {
                        // The video picture, centred (black bars appear if it isn't 16:9)
                        let fs = tex.size_vec2();
                        let scale = (rect.width() / fs.x).min(rect.height() / fs.y);
                        let fit = egui::Rect::from_center_size(rect.center(), fs * scale);
                        painter.image(tex.id(), fit, full, egui::Color32::WHITE);
                        // The watermark sits on the screen, not on the picture
                        if show_wm {
                            if let (Some(wm), Some((wtex, aspect))) =
                                (&self.profile.watermark, &self.wm_tex)
                            {
                                let wm_w = wm.width * rect.width();
                                let wm_h = wm_w / aspect;
                                let wm_rect = egui::Rect::from_min_size(
                                    rect.min
                                        + egui::vec2(wm.x * rect.width(), wm.y * rect.height()),
                                    egui::vec2(wm_w, wm_h),
                                );
                                painter.image(wtex.id(), wm_rect, full, egui::Color32::WHITE);
                            }
                        }
                    }
                    _ => {
                        let msg = if preview_clip.is_none() {
                            "Click a video in the playlist".to_string()
                        } else if let Some(e) = &self.preview.error {
                            e.clone()
                        } else {
                            "Loading preview...".to_string()
                        };
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            msg,
                            egui::FontId::proportional(15.0),
                            egui::Color32::GRAY,
                        );
                    }
                }
                match preview_clip {
                    Some((i, _)) => {
                        ui.label(format!("Previewing video {} of {}", i + 1, n));
                        ui.add(
                            egui::Slider::new(&mut self.preview.frac, 0.0..=1.0)
                                .show_value(false)
                                .text("position in video"),
                        );
                        if ui.button("Play this video in a window").clicked() {
                            self.play_preview(i);
                        }
                        ui.weak("Shows the video as it will go out: black bars if it isn't 16:9, and the watermark.");
                    }
                    None => {
                        ui.weak("Click a video in the playlist to see a preview of it.");
                    }
                }

                ui.add_space(12.0);
                ui.separator();
                ui.heading("Stream");
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!streaming, egui::Button::new("Start stream"))
                        .clicked()
                    {
                        self.start_stream();
                    }
                    if ui
                        .add_enabled(streaming, egui::Button::new("Restart"))
                        .clicked()
                    {
                        if let Some(e) = &self.engine {
                            e.restart();
                            self.status = "Restarting from video 1.".into();
                        }
                    }
                    if ui
                        .add_enabled(streaming, egui::Button::new("End stream"))
                        .clicked()
                    {
                        if let Some(e) = &self.engine {
                            e.stop();
                            self.status = "Ending the stream...".into();
                        }
                    }
                });
                match on_air {
                    Some(i) => {
                        ui.label(format!("LIVE - playing video {} of {}", (i + 1).min(n.max(1)), n));
                    }
                    None => {
                        ui.weak("Not streaming.");
                    }
                }
                ui.horizontal(|ui| {
                    ui.monospace(stream_url());
                    if ui.button("Copy address").clicked() {
                        ui.ctx().copy_text(stream_url());
                        self.status = "Copied the stream address.".into();
                    }
                    if ui.button("Save .m3u file...").clicked() {
                        self.save_m3u();
                    }
                });
                ui.weak("In VLC: Media > Open Network Stream, paste the address. Or open the .m3u file.");

                ui.add_space(12.0);
                ui.separator();
                ui.heading("Stream settings");
                ui.add_enabled_ui(!streaming, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Resolution:");
                        let current = match self.profile.resolution {
                            Resolution::Sd480 => "480p",
                            Resolution::Hd720 => "720p",
                            Resolution::Hd1080 => "1080p",
                        };
                        egui::ComboBox::from_id_salt("resolution")
                            .selected_text(current)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        matches!(self.profile.resolution, Resolution::Sd480),
                                        "480p (lightest)",
                                    )
                                    .clicked()
                                {
                                    self.profile.resolution = Resolution::Sd480;
                                }
                                if ui
                                    .selectable_label(
                                        matches!(self.profile.resolution, Resolution::Hd720),
                                        "720p",
                                    )
                                    .clicked()
                                {
                                    self.profile.resolution = Resolution::Hd720;
                                }
                                if ui
                                    .selectable_label(
                                        matches!(self.profile.resolution, Resolution::Hd1080),
                                        "1080p (sharpest)",
                                    )
                                    .clicked()
                                {
                                    self.profile.resolution = Resolution::Hd1080;
                                }
                            });
                    });
                });
                if streaming {
                    ui.weak("The resolution is locked while streaming. End the stream to change it.");
                }

                ui.add_space(12.0);
                ui.heading("Watermark");
                let wm_label = match &self.profile.watermark {
                    Some(wm) => wm.path.display().to_string(),
                    None => "None".to_string(),
                };
                ui.label(wm_label);
                if let Some(wm) = &self.profile.watermark {
                    ui.label(format!(
                        "Left {:.0}%, top {:.0}%, size {:.0}% of the screen width",
                        wm.x * 100.0,
                        wm.y * 100.0,
                        wm.width * 100.0
                    ));
                }
                ui.horizontal(|ui| {
                    if ui.button("Choose image...").clicked() {
                        self.choose_watermark(ctx);
                    }
                    if self.profile.watermark.is_some() {
                        if ui.button("Edit position...").clicked() {
                            self.open_wm_editor(ctx);
                        }
                        if ui.button("Remove").clicked() {
                            self.profile.watermark = None;
                            self.wm_editor = None;
                        }
                    }
                });
            });
        });

        // Per-video settings window (opened by double-clicking a video)
        if let Some(i) = self.editing {
            let mut open = true;
            if i < self.profile.clips.len() {
                let clip = &mut self.profile.clips[i];
                egui::Window::new("Video settings")
                    .open(&mut open)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.label(clip.path.display().to_string());
                        ui.separator();
                        trim_row(ui, "Trim start", &mut clip.trim_start, 0.0);
                        trim_row(ui, "Trim end", &mut clip.trim_end, 10.0);
                        if let (Some(s), Some(e)) = (clip.trim_start, clip.trim_end) {
                            if e <= s {
                                ui.colored_label(
                                    egui::Color32::LIGHT_RED,
                                    "The end must be after the start.",
                                );
                            }
                        }
                        ui.checkbox(&mut clip.show_watermark, "Show watermark on this video");
                        ui.add_space(6.0);
                        ui.weak("Trimming only changes the playlist, never the original file.");
                    });
            } else {
                open = false;
            }
            if !open {
                self.editing = None;
            }
        }

        // Watermark editor: a 16:9 screen where the image is dragged and resized
        // None = still open, Some(None) = cancelled, Some(Some(..)) = OK with these numbers
        let mut finish: Option<Option<(f32, f32, f32)>> = None;
        if let Some(ed) = &mut self.wm_editor {
            let mut open = true;
            egui::Window::new("Place the watermark")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("This is your 16:9 screen. Drag the image to move it.");
                    ui.label("Drag the square in its corner (or use the slider) to resize it.");

                    let cw = 640.0_f32;
                    let ch = cw * 9.0 / 16.0;
                    let (canvas, _) =
                        ui.allocate_exact_size(egui::vec2(cw, ch), egui::Sense::hover());
                    clamp_wm(ed, cw, ch);

                    ui.painter().rect_filled(canvas, 2.0, egui::Color32::from_gray(30));
                    ui.painter().text(
                        canvas.center(),
                        egui::Align2::CENTER_CENTER,
                        "Your 16:9 screen",
                        egui::FontId::proportional(20.0),
                        egui::Color32::from_gray(80),
                    );

                    let hfrac = ed.width * cw / ed.aspect / ch;
                    let img_rect = egui::Rect::from_min_size(
                        canvas.min + egui::vec2(ed.x * cw, ed.y * ch),
                        egui::vec2(ed.width * cw, hfrac * ch),
                    );

                    // Move (drag the picture)
                    let body = ui
                        .interact(img_rect, ui.id().with("wm_body"), egui::Sense::drag())
                        .on_hover_cursor(egui::CursorIcon::Move);
                    if body.dragged() {
                        let d = body.drag_delta();
                        ed.x += d.x / cw;
                        ed.y += d.y / ch;
                    }

                    // Resize (drag the corner square)
                    let handle_rect =
                        egui::Rect::from_center_size(img_rect.right_bottom(), egui::vec2(16.0, 16.0));
                    let handle = ui
                        .interact(handle_rect, ui.id().with("wm_handle"), egui::Sense::drag())
                        .on_hover_cursor(egui::CursorIcon::ResizeNwSe);
                    if handle.dragged() {
                        ed.width += handle.drag_delta().x / cw;
                    }
                    clamp_wm(ed, cw, ch);

                    // Draw it where it is now
                    let hfrac = ed.width * cw / ed.aspect / ch;
                    let img_rect = egui::Rect::from_min_size(
                        canvas.min + egui::vec2(ed.x * cw, ed.y * ch),
                        egui::vec2(ed.width * cw, hfrac * ch),
                    );
                    ui.painter().image(
                        ed.texture.id(),
                        img_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                    let outline = egui::Stroke::new(1.0, egui::Color32::LIGHT_BLUE);
                    let corners = [
                        img_rect.left_top(),
                        img_rect.right_top(),
                        img_rect.right_bottom(),
                        img_rect.left_bottom(),
                        img_rect.left_top(),
                    ];
                    for pair in corners.windows(2) {
                        ui.painter().line_segment([pair[0], pair[1]], outline);
                    }
                    let handle_rect =
                        egui::Rect::from_center_size(img_rect.right_bottom(), egui::vec2(16.0, 16.0));
                    ui.painter().rect_filled(handle_rect, 2.0, egui::Color32::LIGHT_BLUE);

                    ui.add_space(6.0);
                    ui.add(egui::Slider::new(&mut ed.width, 0.02..=1.0).text("size"));
                    clamp_wm(ed, cw, ch);
                    ui.label(format!(
                        "Left {:.0}%   Top {:.0}%   Size {:.0}%",
                        ed.x * 100.0,
                        ed.y * 100.0,
                        ed.width * 100.0
                    ));
                    ui.weak("The watermark stays in this spot even when a video has black bars.");

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            finish = Some(Some((ed.x, ed.y, ed.width)));
                        }
                        if ui.button("Cancel").clicked() {
                            finish = Some(None);
                        }
                    });
                });
            if !open && finish.is_none() {
                finish = Some(None);
            }
        }
        if let Some(result) = finish {
            if let Some((x, y, w)) = result {
                if let Some(wm) = &mut self.profile.watermark {
                    wm.x = x;
                    wm.y = y;
                    wm.width = w;
                }
                self.status = "Watermark position set.".into();
            }
            self.wm_editor = None; // frees the image from memory
        }

        if let Some(i) = new_selected {
            self.selected = Some(i);
            ctx.request_repaint(); // so the preview picture is fetched straight away
        }
        if let Some(a) = action {
            self.apply(a);
            ctx.request_repaint();
        }
    }
}

/// The app icon, built into the program.
fn load_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../../assets/icon.png"))
        .ok()?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1000.0, 720.0])
        .with_min_inner_size([720.0, 480.0])
        .with_app_id("apm");
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "APM - Aya Playlist Maker",
        options,
        Box::new(|_cc| Ok(Box::new(App::new()))),
    )
}
