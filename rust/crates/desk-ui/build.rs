//! Prepares the screenshots of «Справка» (the usage part of README.md): every
//! PNG that part refers to is box-downscaled to at most 1280 px wide and
//! re-encoded, so the exe carries ~0.9 MB instead of ~2.2 MB of pictures.
//! Writes `$OUT_DIR/guide_images.rs` (a table of path, size and bytes); with
//! no README or no images the table is empty and the guide shows text only.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// The first line of the usage part (sections 1–4 are installation).
const USAGE_MARKER: &str = "## 5. Главный экран";
const MAX_W: usize = 1280;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let root = manifest.join("../../..");
    let readme = root.join("README.md");
    println!("cargo:rerun-if-changed={}", readme.display());
    println!("cargo:rerun-if-changed=build.rs");
    let md = fs::read_to_string(&readme).unwrap_or_default();
    let mut table =
        String::from("pub(crate) static GUIDE_IMAGES: &[(&str, u32, u32, &[u8])] = &[\n");
    for rel in usage_images(&md) {
        let src = root.join(&rel);
        println!("cargo:rerun-if-changed={}", src.display());
        let Some((w, h, png)) = fs::read(&src).ok().and_then(|b| shrink(&b)) else {
            println!("cargo:warning=guide image skipped: {rel}");
            continue;
        };
        let name = rel.replace(['/', '\\'], "_");
        let dst = out.join(&name);
        if fs::write(&dst, png).is_err() {
            continue;
        }
        let _ = writeln!(
            table,
            "    ({rel:?}, {w}, {h}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{name}\"))),"
        );
    }
    table.push_str("];\n");
    let _ = fs::write(out.join("guide_images.rs"), table);
}

/// `![alt](path.png)` lines of the usage part, in order, without repeats.
fn usage_images(md: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let start = md.lines().position(|l| l.trim_end() == USAGE_MARKER);
    for line in md.lines().skip(start.unwrap_or(0)) {
        let l = line.trim();
        if let (true, Some(open)) = (l.starts_with("!["), l.find("](")) {
            let path = l[open + 2..].trim_end_matches(')').trim();
            if path.ends_with(".png") && !v.iter().any(|x| x == path) && is_safe(path) {
                v.push(path.to_owned());
            }
        }
    }
    v
}

/// A path inside the repository, never `..` or absolute.
fn is_safe(p: &str) -> bool {
    let p = Path::new(p);
    p.is_relative()
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

/// PNG → box-downscaled RGB(A) PNG, whole factor, ≤ `MAX_W` wide.
fn shrink(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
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
    let k = w.div_ceil(MAX_W).max(1);
    let (sw, sh) = (w / k, h / k);
    let opaque = ch == 3 || ch == 1 || buf.chunks(ch).all(|p| p[ch - 1] == 255);
    let oc = if opaque { 3 } else { 4 };
    let mut out = vec![0u8; sw * sh * oc];
    for y in 0..sh {
        for x in 0..sw {
            let mut acc = [0u32; 4];
            for dy in 0..k {
                for dx in 0..k {
                    let i = ((y * k + dy) * w + x * k + dx) * ch;
                    let px = &buf[i..i + ch];
                    let (r, g, b, a) = match ch {
                        4 => (px[0], px[1], px[2], px[3]),
                        3 => (px[0], px[1], px[2], 255),
                        2 => (px[0], px[0], px[0], px[1]),
                        _ => (px[0], px[0], px[0], 255),
                    };
                    acc[0] += u32::from(r);
                    acc[1] += u32::from(g);
                    acc[2] += u32::from(b);
                    acc[3] += u32::from(a);
                }
            }
            let n = (k * k) as u32;
            let o = (y * sw + x) * oc;
            for c in 0..oc {
                out[o + c] = ((acc[c] + n / 2) / n) as u8;
            }
        }
    }
    let mut png_out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_out, sw as u32, sh as u32);
        enc.set_color(if opaque {
            png::ColorType::Rgb
        } else {
            png::ColorType::Rgba
        });
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(&out).ok()?;
    }
    Some((sw, sh, png_out))
}
