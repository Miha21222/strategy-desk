//! «Справка» (TZ item 23): docs/rust/GUIDE.md, the Rust desk's own guide
//! (README.md stays the Electron app's until the switchover), drawn with the
//! chat's Markdown renderer, with the pictures `build.rs` puts into the exe
//! (cropped kittest snapshots of these screens on the demo vault). A picture is decoded only
//! when it scrolls into view, on its own thread, and every texture goes when
//! the page is left.

use std::collections::HashMap;
use std::sync::{mpsc, Arc, OnceLock};

use eframe::egui::{self, ColorImage, CornerRadius, Frame, Margin, Stroke, TextureHandle, Ui};

use crate::chat::markdown::{self, Doc};
use crate::i18n::t;
use crate::screen::kit::{self, bold, txt};
use crate::screen::shots::decode_png;
use crate::theme::{radius, space, text, Palette};

include!(concat!(env!("OUT_DIR"), "/guide_images.rs"));

/// The guide (docs/rust/GUIDE.md); its picture paths are relative to docs/rust.
const GUIDE: &str = include_str!("../../../../docs/rust/GUIDE.md");

/// The guide without its own `# title` (the page has one).
pub fn body(md: &str) -> &str {
    match md.split_once('\n') {
        Some((first, rest)) if first.starts_with("# ") => rest,
        _ => md,
    }
}

/// A piece of the guide: text, or a picture on a line of its own.
#[derive(Debug, PartialEq)]
pub enum Seg {
    Text(Arc<Doc>),
    Image { alt: String, path: String },
}

/// `![alt](path)` alone on a line.
fn image_line(line: &str) -> Option<(String, String)> {
    let l = line.trim();
    let rest = l.strip_prefix("![")?;
    let (alt, path) = rest.split_once("](")?;
    let path = path.strip_suffix(')')?;
    Some((alt.to_owned(), path.trim().to_owned()))
}

/// The guide cut at its pictures, each text piece parsed once.
pub fn segments(md: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Seg>| {
        if !buf.trim().is_empty() {
            out.push(Seg::Text(Arc::new(Doc::of(buf))));
        }
        buf.clear();
    };
    for line in md.split_inclusive('\n') {
        match image_line(line) {
            Some((alt, path)) => {
                flush(&mut buf, &mut out);
                out.push(Seg::Image { alt, path });
            }
            None => buf.push_str(line),
        }
    }
    flush(&mut buf, &mut out);
    out
}

/// One `## ` section of the guide: its heading and what is under it.
#[derive(Debug, PartialEq)]
pub struct Section {
    /// Empty for the lines before the first heading.
    pub title: String,
    pub segs: Vec<Seg>,
}

/// The guide cut at its `## ` headings (owner's request of 13.12.2026: a
/// table of contents and one card per subject).
pub fn sections(md: &str) -> Vec<Section> {
    let mut out: Vec<(String, String)> = vec![(String::new(), String::new())];
    for line in md.split_inclusive('\n') {
        match line.strip_prefix("## ") {
            Some(h) => out.push((h.trim().to_owned(), String::new())),
            None => out.last_mut().expect("starts with one").1.push_str(line),
        }
    }
    out.into_iter()
        .map(|(title, body)| Section {
            title,
            segs: segments(&body),
        })
        .filter(|s| !s.segs.is_empty())
        .collect()
}

fn guide() -> &'static [Section] {
    static SECS: OnceLock<Vec<Section>> = OnceLock::new();
    SECS.get_or_init(|| sections(body(GUIDE)))
}

/// A screenshot the exe carries: (width, height, PNG bytes).
fn shipped(path: &str) -> Option<(u32, u32, &'static [u8])> {
    GUIDE_IMAGES
        .iter()
        .find(|(p, ..)| *p == path)
        .map(|(_, w, h, b)| (*w, *h, *b))
}

/// What a picture is doing.
enum Tex {
    Decoding,
    Ready(TextureHandle),
    Failed,
}

/// The page's textures, decoded lazily and dropped when the page closes.
pub struct HelpImages {
    map: HashMap<String, Tex>,
    tx: mpsc::Sender<(String, Option<ColorImage>)>,
    rx: mpsc::Receiver<(String, Option<ColorImage>)>,
    /// Decode on the calling thread (tests).
    pub sync: bool,
    /// The section a press in the table of contents asked for.
    pub jump: Option<usize>,
}

impl Default for HelpImages {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            map: HashMap::new(),
            tx,
            rx,
            sync: false,
            jump: None,
        }
    }
}

impl HelpImages {
    /// The page was left: textures and pending decodes go.
    pub fn release(&mut self) {
        if !self.map.is_empty() {
            self.map.clear();
            crate::perf::trace::event("guide_freed", "");
        }
    }

    pub fn live(&self) -> usize {
        self.map
            .values()
            .filter(|t| matches!(t, Tex::Ready(_)))
            .count()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((path, img)) = self.rx.try_recv() {
            self.finish(ctx, path, img);
        }
    }

    fn finish(&mut self, ctx: &egui::Context, path: String, img: Option<ColorImage>) {
        // A decode that lands after the page was left is dropped.
        if !matches!(self.map.get(&path), Some(Tex::Decoding)) {
            return;
        }
        let tex = match img {
            Some(img) => Tex::Ready(ctx.load_texture(
                format!("guide:{path}"),
                img,
                egui::TextureOptions::LINEAR,
            )),
            None => Tex::Failed,
        };
        self.map.insert(path, tex);
    }

