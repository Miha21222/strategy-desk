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
    Image {
        alt: String,
        path: String,
        marks: Vec<Mark>,
    },
}

/// A numbered mark on a picture and its line in the legend under it (owner,
/// 13.12.2026 19:38: the picture and the text are tied by numbers). In
/// GUIDE.md it is a line `@N x y text` right after the picture; x and y are
/// fractions of the picture's width and height.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub n: u32,
    pub x: f32,
    pub y: f32,
    pub text: String,
}

/// `@N x y text`.
fn mark_line(line: &str) -> Option<Mark> {
    let rest = line.trim().strip_prefix('@')?;
    let mut it = rest.splitn(4, ' ');
    let n = it.next()?.parse().ok()?;
    let x: f32 = it.next()?.parse().ok()?;
    let y: f32 = it.next()?.parse().ok()?;
    let text = it.next()?.trim().to_owned();
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) && !text.is_empty()).then_some(Mark {
        n,
        x,
        y,
        text,
    })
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
        if let Some(m) = mark_line(line) {
            // Marks belong to the picture just above them (blank lines between are fine).
            if let (Some(Seg::Image { marks, .. }), true) = (out.last_mut(), buf.trim().is_empty())
            {
                marks.push(m);
                continue;
            }
        }
        match image_line(line) {
            Some((alt, path)) => {
                flush(&mut buf, &mut out);
                out.push(Seg::Image {
                    alt,
                    path,
                    marks: Vec::new(),
                });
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
    /// The section at the top of the window (lit in the contents).
    pub current: usize,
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
            current: 0,
        }
    }
}

impl HelpImages {
    /// Open the page at a `## ` section (the «?» of a block asks for it).
    pub fn jump_to(&mut self, title: &str) {
        if let Some(i) = guide().iter().position(|s| s.title == title) {
            self.jump = Some(i);
            self.current = i;
        }
    }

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

/// The contents column is shown beside the text from this width of the page.
const SIDE_FROM: f32 = 900.0;
const TOC_W: f32 = 210.0;
/// The widest the text column gets (as the settings page).
const TEXT_W: f32 = 860.0;

/// The whole page. It scrolls by itself: the title and the contents stay
/// where they are, only the sections move (owner, 13.12.2026 19:38).
pub fn page(ui: &mut Ui, p: &Palette, imgs: &mut HelpImages) -> Option<HelpEvent> {
    imgs.poll(ui.ctx());
    let mut event = None;
    let secs = guide();
    let side = ui.available_width() >= SIDE_FROM;
    let full = ui.available_width() - space::S6;
    let w = full.min(if side {
        TOC_W + space::S12 + TEXT_W
    } else {
        TEXT_W
    });
    let mut col = ui.available_rect_before_wrap();
    col.min.x += ((full - w) / 2.0).max(0.0);
    col.max.x = col.min.x + w;
    ui.scope_builder(egui::UiBuilder::new().max_rect(col), |ui| {
        ui.set_max_width(w);
        ui.spacing_mut().item_spacing.y = space::S6;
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
        if side {
            let rest = ui.available_rect_before_wrap();
            let mut left = rest;
            left.max.x = left.min.x + TOC_W;
            let mut right = rest;
            right.min.x = left.max.x + space::S12;
            ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("help-toc")
                    .auto_shrink(false)
                    .show(ui, |ui| toc(ui, p, secs, imgs, true));
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
                body_scroll(ui, p, secs, imgs)
            });
        } else {
            toc(ui, p, secs, imgs, false);
            body_scroll(ui, p, secs, imgs);
        }
    });
    event
}

/// The contents: a column beside the text, or a wrapped strip above it in a
/// narrow window. The section on screen is lit.
fn toc(ui: &mut Ui, p: &Palette, secs: &[Section], imgs: &mut HelpImages, column: bool) {
    let item = |ui: &mut Ui, imgs: &mut HelpImages, i: usize, s: &Section| {
        let on = imgs.current == i;
        let label = if on {
            bold(&s.title, text::MD, p.accent)
        } else {
            txt(&s.title, text::MD, p.fg_muted)
        };
        let mut b = egui::Button::new(label)
            .frame(on)
            .frame_when_inactive(on)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(radius::SM));
        if on {
            b = b.fill(p.accent_soft);
        }
        if column {
            b = b.wrap().min_size(egui::vec2(ui.available_width(), 0.0));
        }
        if ui.add(b).clicked() {
            imgs.jump = Some(i);
            imgs.current = i;
        }
    };
    let list = secs.iter().enumerate().filter(|x| !x.1.title.is_empty());
    if column {
        ui.label(bold(t("desk.help.toc"), text::SM, p.fg_muted));
        ui.spacing_mut().item_spacing.y = space::S1;
        ui.spacing_mut().button_padding = egui::vec2(space::S4, space::S2);
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for (i, s) in list {
                item(ui, imgs, i, s);
            }
        });
    } else {
        Frame::new()
            .fill(p.bg_elev)
            .corner_radius(CornerRadius::same(radius::SM))
            .inner_margin(Margin::symmetric(space::S4 as i8, space::S3 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(space::S3, space::S2);
                    for (i, s) in list {
                        item(ui, imgs, i, s);
                    }
                });
            });
    }
}

