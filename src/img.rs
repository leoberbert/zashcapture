//! Pure image helpers: pixel buffers, cropping, freehand masks, scroll stitching, encoders.
//! Nothing here touches the operating system, so everything is unit-tested.

use std::io::Cursor;

#[derive(Clone, Debug, Default)]
pub struct Shot {
    pub w: u32,
    pub h: u32,
    /// RGBA, row-major, straight alpha.
    pub rgba: Vec<u8>,
}

impl Shot {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            rgba: vec![0; (w * h * 4) as usize],
        }
    }
    pub fn filled(w: u32, h: u32, c: [u8; 4]) -> Self {
        let mut s = Self::new(w, h);
        for p in s.rgba.chunks_exact_mut(4) {
            p.copy_from_slice(&c);
        }
        s
    }
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
    #[inline]
    pub fn px(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.w + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
    #[inline]
    pub fn set(&mut self, x: u32, y: u32, c: [u8; 4]) {
        let i = ((y * self.w + x) * 4) as usize;
        self.rgba[i..i + 4].copy_from_slice(&c);
    }
    pub fn row(&self, y: u32) -> &[u8] {
        let s = (y * self.w * 4) as usize;
        &self.rgba[s..s + (self.w * 4) as usize]
    }

    /// Crop to the rectangle (clamped to the image). `None` when empty.
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Shot> {
        let x0 = x.max(0) as u32;
        let y0 = y.max(0) as u32;
        let x1 = ((x + w).max(0) as u32).min(self.w);
        let y1 = ((y + h).max(0) as u32).min(self.h);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let mut out = Shot::new(x1 - x0, y1 - y0);
        for yy in y0..y1 {
            let s = ((yy * self.w + x0) * 4) as usize;
            let e = ((yy * self.w + x1) * 4) as usize;
            let d = (((yy - y0) * out.w) * 4) as usize;
            out.rgba[d..d + (e - s)].copy_from_slice(&self.rgba[s..e]);
        }
        Some(out)
    }

    pub fn rotate90(&self, clockwise: bool) -> Shot {
        let mut o = Shot::new(self.h, self.w);
        for y in 0..self.h {
            for x in 0..self.w {
                let (nx, ny) = if clockwise {
                    (self.h - 1 - y, x)
                } else {
                    (y, self.w - 1 - x)
                };
                o.set(nx, ny, self.px(x, y));
            }
        }
        o
    }
    pub fn flip(&self, horizontal: bool) -> Shot {
        let mut o = Shot::new(self.w, self.h);
        for y in 0..self.h {
            for x in 0..self.w {
                let (nx, ny) = if horizontal {
                    (self.w - 1 - x, y)
                } else {
                    (x, self.h - 1 - y)
                };
                o.set(nx, ny, self.px(x, y));
            }
        }
        o
    }
    #[cfg(test)]
    pub fn resize(&self, nw: u32, nh: u32) -> Shot {
        let nw = nw.max(1);
        let nh = nh.max(1);
        let img = image::RgbaImage::from_raw(self.w, self.h, self.rgba.clone()).unwrap();
        let r = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
        Shot {
            w: nw,
            h: nh,
            rgba: r.into_raw(),
        }
    }
    /// Pixelate a region in place (mosaic block size in pixels).
    pub fn pixelate(&mut self, x: i32, y: i32, w: i32, h: i32, block: u32) {
        let block = block.max(2);
        let x0 = x.max(0) as u32;
        let y0 = y.max(0) as u32;
        let x1 = ((x + w).max(0) as u32).min(self.w);
        let y1 = ((y + h).max(0) as u32).min(self.h);
        let mut by = y0;
        while by < y1 {
            let mut bx = x0;
            while bx < x1 {
                let ex = (bx + block).min(x1);
                let ey = (by + block).min(y1);
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for yy in by..ey {
                    for xx in bx..ex {
                        let p = self.px(xx, yy);
                        r += p[0] as u32;
                        g += p[1] as u32;
                        b += p[2] as u32;
                        n += 1;
                    }
                }
                let c = [(r / n) as u8, (g / n) as u8, (b / n) as u8, 255];
                for yy in by..ey {
                    for xx in bx..ex {
                        self.set(xx, yy, c);
                    }
                }
                bx += block;
            }
            by += block;
        }
    }
    /// Composite over a background colour (for JPEG/BMP, which have no transparency).
    pub fn flatten(&self, bg: [u8; 3]) -> Shot {
        let mut o = self.clone();
        for p in o.rgba.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for i in 0..3 {
                p[i] = ((p[i] as u32 * a + bg[i] as u32 * (255 - a)) / 255) as u8;
            }
            p[3] = 255;
        }
        o
    }
    pub fn has_alpha(&self) -> bool {
        self.rgba.chunks_exact(4).any(|p| p[3] != 255)
    }
    /// Expand canvas by margins filled with a colour; old content moves by (left, top).
    pub fn expand(&self, left: u32, top: u32, right: u32, bottom: u32, c: [u8; 4]) -> Shot {
        let mut o = Shot::filled(self.w + left + right, self.h + top + bottom, c);
        for y in 0..self.h {
            let s = (y * self.w * 4) as usize;
            let d = (((y + top) * o.w + left) * 4) as usize;
            o.rgba[d..d + (self.w * 4) as usize]
                .copy_from_slice(&self.rgba[s..s + (self.w * 4) as usize]);
        }
        o
    }
    /// Draw a drop shadow + border around the picture (edge effect). Returns a larger image.
    pub fn with_border(&self, thickness: u32, color: [u8; 4]) -> Shot {
        self.expand(thickness, thickness, thickness, thickness, color)
    }
}

