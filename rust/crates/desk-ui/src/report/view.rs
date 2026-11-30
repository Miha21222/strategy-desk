//! The «Сообщить об ошибке» dialog: subject, what happened, the journal
//! switch, up to five screenshots (files or a snapshot of the window), an
//! optional e-mail; «Отправить», and «Сохранить в файл…» when sending is
//! not possible. Pictures are read and written off the UI thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

use eframe::egui::{self, ColorImage, TextureHandle, Ui};

use super::model::{
    may_add, BugContext, BugReport, ReportState, ReportView, ShotRefused, MAX_SHOTS,
    NOT_CONFIGURED, SHOT_EXT,
};
use crate::i18n::{t, tf};
use crate::screen::kit::{self, bold, txt};
use crate::theme::{radius, space, text, Palette};

/// Whether this build has native file dialogs (Windows).
pub const HAS_DIALOGS: bool = cfg!(windows);

/// Thumbnail height (points).
const THUMB_H: f32 = 56.0;

/// What the dialog asks of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum ReportEvent {
    Send(BugReport),
    Save(BugReport, PathBuf),
    /// «Открыть папку» under «Сохранено»: the folder of this file.
    OpenFolder(PathBuf),
    Closed,
}

enum Thumb {
    Pending(mpsc::Receiver<Option<ColorImage>>),
    Ready(TextureHandle),
    /// Not a PNG, or unreadable: a tile with its type.
    None,
}

/// The dialog's state between frames.
pub struct ReportUi {
    pub open: bool,
    /// Where it was opened from (journal only): settings, help, tvfix, toast.
    pub from: &'static str,
    pub subject: String,
    pub body: String,
    pub attach_journal: bool,
    pub shots: Vec<PathBuf>,
    pub email: String,
    pub context: Option<BugContext>,
    /// `<data>/reports`: window snapshots go there (and, without a save
    /// dialog, the saved report). `None` = no snapshot button.
    pub dir: Option<PathBuf>,
    /// This build has somewhere to send (`report_configured()`); without it
    /// «Отправить» is grey and the file is the way.
    pub configured: bool,
    /// Send or save was pressed in this opening (the state below the form
    /// is about this report, not an older one).
    pub asked: bool,
    refused: Option<(ShotRefused, f64)>,
    picker: Option<mpsc::Receiver<Vec<PathBuf>>>,
    saver: Option<(mpsc::Receiver<Option<PathBuf>>, BugReport)>,
    /// A snapshot of the window is being taken: the dialog hides meanwhile.
    pub capturing: bool,
    capture: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    thumbs: HashMap<PathBuf, Thumb>,
}

impl Default for ReportUi {
    fn default() -> Self {
        Self {
            open: false,
            from: "",
            subject: String::new(),
            body: String::new(),
            attach_journal: true,
            shots: Vec::new(),
            email: String::new(),
            context: None,
            dir: None,
            configured: true,
            asked: false,
            refused: None,
            picker: None,
            saver: None,
            capturing: false,
            capture: None,
            thumbs: HashMap::new(),
        }
    }
}

impl ReportUi {
    /// Closed; `configured` = this build has somewhere to send.
    pub fn new(configured: bool) -> Self {
        Self {
            configured,
            ..Self::default()
        }
    }

    /// Open afresh; desk-app's context fills the subject and the draft
    /// (`draft_from`).
    pub fn open(&mut self, from: &'static str, ctx: Option<BugContext>) {
        let (subject, body) = ctx
            .as_ref()
            .map(super::model::draft_from)
            .unwrap_or_default();
        self.open_text(from, subject, body, ctx);
    }

    /// Open afresh with these words (an error on the day has no ladder).
    pub fn open_text(
        &mut self,
        from: &'static str,
        subject: String,
        body: String,
        ctx: Option<BugContext>,
    ) {
        let dir = self.dir.take();
        let configured = self.configured;
        *self = Self {
            open: true,
            from,
            subject,
            body,
            context: ctx,
            dir,
            configured,
            ..Self::default()
        };
        tracing::info!(target: "desk_ui::report", from, "report: dialog opened");
    }

    /// Add a picture, or say why not (`ui_time` dates the message).
    pub fn add_shot(&mut self, path: PathBuf, ui_time: f64) -> bool {
        match may_add(&self.shots, &path) {
            Ok(()) => {
                self.shots.push(path);
                self.refused = None;
                true
            }
            Err(why) => {
                tracing::info!(target: "desk_ui::report", reason = why.key(), "report: screenshot refused");
                self.refused = Some((why, ui_time));
                false
            }
        }
    }

