//! «Справка» (TZ item 23): the usage part of README.md — the same guide the
//! repository shows — drawn with the chat's Markdown renderer, with the
//! screenshots `build.rs` re-encoded into the exe. A picture is decoded only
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

/// The user guide (repository root).
const README: &str = include_str!("../../../../README.md");

/// The first line of the usage part; sections 1–4 are installation.
pub const USAGE_MARKER: &str = "## 5. Главный экран";

/// The guide on GitHub, for the animations the exe does not carry.
pub const GUIDE_URL: &str = "https://github.com/Miha21222/strategy-desk#readme";

/// Everything from the usage marker on; the whole guide if the marker moved
/// (a longer page beats an empty one).
pub fn usage(md: &str) -> &str {
    let mut at = 0;
    for line in md.split_inclusive('\n') {
        if line.trim_end() == USAGE_MARKER {
            return &md[at..];
        }
        at += line.len();
    }
    md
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

fn guide() -> &'static [Seg] {
    static SEGS: OnceLock<Vec<Seg>> = OnceLock::new();
    SEGS.get_or_init(|| segments(usage(README)))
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
}

impl Default for HelpImages {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            map: HashMap::new(),
            tx,
            rx,
            sync: false,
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
        });
    });
    kit::para(ui, txt(t("desk.help.intro"), text::MD, p.fg_muted));
    for seg in guide() {
        match seg {
            Seg::Text(doc) => {
                ui.vertical(|ui| markdown::show(ui, p, doc));
            }
            Seg::Image { alt, path } => image(ui, p, imgs, alt, path),
        }
    }
    if kit::link(ui, p, t("desk.help.github")).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(GUIDE_URL));
    }
    event
}

fn image(ui: &mut Ui, p: &Palette, imgs: &mut HelpImages, alt: &str, path: &str) {
    let Some((w, h, bytes)) = shipped(path) else {
        // An animation (or a picture the exe does not carry): say what it shows.
        Frame::new()
            .fill(p.bg_elev)
            .corner_radius(CornerRadius::same(radius::SM))
            .inner_margin(Margin::symmetric(space::S6 as i8, space::S4 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(bold(alt, text::MD, p.fg));
                if kit::link(ui, p, t("desk.help.animation")).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(GUIDE_URL));
                }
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
    fn the_usage_part_starts_at_the_main_screen() {
        let u = usage(README);
        assert!(u.starts_with(USAGE_MARKER), "{}", &u[..u.len().min(40)]);
        assert!(!u.contains("### 3.2. Запустить установщик"));
        assert_eq!(usage("# нет маркера\n"), "# нет маркера\n");
    }

    #[test]
    fn pictures_split_the_text_and_ship_downscaled() {
        let segs = segments(usage(README));
        let imgs: Vec<&str> = segs
            .iter()
            .filter_map(|s| match s {
                Seg::Image { path, .. } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        assert!(imgs.contains(&"docs/guide/img/02-desk-after-read.png"));
        assert!(
            imgs.iter().any(|p| p.ends_with(".gif")),
            "animations stay as notes"
        );
        // Every PNG the part shows is in the exe, at most 1280 px wide, and
        // the whole set stays small.
        for p in imgs.iter().filter(|p| p.ends_with(".png")) {
            let (w, _, bytes) = shipped(p).unwrap_or_else(|| panic!("not shipped: {p}"));
            assert!(w <= 1280, "{p}: {w}");
            assert!(decode_png(bytes).is_some(), "{p}");
        }
        let total: usize = GUIDE_IMAGES.iter().map(|(.., b)| b.len()).sum();
        assert!(total < 1_200_000, "guide pictures: {total} bytes");
    }

    #[test]
    fn image_lines_are_read_alone() {
        assert_eq!(
            image_line("![Главный экран](docs/guide/img/02.png)\n"),
            Some(("Главный экран".into(), "docs/guide/img/02.png".into()))
        );
        assert_eq!(image_line("текст ![a](b.png)"), None);
    }
}