/// Even-odd polygon fill; returns the bounding-box crop with alpha 0 outside the polygon.
pub fn mask_polygon(src: &Shot, poly: &[(f32, f32)]) -> Option<Shot> {
    if poly.len() < 3 {
        return None;
    }
    let minx = poly
        .iter()
        .map(|p| p.0)
        .fold(f32::MAX, f32::min)
        .floor()
        .max(0.0) as i32;
    let miny = poly
        .iter()
        .map(|p| p.1)
        .fold(f32::MAX, f32::min)
        .floor()
        .max(0.0) as i32;
    let maxx = poly
        .iter()
        .map(|p| p.0)
        .fold(f32::MIN, f32::max)
        .ceil()
        .min(src.w as f32) as i32;
    let maxy = poly
        .iter()
        .map(|p| p.1)
        .fold(f32::MIN, f32::max)
        .ceil()
        .min(src.h as f32) as i32;
    let mut out = src.crop(minx, miny, maxx - minx, maxy - miny)?;
    for y in 0..out.h {
        let yy = (miny + y as i32) as f32 + 0.5;
        let mut xs: Vec<f32> = Vec::new();
        for i in 0..poly.len() {
            let (ax, ay) = poly[i];
            let (bx, by) = poly[(i + 1) % poly.len()];
            if (ay <= yy && by > yy) || (by <= yy && ay > yy) {
                xs.push(ax + (yy - ay) / (by - ay) * (bx - ax));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for x in 0..out.w {
            let xx = (minx + x as i32) as f32 + 0.5;
            let inside = xs
                .chunks(2)
                .any(|c| c.len() == 2 && xx >= c[0] && xx < c[1]);
            if !inside {
                let mut p = out.px(x, y);
                p[3] = 0;
                out.set(x, y, p);
            }
        }
    }
    Some(out)
}

/// Width in pixels (from the left) compared when matching scrolled frames; the rightmost
/// columns are skipped because scrollbars move and fade between frames.
fn compared_width(a: &Shot) -> usize {
    if a.w > 120 {
        (a.w - 24) as usize
    } else {
        a.w as usize
    }
}

/// Rows match when at most a handful of pixels differ: blinking carets and hover effects
/// must not defeat the match, while genuinely different text lines differ in many more.
const NOISE_PIXELS: usize = 4;

fn rows_equal(a: &Shot, ya: u32, b: &Shot, yb: u32, tol: u8) -> bool {
    let n = compared_width(a) * 4;
    let ra = &a.row(ya)[..n];
    let rb = &b.row(yb)[..n];
    if tol == 0 {
        return ra == rb;
    }
    let mut bad = 0;
    for (p, q) in ra.chunks_exact(4).zip(rb.chunks_exact(4)) {
        if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > tol) {
            bad += 1;
            if bad > NOISE_PIXELS {
                return false;
            }
        }
    }
    true
}

/// How far the content moved between two successive frames of a scrolled view.
/// Returns `d` (1..h) such that row y of `b` equals row y+d of `a`.
pub fn find_scroll_shift(a: &Shot, b: &Shot) -> Option<u32> {
    if a.w != b.w || a.h != b.h || a.h < 8 {
        return None;
    }
    let h = a.h;
    let mut best: Option<(u32, f32)> = None;
    for d in 1..h {
        let n = h - d;
        if n < (h / 8).max(4) {
            break;
        }
        let probes = [0, n / 3, n / 2, (n * 2) / 3, n - 1];
        if !probes.iter().all(|&y| rows_equal(b, y, a, y + d, 6)) {
            continue;
        }
        let ok = (0..n).filter(|&y| rows_equal(b, y, a, y + d, 6)).count() as f32;
        let score = ok / n as f32;
        if score >= 0.9 {
            match best {
                Some((_, s)) if s >= score => {}
                _ => best = Some((d, score)),
            }
            if score > 0.995 {
                break;
            }
        }
    }
    best.map(|b| b.0)
}

/// True when two frames show the same content (scrollbar margin ignored).
pub fn same_frame(a: &Shot, b: &Shot) -> bool {
    if a.w != b.w || a.h != b.h {
        return false;
    }
    (0..a.h).all(|y| rows_equal(a, y, b, y, 6))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Push {
    /// The frame extended the picture by this many rows.
    Added(u32),
    /// The content did not move: the end of the scrollable area was reached.
    Same,
    /// The frame moved but the overlap with the previous one could not be found.
    NoOverlap,
}

/// Stitches successive frames of a vertically scrolled region into one tall picture.
pub struct Stitcher {
    pub out: Shot,
    last: Shot,
}

impl Stitcher {
    pub fn new(first: Shot) -> Self {
        Self {
            out: first.clone(),
            last: first,
        }
    }
    pub fn push(&mut self, frame: Shot) -> Push {
        if same_frame(&self.last, &frame) {
            return Push::Same;
        }
        let Some(d) = find_scroll_shift(&self.last, &frame) else {
            return Push::NoOverlap;
        };
        let add = frame
            .crop(0, (frame.h - d) as i32, frame.w as i32, d as i32)
            .unwrap();
        self.out.rgba.extend_from_slice(&add.rgba);
        self.out.h += d;
        self.last = frame;
        Push::Added(d)
    }
}

// ---------- encoders ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Format {
    Png,
    Jpeg,
    Bmp,
    Gif,
    Tiff,
    Pdf,
}

impl Format {
    #[cfg(test)]
    pub const ALL: [Format; 6] = [
        Format::Png,
        Format::Jpeg,
        Format::Bmp,
        Format::Gif,
        Format::Tiff,
        Format::Pdf,
    ];
    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Bmp => "bmp",
            Format::Gif => "gif",
            Format::Tiff => "tif",
            Format::Pdf => "pdf",
        }
    }
    pub fn from_ext(e: &str) -> Option<Format> {
        match e.to_ascii_lowercase().as_str() {
            "png" => Some(Format::Png),
            "jpg" | "jpeg" => Some(Format::Jpeg),
            "bmp" => Some(Format::Bmp),
            "gif" => Some(Format::Gif),
            "tif" | "tiff" => Some(Format::Tiff),
            "pdf" => Some(Format::Pdf),
            _ => None,
        }
    }
}