    /// The report as the form says it.
    pub fn report(&self) -> BugReport {
        let email = self.email.trim();
        BugReport {
            subject: self.subject.trim().to_owned(),
            body: self.body.trim().to_owned(),
            reply_to: (!email.is_empty()).then(|| email.to_owned()),
            screenshots: self.shots.clone(),
            include_journal: self.attach_journal,
            context: self.context.clone(),
        }
    }

    /// Pickers, the save dialog and the snapshot report back here.
    pub fn poll(&mut self, ctx: &egui::Context, out: &mut Vec<ReportEvent>) {
        let now = ctx.input(|i| i.time);
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Ok(paths) => {
                    self.picker = None;
                    for p in paths {
                        if self.add_shot(p, now) {
                            tracing::info!(target: "desk_ui::report", source = "file", "report: screenshot added");
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.picker = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some((rx, _)) = &self.saver {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    if let Some((_, report)) = self.saver.take() {
                        out.push(ReportEvent::Save(report, path));
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => self.saver = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.capture {
            match rx.try_recv() {
                Ok(r) => {
                    self.capture = None;
                    self.capturing = false;
                    match r {
                        Ok(p) => {
                            if self.add_shot(p, now) {
                                tracing::info!(target: "desk_ui::report", source = "window", "report: screenshot added");
                            }
                        }
                        Err(e) => {
                            tracing::warn!(target: "desk_ui::report", error = %e, "report: window snapshot failed")
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.capture = None;
                    self.capturing = false;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.picker.is_some() || self.saver.is_some() || self.capture.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Snapshot the window (the next frame, without this dialog) into `dir`.
    fn capture_window(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.dir.clone() else { return };
        let (tx, rx) = mpsc::channel();
        let c = ctx.clone();
        ctx.request_screenshot(move |img: Arc<ColorImage>| {
            // The integration's thread: encoding goes to a thread of its own.
            let spawned = std::thread::Builder::new()
                .name("desk-report-shot".into())
                .spawn(move || {
                    let _ = tx.send(save_png(&dir, &img));
                    c.request_repaint();
                });
            if let Err(e) = spawned {
                tracing::warn!(target: "desk_ui::report", error = %e, "report: no snapshot thread");
            }
        });
        self.capturing = true;
        self.capture = Some(rx);
        ctx.request_repaint();
    }

    fn pick_files(&mut self) {
        self.picker = pick_files();
    }

    fn save_as(&mut self, report: BugReport) -> Option<ReportEvent> {
        let name = format!(
            "strategy-desk-report-{}.zip",
            chrono::Local::now().format("%Y-%m-%d_%H-%M")
        );
        if HAS_DIALOGS {
            self.saver = save_dialog(name).map(|rx| (rx, report));
            None
        } else {
            // No save dialog here: the report goes next to the snapshots.
            self.dir
                .as_ref()
                .map(|d| ReportEvent::Save(report, d.join(name)))
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        let t = self.thumbs.entry(path.to_path_buf()).or_insert_with(|| {
            let is_png = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"));
            if !is_png {
                return Thumb::None;
            }
            let (tx, rx) = mpsc::channel();
            let p = path.to_path_buf();
            let c = ctx.clone();
            let spawned = std::thread::Builder::new()
                .name("desk-report-thumb".into())
                .spawn(move || {
                    let _ = tx.send(thumbnail(&p, (THUMB_H * 2.0) as u32));
                    c.request_repaint();
                });
            match spawned {
                Ok(_) => Thumb::Pending(rx),
                Err(_) => Thumb::None,
            }
        });
        if let Thumb::Pending(rx) = t {
            match rx.try_recv() {
                Ok(Some(img)) => {
                    let tex = ctx.load_texture(
                        format!("report-thumb-{}", path.display()),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    *t = Thumb::Ready(tex);
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => *t = Thumb::None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        match t {
            Thumb::Ready(tex) => Some(tex.clone()),
            _ => None,
        }
    }
}

/// The dialog, when open. Returns what the window should do.
pub fn dialog(ui: &mut Ui, p: &Palette, st: &mut ReportUi, view: &ReportView) -> Vec<ReportEvent> {
    let mut out = Vec::new();
    let ctx = ui.ctx().clone();
    st.poll(&ctx, &mut out);
    if !st.open || st.capturing {
        return out;
    }
    let busy = view.state == ReportState::Sending && st.asked;
    let resp = egui::Modal::new(egui::Id::unique("desk-report"))
        .frame(
            egui::Frame::new()
                .fill(p.bg_chat)
                .corner_radius(egui::CornerRadius::same(radius::MD))
                .inner_margin(egui::Margin::same(space::S8 as i8)),
        )
        .show(&ctx, |ui| {
            let w = (ctx.content_rect().width() - 80.0).clamp(420.0, 620.0);
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = space::S4;
            ui.label(bold(t("report.title"), text::TITLE, p.fg));
            form(ui, p, st, busy);
            status(ui, p, st, view, &mut out);
            buttons(ui, p, st, view, busy, &mut out);
        });
    if resp.should_close() && !busy {
        close(st, &mut out);
    }
    out
}

fn close(st: &mut ReportUi, out: &mut Vec<ReportEvent>) {
    st.open = false;
    st.thumbs.clear();
    tracing::info!(target: "desk_ui::report", "report: dialog closed");
    out.push(ReportEvent::Closed);
}

fn labelled(ui: &mut Ui, p: &Palette, label: &str) -> egui::Id {
    ui.label(bold(label, text::MD, p.fg)).id
}

fn form(ui: &mut Ui, p: &Palette, st: &mut ReportUi, busy: bool) {
    ui.add_enabled_ui(!busy, |ui| {
        let id = labelled(ui, p, t("report.subject"));
        ui.add(
            egui::TextEdit::singleline(&mut st.subject)
                .hint_text(t("report.subjectHint"))
                .desired_width(f32::INFINITY),
        )
        .labelled_by(id);
        let id = labelled(ui, p, t("report.body"));
        ui.add(
            egui::TextEdit::multiline(&mut st.body)
                .hint_text(t("report.bodyHint"))
                .desired_rows(6)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(id);
        ui.checkbox(
            &mut st.attach_journal,
            txt(t("report.journal"), text::BASE, p.fg),
        );
        kit::para(ui, txt(t("report.journalHint"), text::SM, p.fg_muted));
        shots(ui, p, st);
        let id = labelled(ui, p, t("report.email"));
        ui.add(
            egui::TextEdit::singleline(&mut st.email)
                .hint_text(t("report.emailHint"))
                .desired_width(f32::INFINITY),
        )
        .labelled_by(id);
    });
}

fn shots(ui: &mut Ui, p: &Palette, st: &mut ReportUi) {
    ui.horizontal(|ui| {
        ui.label(bold(t("report.shots"), text::MD, p.fg));
        ui.label(txt(
            tf(
                "report.shotsCount",
                &[("n", &st.shots.len()), ("max", &MAX_SHOTS)],
            ),
            text::SM,
            p.fg_muted,
        ));
    });
    let ctx = ui.ctx().clone();
    let mut remove = None;
    if !st.shots.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (i, path) in st.shots.clone().iter().enumerate() {
                let tex = st.thumb(&ctx, path);
                egui::Frame::new()
                    .fill(p.bg_elev)
                    .corner_radius(egui::CornerRadius::same(radius::SM))
                    .inner_margin(egui::Margin::same(space::S2 as i8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            match tex {
                                Some(tex) => {
                                    let s = tex.size_vec2();
                                    let size = egui::vec2(s.x * THUMB_H / s.y.max(1.0), THUMB_H);
                                    ui.add(egui::Image::new(&tex).fit_to_exact_size(size))
                                        .on_hover_text(&name);
                                }
                                None => {
                                    let ext = path
                                        .extension()
                                        .map(|e| e.to_string_lossy().to_uppercase())
                                        .unwrap_or_default();
                                    let (rect, r) = ui.allocate_exact_size(
                                        egui::vec2(THUMB_H, THUMB_H),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(radius::SM),
                                        p.bg_sidebar,
                                    );
                                    ui.painter().text(
                                        rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        ext,
                                        egui::FontId::proportional(text::SM),
                                        p.fg_muted,
                                    );
                                    r.on_hover_text(&name);
                                }
                            }
                            let x = ui
                                .add(egui::Button::new(txt("×", text::MD, p.fg_muted)).frame(false))
                                .on_hover_text(t("report.shotRemove"));
                            x.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    format!("{} {name}", t("report.shotRemove")),
                                )
                            });
                            if x.clicked() {
                                remove = Some(i);
                            }
                        });
                    });
            }
        });
    }
    if let Some(i) = remove {
        let gone = st.shots.remove(i);
        st.thumbs.remove(&gone);
        st.refused = None;
    }
    let room = st.shots.len() < MAX_SHOTS;
    ui.horizontal(|ui| {
        if kit::button(
            ui,
            p,
            t("report.addShot"),
            false,
            HAS_DIALOGS && room && st.picker.is_none(),
        )
        .clicked()
        {
            st.pick_files();
        }
        if kit::button(
            ui,
            p,
            t("report.windowShot"),
            false,
            room && st.dir.is_some(),
        )
        .clicked()
        {
            let c = ui.ctx().clone();
            st.capture_window(&c);
        }
    });
    let now = ui.input(|i| i.time);
    if let Some((why, t0)) = st.refused {
        if now - t0 < 6.0 {
            ui.label(txt(tf(why.key(), &[("max", &MAX_SHOTS)]), text::SM, p.warn));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(6));
        } else {
            st.refused = None;
        }
    }
}

fn status(
    ui: &mut Ui,
    p: &Palette,
    st: &mut ReportUi,
    view: &ReportView,
    out: &mut Vec<ReportEvent>,
) {
    if !st.asked {
        return;
    }
    match &view.state {
        ReportState::Idle => {}
        ReportState::Sending => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.label(txt(t("report.sending"), text::MD, p.fg));
            });
        }
        ReportState::Sent { id } => {
            kit::para(ui, bold(tf("report.sent", &[("id", id)]), text::MD, p.ok));
        }
        ReportState::Saved { path } => {
            kit::para(
                ui,
                bold(
                    tf("report.saved", &[("path", &path.display())]),
                    text::MD,
                    p.ok,
                ),
            );
            if kit::button(ui, p, t("report.openFolder"), false, true).clicked() {
                let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                tracing::info!(target: "desk_ui::report", "report: open folder");
                out.push(ReportEvent::OpenFolder(dir));
            }
        }
        ReportState::Failed { error_key, detail } => {
            let msg = if error_key == NOT_CONFIGURED {
                t("report.error.not_configured").to_owned()
            } else {
                let known = !error_key.is_empty() && t(error_key) != error_key.as_str();
                if known {
                    tf(error_key, &[("detail", detail)])
                } else {
                    tf(
                        "report.error.failed",
                        &[("detail", &format!("{error_key} {detail}").trim())],
                    )
                }
            };
            let color = if error_key == NOT_CONFIGURED {
                p.fg
            } else {
                p.err
            };
            kit::para(ui, bold(msg, text::MD, color));
            // Not configured: the file button is in the row below already.
            if st.configured && error_key != NOT_CONFIGURED {
                save_button(ui, p, st, true, out);
            }
        }
    }
}

/// «Сохранить в файл…»: a save dialog on Windows, `dir` elsewhere.
fn save_button(
    ui: &mut Ui,
    p: &Palette,
    st: &mut ReportUi,
    primary: bool,
    out: &mut Vec<ReportEvent>,
) {
    let can = (HAS_DIALOGS || st.dir.is_some()) && st.saver.is_none();
    if kit::button(ui, p, t("report.saveFile"), primary, can).clicked() {
        let r = st.report();
        tracing::info!(
            target: "desk_ui::report",
            shots = r.screenshots.len(),
            journal = r.include_journal,
            "report: save pressed"
        );
        st.asked = true;
        if let Some(ev) = st.save_as(r) {
            out.push(ev);
        }
    }
}

fn buttons(
    ui: &mut Ui,
    p: &Palette,
    st: &mut ReportUi,
    view: &ReportView,
    busy: bool,
    out: &mut Vec<ReportEvent>,
) {
    let sent = st.asked
        && matches!(
            view.state,
            ReportState::Sent { .. } | ReportState::Saved { .. }
        );
    ui.add_space(space::S2);
    if !sent && !st.configured {
        kit::para(ui, txt(t("report.notConfigured"), text::MD, p.warn));
    }
    ui.horizontal(|ui| {
        if !sent {
            let ready = st.configured
                && !st.subject.trim().is_empty()
                && !st.body.trim().is_empty()
                && !busy;
            if kit::button(ui, p, t("report.send"), st.configured, ready).clicked() {
                let r = st.report();
                tracing::info!(
                    target: "desk_ui::report",
                    from = st.from,
                    shots = r.screenshots.len(),
                    journal = r.include_journal,
                    reply_to = r.reply_to.is_some(),
                    context = r.context.is_some(),
                    "report: send pressed"
                );
                st.asked = true;
                out.push(ReportEvent::Send(r));
            }
            if !st.configured {
                save_button(ui, p, st, true, out);
            }
        }
        let label = if sent {
            t("report.close")
        } else {
            t("report.cancel")
        };
        if kit::button(ui, p, label, false, !busy).clicked() {
            close(st, out);
        }
    });
}

/// Encode a window snapshot as `<dir>/desk-<time>.png`.
fn save_png(dir: &Path, img: &ColorImage) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!(
        "desk-{}.png",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
    ));
    let [w, h] = img.size;
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    wr.write_image_data(&bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// A PNG scaled to `max_h` pixels high (nearest pixel: it is a thumbnail).
fn thumbnail(path: &Path, max_h: u32) -> Option<ColorImage> {
    let file = std::fs::File::open(path).ok()?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return None,
    };
    if w == 0 || h == 0 {
        return None;
    }
    let th = (max_h as usize).min(h);
    let tw = (w * th / h).max(1);
    let stride = info.line_size;
    let mut px = Vec::with_capacity(tw * th);
    for y in 0..th {
        let sy = y * h / th;
        for x in 0..tw {
            let sx = x * w / tw;
            let i = sy * stride + sx * ch;
            let c = match ch {
                4 => egui::Color32::from_rgba_unmultiplied(
                    buf[i],
                    buf[i + 1],
                    buf[i + 2],
                    buf[i + 3],
                ),
                3 => egui::Color32::from_rgb(buf[i], buf[i + 1], buf[i + 2]),
                2 => egui::Color32::from_rgba_unmultiplied(buf[i], buf[i], buf[i], buf[i + 1]),
                _ => egui::Color32::from_gray(buf[i]),
            };
            px.push(c);
        }
    }
    Some(ColorImage::new([tw, th], px))
}

#[cfg(windows)]
fn pick_files() -> Option<mpsc::Receiver<Vec<PathBuf>>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("desk-report-picker".into())
        .spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter(crate::i18n::t("report.pickFilter"), &SHOT_EXT)
                .pick_files()
                .unwrap_or_default();
            let _ = tx.send(picked);
        });
    spawned.ok().map(|_| rx)
}

#[cfg(not(windows))]
fn pick_files() -> Option<mpsc::Receiver<Vec<PathBuf>>> {
    let _ = SHOT_EXT;
    None
}

#[cfg(windows)]
fn save_dialog(name: String) -> Option<mpsc::Receiver<Option<PathBuf>>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("desk-report-save".into())
        .spawn(move || {
            let _ = tx.send(
                rfd::FileDialog::new()
                    .add_filter("zip", &["zip"])
                    .set_file_name(name)
                    .save_file(),
            );
        });
    spawned.ok().map(|_| rx)
}