fn body_scroll(ui: &mut Ui, p: &Palette, secs: &[Section], imgs: &mut HelpImages) {
    let out = kit::page_scroll(ui, "help-body").show(ui, |ui| {
        ui.set_max_width(ui.available_width() - space::S6);
        ui.spacing_mut().item_spacing.y = space::S6;
        // The section whose heading has passed the top of the window.
        let line = ui.clip_rect().top() + 48.0;
        let mut current = None;
        for (i, sec) in secs.iter().enumerate() {
            if imgs.jump == Some(i) {
                ui.scroll_to_cursor(Some(egui::Align::TOP));
                imgs.jump = None;
            }
            if !sec.title.is_empty() && (ui.cursor().top() <= line || current.is_none()) {
                current = Some(i);
            }
            let title = (!sec.title.is_empty()).then_some(sec.title.as_str());
            kit::card(ui, p, title, kit::CardKind::Doc, |ui| {
                ui.spacing_mut().item_spacing.y = space::S6;
                for seg in &sec.segs {
                    match seg {
                        Seg::Text(doc) => {
                            ui.vertical(|ui| markdown::show(ui, p, doc));
                        }
                        Seg::Image { alt, path, marks } => image(ui, p, imgs, alt, path, marks),
                    }
                }
            });
        }
        if let Some(c) = current {
            if imgs.current != c && imgs.jump.is_none() {
                imgs.current = c;
                ui.ctx().request_repaint();
            }
        }
        ui.add_space(40.0);
    });
    kit::to_top(ui, p, "help-body", &out);
}

/// The yellow of a mark (the same in both themes: it lies on a picture).
const MARK: egui::Color32 = egui::Color32::from_rgb(0xFF, 0xD6, 0x0A);
const MARK_FG: egui::Color32 = egui::Color32::from_rgb(0x1A, 0x1A, 0x1A);

fn mark_dot(painter: &egui::Painter, c: egui::Pos2, n: u32, r: f32) {
    painter.circle_filled(c, r + 1.5, egui::Color32::from_black_alpha(90));
    painter.circle_filled(c, r, MARK);
    painter.text(
        c,
        egui::Align2::CENTER_CENTER,
        n.to_string(),
        egui::FontId::new(r * 1.2, crate::fonts::bold()),
        MARK_FG,
    );
}

fn image(ui: &mut Ui, p: &Palette, imgs: &mut HelpImages, alt: &str, path: &str, marks: &[Mark]) {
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
    if matches!(imgs.map.get(path), Some(Tex::Ready(_))) {
        for m in marks {
            let c = rect.min + egui::vec2(m.x * rect.width(), m.y * rect.height());
            mark_dot(&painter, c, m.n, 11.0);
        }
    }
    ui.label(txt(alt, text::SM, p.fg_muted));
    for m in marks {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = space::S4;
            let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
            mark_dot(ui.painter(), r.center(), m.n, 10.0);
            ui.add(egui::Label::new(txt(&m.text, text::BASE, p.fg)).wrap());
        });
    }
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
        let segs = segments(
            "![a](b.png)\n\n@1 0.5 0.25 Шкала.\n@2 1.5 0 мимо\nтекст\n@3 0.1 0.1 не метка\n",
        );
        match &segs[0] {
            Seg::Image { marks, .. } => {
                assert_eq!(marks.len(), 1);
                assert_eq!((marks[0].n, marks[0].x, marks[0].y), (1, 0.5, 0.25));
                assert_eq!(marks[0].text, "Шкала.");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(segs.len(), 2, "a mark away from its picture stays text");
        assert_eq!(image_line("текст ![a](b.png)"), None);
    }
}