pub fn encode_jpeg(s: &Shot, quality: u8) -> Result<Vec<u8>, String> {
    let f = s.flatten([255, 255, 255]);
    let mut rgb = Vec::with_capacity((f.w * f.h * 3) as usize);
    for p in f.rgba.chunks_exact(4) {
        rgb.extend_from_slice(&p[..3]);
    }
    let mut out = Vec::new();
    let mut enc =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    enc.encode(&rgb, f.w, f.h, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

pub fn encode(s: &Shot, fmt: Format, jpeg_quality: u8) -> Result<Vec<u8>, String> {
    if s.is_empty() {
        return Err("Imagem vazia".into());
    }
    match fmt {
        Format::Jpeg => encode_jpeg(s, jpeg_quality),
        Format::Pdf => make_pdf(s, jpeg_quality),
        _ => {
            let flat;
            let src = if fmt == Format::Bmp {
                flat = s.flatten([255, 255, 255]);
                &flat
            } else {
                s
            };
            let img = image::RgbaImage::from_raw(src.w, src.h, src.rgba.clone())
                .ok_or("Buffer inválido")?;
            let f = match fmt {
                Format::Png => image::ImageFormat::Png,
                Format::Bmp => image::ImageFormat::Bmp,
                Format::Gif => image::ImageFormat::Gif,
                Format::Tiff => image::ImageFormat::Tiff,
                _ => unreachable!(),
            };
            let mut cur = Cursor::new(Vec::new());
            img.write_to(&mut cur, f).map_err(|e| e.to_string())?;
            Ok(cur.into_inner())
        }
    }
}

pub fn decode(bytes: &[u8]) -> Result<Shot, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| e.to_string())?
        .to_rgba8();
    Ok(Shot {
        w: img.width(),
        h: img.height(),
        rgba: img.into_raw(),
    })
}