#[cfg(not(windows))]
fn save_dialog(_name: String) -> Option<mpsc::Receiver<Option<PathBuf>>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_round_trips_through_png_and_shrinks_to_a_thumbnail() {
        let dir = std::env::temp_dir().join(format!("desk-report-test-{}", std::process::id()));
        let img = ColorImage::new([40, 20], vec![egui::Color32::from_rgb(10, 200, 30); 800]);
        let path = save_png(&dir, &img).unwrap();
        let th = thumbnail(&path, 10).unwrap();
        assert_eq!(th.size, [20, 10]);
        assert_eq!(th.pixels[0], egui::Color32::from_rgb(10, 200, 30));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_fills_from_the_context_and_forgets_the_last_report() {
        let mut st = ReportUi {
            dir: Some(PathBuf::from("/r")),
            configured: false,
            ..Default::default()
        };
        st.body = "old".into();
        st.shots.push(PathBuf::from("a.png"));
        let ctx = BugContext {
            title_hint: "tvfix.fail.port_silent".into(),
            version: "0.4.0".into(),
            ..Default::default()
        };
        let (subject, body) = super::super::model::draft_from(&ctx);
        st.open("tvfix", Some(ctx));
        assert!(st.open && st.attach_journal && st.shots.is_empty());
        assert_eq!(
            (st.subject.as_str(), st.body.as_str()),
            (subject.as_str(), body.as_str())
        );
        assert!(st.subject.contains("0.4.0"), "{}", st.subject);
        assert_eq!(st.dir.as_deref(), Some(Path::new("/r")), "the folder stays");
        assert!(!st.configured, "and so does what the build can do");
        st.email = "  ".into();
        assert_eq!(st.report().reply_to, None);
    }
}