    fn request(&mut self, ctx: &egui::Context, path: &str, bytes: &'static [u8]) {
        if self.map.contains_key(path) {
            return;
        }
        self.map.insert(path.to_owned(), Tex::Decoding);
        if self.sync {
            self.finish(ctx, path.to_owned(), decode_png(bytes));
            return;
        }
        let (tx, owned, repaint) = (self.tx.clone(), path.to_owned(), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("desk-guide-png".into())
            .spawn(move || {
                let _ = tx.send((owned, decode_png(bytes)));
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.finish(ctx, path.to_owned(), decode_png(bytes));
        }
    }
}

/// What the page asks of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpEvent {
    OpenWizard,
    /// «Сообщить об ошибке» in the top bar.
    Report,
}

/// The whole page.
pub fn page(ui: &mut Ui, p: &Palette, imgs: &mut HelpImages) -> Option<HelpEvent> {
    imgs.poll(ui.ctx());
    let mut event = None;
    ui.horizontal(|ui| {
        ui.label(bold(t("desk.help.title"), text::TITLE, p.fg));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::button(ui, p, t("conn.set.wizard"), false, true).clicked() {
                event = Some(HelpEvent::OpenWizard);
            }
            if kit::button(ui, p, t("report.open"), false, true).clicked() {
                event = Some(HelpEvent::Report);
            }
        });
    });
    kit::para(ui, txt(t("desk.help.intro"), text::MD, p.fg_muted));
    let secs = guide();
    kit::card(
        ui,
        p,
        Some(t("desk.help.toc")),
        kit::CardKind::Plain,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(space::S8, space::S3);
                for (i, s) in secs.iter().enumerate().filter(|x| !x.1.title.is_empty()) {
                    if kit::link(ui, p, &s.title).clicked() {
                        imgs.jump = Some(i);
                    }
                }
            });
        },
    );
    for (i, sec) in secs.iter().enumerate() {
        if imgs.jump == Some(i) {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
            imgs.jump = None;
        }
        let title = (!sec.title.is_empty()).then_some(sec.title.as_str());
        kit::card(ui, p, title, kit::CardKind::Plain, |ui| {
            ui.spacing_mut().item_spacing.y = space::S6;
            for seg in &sec.segs {
                match seg {
                    Seg::Text(doc) => {
                        ui.vertical(|ui| markdown::show(ui, p, doc));
                    }
                    Seg::Image { alt, path } => image(ui, p, imgs, alt, path),
                }
            }
        });
    }
    event
}

fn image(ui: &mut Ui, p: &Palette, imgs: &mut HelpImages, alt: &str, path: &str) {
    let Some((w, h, bytes)) = shipped(path) else {
        // A picture the exe does not carry: say what it shows.
        Frame::new()
            .fill(p.bg_elev)
            .corner_radius(CornerRadius::same(radius::SM))
            .inner_margin(Margin::symmetric(space::S6 as i8, space::S4 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(txt(alt, text::MD, p.fg_muted));
            });
        return;
    };
    let max_w = ui.available_width().min(w as f32);
    let size = egui::vec2(max_w, max_w * h as f32 / w as f32);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, alt));
    // Decode what is on screen (or about to be), nothing else.
    let near = ui.clip_rect().expand(ui.clip_rect().height());
    if near.intersects(rect) {
        imgs.request(ui.ctx(), path, bytes);
    }
    let painter = ui.painter_at(rect);
    match imgs.map.get(path) {
        Some(Tex::Ready(tex)) => {
            painter.image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        _ => {
            painter.rect_filled(rect, CornerRadius::same(radius::SM), p.bg_elev);
        }
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius::SM),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    ui.label(txt(alt, text::SM, p.fg_muted));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_is_the_rust_desks_and_drops_its_title() {
        let b = body(GUIDE);
        assert!(!b.starts_with("# "));
        assert!(b.contains("## Сначала твой взгляд"));
        // Electron-only parts stay out (the hidden «Не согласен?» included).
        for gone in ["Для продвинутых", "Не согласен?", "Вкладка «Чат»", "Помощь"]
        {
            assert!(!GUIDE.contains(gone), "{gone}");
        }
        // Every subject is a section with its heading in the contents.
        let secs = sections(b);
        assert!(secs[0].title.is_empty(), "the intro has no heading");
        for want in ["Зачем нужен Desk", "Итог дня", "Вопросы и ответы"]
        {
            assert!(secs.iter().any(|s| s.title == want), "{want}");
        }
        assert!(secs.iter().all(|s| !s.segs.is_empty()));
        assert_eq!(body("без заголовка\n"), "без заголовка\n");
    }

    #[test]
    fn every_picture_ships_small() {
        let secs = sections(body(GUIDE));
        let imgs: Vec<&str> = secs
            .iter()
            .flat_map(|s| &s.segs)
            .filter_map(|s| match s {
                Seg::Image { path, .. } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        assert!(imgs.len() >= 5, "{imgs:?}");
        for p in &imgs {
            let (w, _, bytes) = shipped(p).unwrap_or_else(|| panic!("not shipped: {p}"));
            assert!(w <= 1280, "{p}: {w}");
            assert!(decode_png(bytes).is_some(), "{p}");
        }
        let total: usize = GUIDE_IMAGES.iter().map(|(.., b)| b.len()).sum();
        assert!(total < 500_000, "guide pictures: {total} bytes");
    }

    #[test]
    fn image_lines_are_read_alone() {
        assert_eq!(
            image_line("![Утро](guide/01-ask.png)\n"),
            Some(("Утро".into(), "guide/01-ask.png".into()))
        );
        assert_eq!(image_line("текст ![a](b.png)"), None);
    }
}