/// One-page PDF with the picture embedded as a JPEG (DCT) stream. Page = image size at 96 dpi.
pub fn make_pdf(s: &Shot, quality: u8) -> Result<Vec<u8>, String> {
    let jpg = encode_jpeg(s, quality)?;
    let pw = s.w as f32 * 72.0 / 96.0;
    let ph = s.h as f32 * 72.0 / 96.0;
    let mut out: Vec<u8> = Vec::new();
    let mut offs: Vec<usize> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    fn obj(out: &mut Vec<u8>, offs: &mut Vec<usize>, body: &[u8]) {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offs.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    obj(&mut out, &mut offs, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(
        &mut out,
        &mut offs,
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    );
    obj(
        &mut out,
        &mut offs,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .as_bytes(),
    );
    let mut img = format!(
        "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        s.w,
        s.h,
        jpg.len()
    )
    .into_bytes();
    img.extend_from_slice(&jpg);
    img.extend_from_slice(b"\nendstream");
    obj(&mut out, &mut offs, &img);
    let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q");
    obj(
        &mut out,
        &mut offs,
        format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            content.len(),
            content
        )
        .as_bytes(),
    );
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1).as_bytes());
    for o in &offs {
        out.extend_from_slice(format!("{:010} 00000 n \n", o).as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            offs.len() + 1,
            xref
        )
        .as_bytes(),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32, off: u32) -> Shot {
        let mut s = Shot::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = (y + off) * 7 + x * 3;
                s.set(
                    x,
                    y,
                    [
                        (v % 251) as u8,
                        ((v * 5) % 241) as u8,
                        ((v * 11) % 239) as u8,
                        255,
                    ],
                );
            }
        }
        s
    }

    #[test]
    fn crop_clamps() {
        let s = gradient(10, 10, 0);
        let c = s.crop(-5, -5, 8, 8).unwrap();
        assert_eq!((c.w, c.h), (3, 3));
        assert!(s.crop(20, 20, 5, 5).is_none());
    }

    #[test]
    fn rotate_roundtrip() {
        let s = gradient(7, 5, 0);
        assert_eq!(s.rotate90(true).rotate90(false).rgba, s.rgba);
        assert_eq!(s.flip(true).flip(true).rgba, s.rgba);
    }

    #[test]
    fn stitch_finds_shift() {
        let a = gradient(40, 60, 0);
        let b = gradient(40, 60, 25);
        assert_eq!(find_scroll_shift(&a, &b), Some(25));
        let mut st = Stitcher::new(a);
        assert_eq!(st.push(b), Push::Added(25));
        assert_eq!(st.out.h, 85);
        assert_eq!(st.out.rgba, gradient(40, 85, 0).rgba);
    }

    #[test]
    fn stitch_stops_at_end() {
        let a = gradient(40, 60, 0);
        let mut st = Stitcher::new(a.clone());
        assert_eq!(st.push(a), Push::Same);
    }

    /// A page of near-identical text lines (only a small "number" block differs per line).
    fn text_page(lines: u32) -> Shot {
        let line_h = 12;
        let mut s = Shot::filled(200, lines * line_h, [30, 30, 30, 255]);
        for l in 0..lines {
            for r in 0..8 {
                for x in 40..170 {
                    if (x / 3 + r) % 2 == 0 {
                        s.set(x, l * line_h + 2 + r, [220, 220, 220, 255]);
                    }
                }
                for x in 10..30 {
                    let on = ((l * 7 + x * 13 + r * 5) ^ l) % 3 == 0;
                    if on {
                        s.set(x, l * line_h + 2 + r, [255, 200, 0, 255]);
                    }
                }
            }
        }
        s
    }

    #[test]
    fn stitch_rebuilds_repetitive_page_despite_caret_noise() {
        let page = text_page(40);
        let view_h = 120;
        let step = 36; // three lines
        let mut st = Stitcher::new(page.crop(0, 0, 200, view_h as i32).unwrap());
        let mut y = step;
        while y + view_h <= page.h {
            let mut f = page.crop(0, y as i32, 200, view_h as i32).unwrap();
            f.set(10, 30, [255, 255, 255, 255]); // blinking caret
            f.set(10, 31, [255, 255, 255, 255]);
            assert_eq!(st.push(f), Push::Added(step));
            y += step;
        }
        assert_eq!(
            st.out.rgba,
            page.crop(0, 0, 200, (y - step + view_h) as i32)
                .unwrap()
                .rgba
        );
    }

    #[test]
    fn polygon_mask_triangle() {
        let s = Shot::filled(20, 20, [10, 20, 30, 255]);
        let m = mask_polygon(&s, &[(2.0, 2.0), (18.0, 2.0), (2.0, 18.0)]).unwrap();
        assert_eq!(m.px(1, 1)[3], 255);
        assert_eq!(m.px(m.w - 1, m.h - 1)[3], 0);
    }

    #[test]
    fn encoders_roundtrip() {
        let s = gradient(33, 21, 3);
        for f in Format::ALL {
            let b = encode(&s, f, 90).unwrap();
            assert!(!b.is_empty(), "{f:?}");
            if f != Format::Pdf {
                let d = decode(&b).unwrap();
                assert_eq!((d.w, d.h), (33, 21), "{f:?}");
            } else {
                assert!(b.starts_with(b"%PDF-1.4"));
                assert!(b.ends_with(b"%%EOF\n"));
            }
        }
        let png = decode(&encode(&s, Format::Png, 90).unwrap()).unwrap();
        assert_eq!(png.rgba, s.rgba);
    }

    #[test]
    fn pixelate_blocks_equal() {
        let mut s = gradient(16, 16, 0);
        s.pixelate(0, 0, 16, 16, 8);
        assert_eq!(s.px(0, 0), s.px(7, 7));
        assert_ne!(s.px(0, 0), s.px(8, 8));
    }

    #[test]
    fn expand_and_resize() {
        let s = gradient(10, 10, 0);
        let e = s.expand(2, 3, 4, 5, [1, 2, 3, 255]);
        assert_eq!((e.w, e.h), (16, 18));
        assert_eq!(e.px(2, 3), s.px(0, 0));
        assert_eq!(s.resize(5, 5).w, 5);
    }
}
