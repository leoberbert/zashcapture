//! Pure image effects on `Shot`: colour adjustments, filters, edge/watermark effects,
//! captions and multi-image helpers. Nothing here touches the OS.
//!
//! Conventions: all functions return a new `Shot` (the source is never modified).
//! `sel` is an optional `(x, y, w, h)` rectangle in image pixels, clamped to the image;
//! `None` means the whole image. A selection that lies fully outside the image leaves
//! the picture unchanged. Alpha is preserved by colour/filter operations unless stated.

#![allow(dead_code)]

use crate::img::Shot;
use std::cmp::{max, min};

pub type Sel = Option<(i32, i32, i32, i32)>;

// ───────────────────────────── helpers ─────────────────────────────

/// Clamp a rectangle to a `shot_w` x `shot_h` image. `None` when the result is empty.
pub fn clamp_rect(
    shot_w: u32,
    shot_h: u32,
    rect: (i32, i32, i32, i32),
) -> Option<(u32, u32, u32, u32)> {
    let (x, y, w, h) = rect;
    if w <= 0 || h <= 0 {
        return None;
    }
    let x0 = (x as i64).max(0);
    let y0 = (y as i64).max(0);
    let x1 = (x as i64 + w as i64).min(shot_w as i64);
    let y1 = (y as i64 + h as i64).min(shot_h as i64);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Resolve an optional selection: `Some(Some(rect))` use rect, `Some(None)`-like = whole, `None` = empty.
fn region(src: &Shot, sel: Sel) -> Option<(u32, u32, u32, u32)> {
    if src.is_empty() {
        return None;
    }
    match sel {
        None => Some((0, 0, src.w, src.h)),
        Some(r) => clamp_rect(src.w, src.h, r),
    }
}

/// Apply `f` to every pixel (4 bytes) inside the selection of a copy of `src`.
fn map_pixels(src: &Shot, sel: Sel, mut f: impl FnMut(&mut [u8])) -> Shot {
    let mut out = src.clone();
    if let Some((x, y, w, h)) = region(src, sel) {
        let stride = src.w as usize * 4;
        for row in y..y + h {
            let s = row as usize * stride + x as usize * 4;
            for p in out.rgba[s..s + w as usize * 4].chunks_exact_mut(4) {
                f(p);
            }
        }
    }
    out
}

/// Run a whole-image filter on the selection only and paste the result back.
fn process_region(src: &Shot, sel: Sel, f: impl Fn(&Shot) -> Shot) -> Shot {
    let Some((x, y, w, h)) = region(src, sel) else {
        return src.clone();
    };
    if x == 0 && y == 0 && w == src.w && h == src.h {
        return f(src);
    }
    let Some(crop) = src.crop(x as i32, y as i32, w as i32, h as i32) else {
        return src.clone();
    };
    let res = f(&crop);
    let mut out = src.clone();
    let stride = src.w as usize * 4;
    for r in 0..h as usize {
        let d = (y as usize + r) * stride + x as usize * 4;
        let s = r * w as usize * 4;
        out.rgba[d..d + w as usize * 4].copy_from_slice(&res.rgba[s..s + w as usize * 4]);
    }
    out
}

/// Straight-alpha "source over destination" of colour `s` with alpha `a` onto pixel `d`.
#[inline]
fn over(d: &mut [u8], s: [u8; 3], a: u32) {
    if a == 0 {
        return;
    }
    if a >= 255 {
        d[..3].copy_from_slice(&s);
        d[3] = 255;
        return;
    }
    let da = d[3] as u32;
    if da == 0 {
        d[..3].copy_from_slice(&s);
        d[3] = a as u8;
        return;
    }
    let t = da * (255 - a) / 255;
    let oa = a + t;
    for i in 0..3 {
        d[i] = ((s[i] as u32 * a + d[i] as u32 * t + oa / 2) / oa) as u8;
    }
    d[3] = oa as u8;
}

/// Composite `src` onto `dst` at (x, y) (may be partly outside) with extra opacity 0..=255.
fn blit_over(dst: &mut Shot, src: &Shot, x: i32, y: i32, opacity: u32) {
    for sy in 0..src.h as i32 {
        let dy = y as i64 + sy as i64;
        if dy < 0 || dy >= dst.h as i64 {
            continue;
        }
        for sx in 0..src.w as i32 {
            let dx = x as i64 + sx as i64;
            if dx < 0 || dx >= dst.w as i64 {
                continue;
            }
            let si = ((sy as u32 * src.w + sx as u32) * 4) as usize;
            let p = &src.rgba[si..si + 4];
            let a = (p[3] as u32 * opacity + 127) / 255;
            let di = ((dy as u32 * dst.w + dx as u32) * 4) as usize;
            over(&mut dst.rgba[di..di + 4], [p[0], p[1], p[2]], a);
        }
    }
}

#[inline]
fn clamp_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Rec.601 luma, integer: `(299 R + 587 G + 114 B + 500) / 1000` (pure red -> 76).
#[inline]
fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((299 * r as u32 + 587 * g as u32 + 114 * b as u32 + 500) / 1000) as u8
}

// ───────────────────────────── colour effects ─────────────────────────────

/// Grayscale using [`luma`]; alpha preserved.
pub fn grayscale(src: &Shot, sel: Sel) -> Shot {
    map_pixels(src, sel, |p| {
        let l = luma(p[0], p[1], p[2]);
        p[0] = l;
        p[1] = l;
        p[2] = l;
    })
}

/// Classic sepia tone matrix; alpha preserved.
pub fn sepia(src: &Shot, sel: Sel) -> Shot {
    map_pixels(src, sel, |p| {
        let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
        p[0] = clamp_u8(0.393 * r + 0.769 * g + 0.189 * b);
        p[1] = clamp_u8(0.349 * r + 0.686 * g + 0.168 * b);
        p[2] = clamp_u8(0.272 * r + 0.534 * g + 0.131 * b);
    })
}

/// Invert RGB; alpha preserved.
pub fn negative(src: &Shot, sel: Sel) -> Shot {
    map_pixels(src, sel, |p| {
        p[0] = 255 - p[0];
        p[1] = 255 - p[1];
        p[2] = 255 - p[2];
    })
}

/// Parameters of [`adjust_colors`]. `Default` is the identity.
#[derive(Clone, Copy, Debug)]
pub struct Adjust {
    /// -100..=100
    pub brightness: i32,
    /// -100..=100
    pub contrast: i32,
    /// 0.1..=5.0 (>1 brightens midtones)
    pub gamma: f32,
    /// -180..=180 degrees
    pub hue: i32,
    /// -100..=100
    pub saturation: i32,
    /// Channel balance, -100..=100 each.
    pub red: i32,
    pub green: i32,
    pub blue: i32,
}

impl Default for Adjust {
    fn default() -> Self {
        Adjust {
            brightness: 0,
            contrast: 0,
            gamma: 1.0,
            hue: 0,
            saturation: 0,
            red: 0,
            green: 0,
            blue: 0,
        }
    }
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let l = (mx + mn) / 2.0;
    let d = mx - mn;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - mx - mn)
    } else {
        d / (mx + mn)
    };
    let h = if mx == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let hh = h / 360.0;
    (f(hh + 1.0 / 3.0), f(hh), f(hh - 1.0 / 3.0))
}

/// Brightness, contrast, gamma, channel balance (via per-channel lookup tables, in that
/// order) followed by hue rotation and saturation scaling.
pub fn adjust_colors(src: &Shot, sel: Sel, a: Adjust) -> Shot {
    let br = a.brightness.clamp(-100, 100) as f32 / 100.0;
    let c = a.contrast.clamp(-100, 100) as f32 * 2.55;
    let cf = (259.0 * (c + 255.0)) / (255.0 * (259.0 - c));
    let inv_gamma = 1.0 / (if a.gamma.is_finite() { a.gamma } else { 1.0 }).clamp(0.1, 5.0);
    let bal = [a.red, a.green, a.blue].map(|v| v.clamp(-100, 100) as f32 / 100.0);
    let mut lut = [[0u8; 256]; 3];
    for ch in 0..3 {
        for v in 0..256 {
            let mut x = v as f32 / 255.0 + br;
            x = ((x.clamp(0.0, 1.0) - 0.5) * cf + 0.5).clamp(0.0, 1.0);
            x = x.powf(inv_gamma);
            x = (x + bal[ch]).clamp(0.0, 1.0);
            lut[ch][v] = (x * 255.0).round() as u8;
        }
    }
    let hue = a.hue.clamp(-180, 180) as f32;
    let sat = 1.0 + a.saturation.clamp(-100, 100) as f32 / 100.0;
    let do_hs = a.hue != 0 || a.saturation != 0;
    map_pixels(src, sel, |p| {
        p[0] = lut[0][p[0] as usize];
        p[1] = lut[1][p[1] as usize];
        p[2] = lut[2][p[2] as usize];
        if do_hs {
            let (h, s, l) = rgb_to_hsl(
                p[0] as f32 / 255.0,
                p[1] as f32 / 255.0,
                p[2] as f32 / 255.0,
            );
            let (r, g, b) = hsl_to_rgb((h + hue).rem_euclid(360.0), (s * sat).clamp(0.0, 1.0), l);
            p[0] = clamp_u8(r * 255.0);
            p[1] = clamp_u8(g * 255.0);
            p[2] = clamp_u8(b * 255.0);
        }
    })
}

/// Target palette of [`reduce_colors`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDepth {
    /// 256 adaptive colours (median cut).
    Colors256,
    /// 16 adaptive colours (median cut).
    Colors16,
    /// Black and white (luma threshold, or dithered).
    Colors2,
    /// 256 gray levels.
    Gray256,
    /// 16 gray levels.
    Gray16,
}

/// Median-cut palette of at most `n` colours from the 5-bit-per-channel histogram.
fn median_cut(src: &Shot, n: usize) -> Vec<[u8; 3]> {
    #[derive(Clone, Copy)]
    struct Bin {
        c: [u8; 3],
        n: u32,
        s: [u64; 3],
    }
    let mut hist = vec![(0u32, [0u64; 3]); 32768];
    for p in src.rgba.chunks_exact(4) {
        if p[3] == 0 {
            continue;
        }
        let k = ((p[0] as usize >> 3) << 10) | ((p[1] as usize >> 3) << 5) | (p[2] as usize >> 3);
        let e = &mut hist[k];
        e.0 += 1;
        e.1[0] += p[0] as u64;
        e.1[1] += p[1] as u64;
        e.1[2] += p[2] as u64;
    }
    let bins: Vec<Bin> = hist
        .iter()
        .enumerate()
        .filter(|(_, e)| e.0 > 0)
        .map(|(k, e)| Bin {
            c: [(k >> 10) as u8, ((k >> 5) & 31) as u8, (k & 31) as u8],
            n: e.0,
            s: e.1,
        })
        .collect();
    if bins.is_empty() {
        return vec![[0, 0, 0]];
    }
    let range = |b: &[Bin]| -> (usize, u8) {
        let mut best = (0, 0u8);
        for ch in 0..3 {
            let lo = b.iter().map(|x| x.c[ch]).min().unwrap_or(0);
            let hi = b.iter().map(|x| x.c[ch]).max().unwrap_or(0);
            if hi - lo > best.1 || (ch == 0 && hi == lo) {
                best = (ch, hi - lo);
            }
        }
        best
    };
    let mut boxes = vec![bins];
    while boxes.len() < n {
        // Split the splittable box with the largest channel range.
        let mut pick: Option<(usize, usize, u8)> = None;
        for (i, b) in boxes.iter().enumerate() {
            if b.len() < 2 {
                continue;
            }
            let (ch, r) = range(b);
            if pick.map_or(true, |(_, _, pr)| r > pr) {
                pick = Some((i, ch, r));
            }
        }
        let Some((i, ch, _)) = pick else { break };
        let mut b = std::mem::take(&mut boxes[i]);
        b.sort_by_key(|x| x.c[ch]);
        let total: u64 = b.iter().map(|x| x.n as u64).sum();
        let mut acc = 0u64;
        let mut cut = 1;
        for (j, x) in b.iter().enumerate() {
            acc += x.n as u64;
            if acc * 2 >= total {
                cut = j + 1;
                break;
            }
        }
        let cut = cut.clamp(1, b.len() - 1);
        let hi = b.split_off(cut);
        boxes[i] = b;
        boxes.push(hi);
    }
    boxes
        .iter()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let cnt: u64 = b.iter().map(|x| x.n as u64).sum();
            let mut o = [0u8; 3];
            for ch in 0..3 {
                let s: u64 = b.iter().map(|x| x.s[ch]).sum();
                o[ch] = ((s + cnt / 2) / cnt) as u8;
            }
            o
        })
        .collect()
}

#[inline]
fn nearest(pal: &[[u8; 3]], c: [i32; 3]) -> usize {
    let mut best = 0;
    let mut bd = i32::MAX;
    for (i, p) in pal.iter().enumerate() {
        let dr = p[0] as i32 - c[0];
        let dg = p[1] as i32 - c[1];
        let db = p[2] as i32 - c[2];
        let d = dr * dr + dg * dg + db * db;
        if d < bd {
            bd = d;
            best = i;
        }
    }
    best
}

fn apply_palette(src: &Shot, pal: &[[u8; 3]], dither: bool) -> Shot {
    let mut out = src.clone();
    let w = src.w as usize;
    let use_cache = pal.len() > 16;
    let mut cache = if use_cache {
        vec![u16::MAX; 32768]
    } else {
        Vec::new()
    };
    let mut lookup = |c: [i32; 3]| -> usize {
        let c = [c[0].clamp(0, 255), c[1].clamp(0, 255), c[2].clamp(0, 255)];
        if !use_cache {
            return nearest(pal, c);
        }
        let k = ((c[0] as usize >> 3) << 10) | ((c[1] as usize >> 3) << 5) | (c[2] as usize >> 3);
        if cache[k] == u16::MAX {
            let ctr = [(c[0] & !7) | 4, (c[1] & !7) | 4, (c[2] & !7) | 4];
            cache[k] = nearest(pal, ctr) as u16;
        }
        cache[k] as usize
    };
    if !dither {
        for p in out.rgba.chunks_exact_mut(4) {
            let q = pal[lookup([p[0] as i32, p[1] as i32, p[2] as i32])];
            p[..3].copy_from_slice(&q);
        }
        return out;
    }
    // Floyd–Steinberg error diffusion.
    let mut cur = vec![[0f32; 3]; w + 2];
    let mut nxt = vec![[0f32; 3]; w + 2];
    for y in 0..src.h as usize {
        for e in nxt.iter_mut() {
            *e = [0.0; 3];
        }
        for x in 0..w {
            let i = (y * w + x) * 4;
            let mut v = [0f32; 3];
            for ch in 0..3 {
                v[ch] = out.rgba[i + ch] as f32 + cur[x + 1][ch];
            }
            let q = pal[lookup([
                v[0].round() as i32,
                v[1].round() as i32,
                v[2].round() as i32,
            ])];
            for ch in 0..3 {
                let err = v[ch] - q[ch] as f32;
                cur[x + 2][ch] += err * 7.0 / 16.0;
                nxt[x][ch] += err * 3.0 / 16.0;
                nxt[x + 1][ch] += err * 5.0 / 16.0;
                nxt[x + 2][ch] += err / 16.0;
                out.rgba[i + ch] = q[ch];
            }
        }
        std::mem::swap(&mut cur, &mut nxt);
    }
    out
}

/// Reduce the picture to a limited palette. `dither` enables Floyd–Steinberg diffusion.
/// Alpha is preserved; fully transparent pixels are ignored when building adaptive palettes.
pub fn reduce_colors(src: &Shot, depth: ColorDepth, dither: bool) -> Shot {
    if src.is_empty() {
        return src.clone();
    }
    match depth {
        ColorDepth::Colors256 => apply_palette(src, &median_cut(src, 256), dither),
        ColorDepth::Colors16 => apply_palette(src, &median_cut(src, 16), dither),
        ColorDepth::Colors2 => apply_palette(&grayscale(src, None), &[[0; 3], [255; 3]], dither),
        ColorDepth::Gray256 => grayscale(src, None),
        ColorDepth::Gray16 => {
            let pal: Vec<[u8; 3]> = (0..16).map(|i| [(i * 17) as u8; 3]).collect();
            apply_palette(&grayscale(src, None), &pal, dither)
        }
    }
}

/// Number of distinct RGB values among fully opaque pixels (alpha == 255).
pub fn count_colors(src: &Shot) -> usize {
    let mut v: Vec<u32> = src
        .rgba
        .chunks_exact(4)
        .filter(|p| p[3] == 255)
        .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
        .collect();
    v.sort_unstable();
    v.dedup();
    v.len()
}

// ───────────────────────────── filters ─────────────────────────────

/// Box-blur window radius whose triple application approximates a gaussian of the user radius.
fn box_radius(r: u32) -> usize {
    ((r.clamp(1, 50) + 1) / 2) as usize
}

/// In-place edge-clamped box blur (`passes` times, horizontal + vertical) on an interleaved
/// `ch`-channel f32 buffer.
fn box_blur(buf: &mut [f32], w: usize, h: usize, ch: usize, b: usize, passes: usize) {
    if w == 0 || h == 0 || b == 0 {
        return;
    }
    let inv = 1.0 / (2 * b + 1) as f32;
    let mut row_tmp = vec![0f32; w * ch];
    let mut tmp = vec![0f32; if h > 1 { w * h * ch } else { 0 }];
    let mut acc = vec![0f32; w * ch];
    for _ in 0..passes {
        for row in buf.chunks_exact_mut(w * ch) {
            row_tmp.copy_from_slice(row);
            for c in 0..ch {
                let mut sum = 0f32;
                for k in -(b as isize)..=b as isize {
                    sum += row_tmp[k.clamp(0, w as isize - 1) as usize * ch + c];
                }
                for x in 0..w {
                    row[x * ch + c] = sum * inv;
                    let add = min(x + b + 1, w - 1);
                    let sub = (x as isize - b as isize).max(0) as usize;
                    sum += row_tmp[add * ch + c] - row_tmp[sub * ch + c];
                }
            }
        }
        if h > 1 {
            tmp.copy_from_slice(buf);
            let rw = w * ch;
            for a in acc.iter_mut() {
                *a = 0.0;
            }
            for k in -(b as isize)..=b as isize {
                let r = k.clamp(0, h as isize - 1) as usize;
                for (a, v) in acc.iter_mut().zip(&tmp[r * rw..(r + 1) * rw]) {
                    *a += *v;
                }
            }
            for y in 0..h {
                for (o, a) in buf[y * rw..(y + 1) * rw].iter_mut().zip(acc.iter()) {
                    *o = *a * inv;
                }
                let add = min(y + b + 1, h - 1);
                let sub = (y as isize - b as isize).max(0) as usize;
                for ((a, p), m) in acc
                    .iter_mut()
                    .zip(&tmp[add * rw..(add + 1) * rw])
                    .zip(&tmp[sub * rw..(sub + 1) * rw])
                {
                    *a += *p - *m;
                }
            }
        }
    }
}

fn to_f32(s: &Shot) -> Vec<f32> {
    s.rgba.iter().map(|&v| v as f32).collect()
}

fn from_f32(w: u32, h: u32, buf: &[f32]) -> Shot {
    Shot {
        w,
        h,
        rgba: buf.iter().map(|&v| clamp_u8(v)).collect(),
    }
}

fn blur_whole(src: &Shot, radius: u32) -> Shot {
    let mut buf = to_f32(src);
    box_blur(
        &mut buf,
        src.w as usize,
        src.h as usize,
        4,
        box_radius(radius),
        3,
    );
    from_f32(src.w, src.h, &buf)
}

/// Gaussian-like blur (three edge-clamped box passes). `radius` 1..=50.
pub fn blur(src: &Shot, sel: Sel, radius: u32) -> Shot {
    process_region(src, sel, |s| blur_whole(s, radius))
}

/// Blur only inside `rect`.
pub fn blur_selection(src: &Shot, rect: (i32, i32, i32, i32), radius: u32) -> Shot {
    blur(src, Some(rect), radius)
}

/// Unsharp mask: `out = src + k (src - blur3x3(src))`, `k = amount / 50`. `amount` 1..=100.
/// Flat areas are unchanged; alpha preserved.
pub fn sharpen(src: &Shot, sel: Sel, amount: u32) -> Shot {
    let k = amount.clamp(1, 100) as f32 / 50.0;
    process_region(src, sel, |s| {
        let orig = to_f32(s);
        let mut bl = orig.clone();
        box_blur(&mut bl, s.w as usize, s.h as usize, 4, 1, 1);
        let mut out = s.clone();
        for (i, (o, b)) in orig.iter().zip(&bl).enumerate() {
            if i % 4 != 3 {
                out.rgba[i] = clamp_u8(o + k * (o - b));
            }
        }
        out
    })
}

/// Pencil sketch: gray, inverted + blurred (`radius`), colour-dodge blended onto the gray.
/// Flat areas become white. Alpha preserved.
pub fn sketch(src: &Shot, sel: Sel, radius: u32) -> Shot {
    process_region(src, sel, |s| {
        let (w, h) = (s.w as usize, s.h as usize);
        let gray: Vec<f32> = s
            .rgba
            .chunks_exact(4)
            .map(|p| luma(p[0], p[1], p[2]) as f32)
            .collect();
        // Blur of the inverted gray is 255 - blur(gray); dodge divides by 255 - that = blur(gray).
        let mut bl = gray.clone();
        box_blur(&mut bl, w, h, 1, box_radius(radius), 3);
        let mut out = s.clone();
        for ((p, g), b) in out.rgba.chunks_exact_mut(4).zip(&gray).zip(&bl) {
            let v = if *b < 0.5 {
                *g
            } else {
                (g * 255.0 / b).min(255.0)
            };
            let v = clamp_u8(v);
            p[0] = v;
            p[1] = v;
            p[2] = v;
        }
        out
    })
}

/// Oil-paint filter: each pixel takes the mean colour of the most populated intensity bin
/// inside its `(2*radius+1)^2` window. `radius` 1..=5, `levels` (intensity bins) 2..=256.
pub fn oil_painting(src: &Shot, radius: u32, levels: u32) -> Shot {
    if src.is_empty() {
        return src.clone();
    }
    let r = radius.clamp(1, 5) as i32;
    let lv = levels.clamp(2, 256) as usize;
    let (w, h) = (src.w as i32, src.h as i32);
    let bins: Vec<u8> = src
        .rgba
        .chunks_exact(4)
        .map(|p| (luma(p[0], p[1], p[2]) as usize * lv / 256) as u8)
        .collect();
    let mut out = src.clone();
    let mut cnt = vec![0u32; lv];
    let mut sum = vec![[0u32; 3]; lv];
    for y in 0..h {
        for x in 0..w {
            cnt.iter_mut().for_each(|c| *c = 0);
            sum.iter_mut().for_each(|s| *s = [0; 3]);
            for yy in max(0, y - r)..=min(h - 1, y + r) {
                for xx in max(0, x - r)..=min(w - 1, x + r) {
                    let i = (yy * w + xx) as usize;
                    let b = bins[i] as usize;
                    cnt[b] += 1;
                    let p = &src.rgba[i * 4..i * 4 + 3];
                    sum[b][0] += p[0] as u32;
                    sum[b][1] += p[1] as u32;
                    sum[b][2] += p[2] as u32;
                }
            }
            let mut best = 0;
            for b in 1..lv {
                if cnt[b] > cnt[best] {
                    best = b;
                }
            }
            let o = ((y * w + x) * 4) as usize;
            for ch in 0..3 {
                out.rgba[o + ch] = ((sum[best][ch] + cnt[best] / 2) / cnt[best]) as u8;
            }
        }
    }
    out
}

/// Darken everything outside `rect` by `dim` percent (0..=100); the inside is untouched.
pub fn spotlight(src: &Shot, rect: (i32, i32, i32, i32), dim: u8) -> Shot {
    let keep = 100 - min(dim, 100) as u32;
    let mut out = src.clone();
    let inside = clamp_rect(src.w, src.h, rect);
    for y in 0..src.h {
        for x in 0..src.w {
            if let Some((rx, ry, rw, rh)) = inside {
                if x >= rx && x < rx + rw && y >= ry && y < ry + rh {
                    continue;
                }
            }
            let i = ((y * src.w + x) * 4) as usize;
            for ch in 0..3 {
                out.rgba[i + ch] = ((out.rgba[i + ch] as u32 * keep + 50) / 100) as u8;
            }
        }
    }
    out
}

// ───────────────────────────── edge / watermark effects ─────────────────────────────

/// Which sides an edge effect applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sides {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}

impl Sides {
    pub const ALL: Sides = Sides {
        top: true,
        right: true,
        bottom: true,
        left: true,
    };
}

/// Drop shadow behind `src`. The shadow is `src`'s alpha shifted by `(offset, offset)`,
/// blurred with `blur_radius` (extent `ext = 3 * ((r + 1) / 2)` px, 0 when `r == 0`) and tinted.
/// Canvas = `src.w + max(0, ext - offset) + max(0, ext + offset)` wide (same for height),
/// the picture is placed at `(max(0, ext - offset), max(0, ext - offset))`. `opacity` 0..=255,
/// `bg` fills the canvas (may be transparent).
pub fn drop_shadow(
    src: &Shot,
    offset: i32,
    blur_radius: u32,
    color: [u8; 3],
    opacity: u8,
    bg: [u8; 4],
) -> Shot {
    let (left, right) = shadow_margins(offset, blur_radius);
    let (w, h) = (src.w + left + right, src.h + left + right);
    let mut out = Shot::filled(w, h, bg);
    if src.is_empty() {
        return out;
    }
    let mut mask = vec![0f32; (w * h) as usize];
    let sx0 = left as i64 + offset as i64;
    for y in 0..src.h {
        for x in 0..src.w {
            let a = src.rgba[((y * src.w + x) * 4 + 3) as usize] as f32 * opacity as f32 / 255.0;
            let dx = sx0 + x as i64;
            let dy = sx0 + y as i64;
            mask[(dy as u32 * w + dx as u32) as usize] = a;
        }
    }
    if blur_radius > 0 {
        box_blur(
            &mut mask,
            w as usize,
            h as usize,
            1,
            box_radius(blur_radius),
            3,
        );
    }
    for (p, m) in out.rgba.chunks_exact_mut(4).zip(&mask) {
        over(p, color, m.round().clamp(0.0, 255.0) as u32);
    }
    blit_over(&mut out, src, left as i32, left as i32, 255);
    out
}

fn shadow_margins(offset: i32, blur_radius: u32) -> (u32, u32) {
    let ext = if blur_radius == 0 {
        0
    } else {
        3 * box_radius(blur_radius) as i32
    };
    ((ext - offset).max(0) as u32, (ext + offset).max(0) as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStyle {
    Solid,
    /// Raised bevel: top/left sides lighter, bottom/right darker (mitred corners).
    Bevel,
}

/// Surround the picture with a frame of `thickness` px; canvas grows by `2*thickness` per axis.
pub fn add_frame(src: &Shot, thickness: u32, color: [u8; 3], style: FrameStyle) -> Shot {
    let t = thickness;
    let c4 = [color[0], color[1], color[2], 255];
    let mut out = src.expand(t, t, t, t, c4);
    if style == FrameStyle::Bevel && t > 0 {
        let light = color.map(|v| min(255, v as u32 + 70) as u8);
        let dark = color.map(|v| v.saturating_sub(70));
        for y in 0..out.h {
            for x in 0..out.w {
                if x >= t && x < out.w - t && y >= t && y < out.h - t {
                    continue;
                }
                let (dl, dt, dr, db) = (x, y, out.w - 1 - x, out.h - 1 - y);
                let m = min(min(dl, dt), min(dr, db));
                let c = if dl == m || dt == m { light } else { dark };
                out.set(x, y, [c[0], c[1], c[2], 255]);
            }
        }
    }
    out
}

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        let s = seed ^ 0x9E37_79B9_7F4A_7C15;
        XorShift(if s == 0 { 1 } else { s })
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

/// Jagged depth profile (0..=depth) of `len` samples: random control points every
/// `max(2, depth/2)` px, linearly interpolated.
fn jagged_profile(rng: &mut XorShift, len: usize, depth: u32) -> Vec<u32> {
    let step = max(2, depth as usize / 2);
    let n = len / step + 2;
    let ctrl: Vec<u32> = (0..n)
        .map(|_| (rng.next() % (depth as u64 + 1)) as u32)
        .collect();
    (0..len)
        .map(|i| {
            let (k, f) = (i / step, (i % step) as f32 / step as f32);
            (ctrl[k] as f32 * (1.0 - f) + ctrl[k + 1] as f32 * f).round() as u32
        })
        .collect()
}

/// Torn paper edge: on each selected side a jagged strip up to `depth` px (clamped to a
/// quarter of the smaller dimension) becomes fully transparent. Deterministic per `seed`;
/// pixels farther than `depth` from the chosen edges are untouched. Same size as `src`.
pub fn torn_edge(src: &Shot, depth: u32, seed: u64, sides: Sides) -> Shot {
    let mut out = src.clone();
    if src.is_empty() {
        return out;
    }
    let depth = min(depth, min(src.w, src.h) / 4);
    if depth == 0 {
        return out;
    }
    let mut rng = XorShift::new(seed);
    let (w, h) = (src.w as usize, src.h as usize);
    let clear = |o: &mut Shot, x: usize, y: usize| {
        let i = (y * w + x) * 4;
        o.rgba[i + 3] = 0;
    };
    if sides.top {
        for (x, d) in jagged_profile(&mut rng, w, depth).into_iter().enumerate() {
            for y in 0..d as usize {
                clear(&mut out, x, y);
            }
        }
    }
    if sides.bottom {
        for (x, d) in jagged_profile(&mut rng, w, depth).into_iter().enumerate() {
            for y in 0..d as usize {
                clear(&mut out, x, h - 1 - y);
            }
        }
    }
    if sides.left {
        for (y, d) in jagged_profile(&mut rng, h, depth).into_iter().enumerate() {
            for x in 0..d as usize {
                clear(&mut out, x, y);
            }
        }
    }
    if sides.right {
        for (y, d) in jagged_profile(&mut rng, h, depth).into_iter().enumerate() {
            for x in 0..d as usize {
                clear(&mut out, w - 1 - x, y);
            }
        }
    }
    out
}

/// Fade the selected sides to transparent: alpha is scaled by `min(1, d / width)` where `d`
/// is the pixel's distance (0 at the outermost row/column) to the nearest faded side.
pub fn fade_edge(src: &Shot, width: u32, sides: Sides) -> Shot {
    let mut out = src.clone();
    if width == 0 || src.is_empty() {
        return out;
    }
    let (w, h) = (src.w, src.h);
    for y in 0..h {
        for x in 0..w {
            let mut d = u32::MAX;
            if sides.left {
                d = d.min(x);
            }
            if sides.right {
                d = d.min(w - 1 - x);
            }
            if sides.top {
                d = d.min(y);
            }
            if sides.bottom {
                d = d.min(h - 1 - y);
            }
            if d < width {
                let i = ((y * w + x) * 4 + 3) as usize;
                out.rgba[i] = (out.rgba[i] as u32 * d / width) as u8;
            }
        }
    }
    out
}

/// Mirrored, fading copy under the picture. `height_pct` 10..=100 of the source height
/// (rounded down, min 1 row); canvas = `w x (h + gap + reflection_h)`, gap and background
/// transparent. Reflection alpha ramps linearly from `start_opacity` to 0.
pub fn reflection(src: &Shot, height_pct: u32, gap: u32, start_opacity: u8) -> Shot {
    if src.is_empty() {
        return src.clone();
    }
    let rh = max(
        1,
        (src.h as u64 * height_pct.clamp(10, 100) as u64 / 100) as u32,
    );
    let mut out = Shot::new(src.w, src.h + gap + rh);
    let n = src.w as usize * 4 * src.h as usize;
    out.rgba[..n].copy_from_slice(&src.rgba);
    let stride = src.w as usize * 4;
    for k in 0..rh as usize {
        let s = (src.h as usize - 1 - k) * stride;
        let d = (src.h as usize + gap as usize + k) * stride;
        let f = start_opacity as f32 * (1.0 - k as f32 / rh as f32);
        for x in 0..src.w as usize {
            let a = src.rgba[s + x * 4 + 3] as f32 * f / 255.0;
            out.rgba[d + x * 4..d + x * 4 + 3].copy_from_slice(&src.rgba[s + x * 4..s + x * 4 + 3]);
            out.rgba[d + x * 4 + 3] = clamp_u8(a);
        }
    }
    out
}

/// "Make background transparent": 4-connected flood fill from each corner over pixels whose
/// every channel is within `tolerance` of `key`; those pixels get alpha 0. Enclosed islands
/// of the same colour stay opaque.
pub fn make_transparent(src: &Shot, key: [u8; 3], tolerance: u8) -> Shot {
    let mut out = src.clone();
    if src.is_empty() {
        return out;
    }
    let (w, h) = (src.w as usize, src.h as usize);
    let matches = |i: usize| {
        (0..3).all(|c| (src.rgba[i * 4 + c] as i32 - key[c] as i32).abs() <= tolerance as i32)
    };
    let mut seen = vec![false; w * h];
    let mut stack: Vec<usize> = Vec::new();
    for &(x, y) in &[(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        let i = y * w + x;
        if !seen[i] && matches(i) {
            seen[i] = true;
            stack.push(i);
        }
    }
    while let Some(i) = stack.pop() {
        out.rgba[i * 4 + 3] = 0;
        let (x, y) = (i % w, i / w);
        let mut push = |j: usize| {
            if !seen[j] && matches(j) {
                seen[j] = true;
                stack.push(j);
            }
        };
        if x > 0 {
            push(i - 1);
        }
        if x + 1 < w {
            push(i + 1);
        }
        if y > 0 {
            push(i - w);
        }
        if y + 1 < h {
            push(i + w);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatermarkPos {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    /// Repeat across the whole picture with `margin` px between tiles.
    Tile,
}

/// Alpha-composite `mark` onto `src` at a grid position (inset by `margin`) or tiled.
/// `opacity` 0..=255 multiplies the mark's own alpha.
pub fn watermark(src: &Shot, mark: &Shot, pos: WatermarkPos, opacity: u8, margin: u32) -> Shot {
    let mut out = src.clone();
    if src.is_empty() || mark.is_empty() {
        return out;
    }
    let (w, h, mw, mh, m) = (
        src.w as i32,
        src.h as i32,
        mark.w as i32,
        mark.h as i32,
        margin as i32,
    );
    let op = opacity as u32;
    if pos == WatermarkPos::Tile {
        let (sx, sy) = (mw + m, mh + m);
        let mut y = 0;
        while y < h {
            let mut x = 0;
            while x < w {
                blit_over(&mut out, mark, x, y, op);
                x += sx;
            }
            y += sy;
        }
        return out;
    }
    use WatermarkPos::*;
    let x = match pos {
        TopLeft | MiddleLeft | BottomLeft => m,
        TopCenter | Center | BottomCenter => (w - mw) / 2,
        _ => w - mw - m,
    };
    let y = match pos {
        TopLeft | TopCenter | TopRight => m,
        MiddleLeft | Center | MiddleRight => (h - mh) / 2,
        _ => h - mh - m,
    };
    blit_over(&mut out, mark, x, y, op);
    out
}

// ───────────────────────────── caption & multi-image ─────────────────────────────

/// Stack `band` above (`top`) or below `src`. The result is as wide as the wider image;
/// the narrower one is centred and the gap filled with the band's top-left pixel colour.
pub fn add_caption(src: &Shot, band: &Shot, top: bool) -> Shot {
    if band.is_empty() {
        return src.clone();
    }
    if src.is_empty() {
        return band.clone();
    }
    let bg = band.px(0, 0);
    let w = max(src.w, band.w);
    let mut out = Shot::filled(w, src.h + band.h, bg);
    let (sy, by) = if top { (band.h, 0) } else { (0, src.h) };
    blit_over(&mut out, src, ((w - src.w) / 2) as i32, sy as i32, 255);
    blit_over(&mut out, band, ((w - band.w) / 2) as i32, by as i32, 255);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// Lay images in a row (`horizontal`) or column with `gap` px between and `bg` behind.
/// Canvas = sum of main-axis sizes + gaps by the max cross-axis size. Empty slice -> 0x0 shot.
pub fn join_side_by_side(
    images: &[Shot],
    horizontal: bool,
    gap: u32,
    bg: [u8; 4],
    align: Align,
) -> Shot {
    if images.is_empty() {
        return Shot::new(0, 0);
    }
    let main: u32 = images
        .iter()
        .map(|s| if horizontal { s.w } else { s.h })
        .sum::<u32>()
        + gap * (images.len() as u32 - 1);
    let cross: u32 = images
        .iter()
        .map(|s| if horizontal { s.h } else { s.w })
        .max()
        .unwrap_or(0);
    let (w, h) = if horizontal {
        (main, cross)
    } else {
        (cross, main)
    };
    let mut out = Shot::filled(w, h, bg);
    let mut pos = 0u32;
    for s in images {
        let (len, c) = if horizontal { (s.w, s.h) } else { (s.h, s.w) };
        let off = match align {
            Align::Start => 0,
            Align::Center => (cross - c) / 2,
            Align::End => cross - c,
        };
        let (x, y) = if horizontal { (pos, off) } else { (off, pos) };
        blit_over(&mut out, s, x as i32, y as i32, 255);
        pos += len + gap;
    }
    out
}

/// Multi-page PDF, one page per image sized at 96 dpi (`px * 72 / 96` pt), JPEG (DCT) data
/// with transparency flattened over white.
pub fn make_pdf_multi(images: &[Shot], quality: u8) -> Result<Vec<u8>, String> {
    if images.is_empty() {
        return Err("Nenhuma imagem para gerar o PDF".into());
    }
    if let Some(i) = images.iter().position(|s| s.is_empty()) {
        return Err(format!(
            "A imagem {} está vazia e não pode ser exportada para PDF",
            i + 1
        ));
    }
    let n = images.len();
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
    let kids: String = (0..n)
        .map(|i| format!("{} 0 R", 3 + 3 * i))
        .collect::<Vec<_>>()
        .join(" ");
    obj(
        &mut out,
        &mut offs,
        format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>").as_bytes(),
    );
    for (i, s) in images.iter().enumerate() {
        let jpg = crate::img::encode_jpeg(s, quality)?;
        let pw = s.w as f32 * 72.0 / 96.0;
        let ph = s.h as f32 * 72.0 / 96.0;
        let (img_id, cont_id) = (4 + 3 * i, 5 + 3 * i);
        obj(
            &mut out,
            &mut offs,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {cont_id} 0 R >>"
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
    }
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

// ───────────────────────────── tests ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn flat(w: u32, h: u32, c: [u8; 4]) -> Shot {
        Shot::filled(w, h, c)
    }

    fn noisy(w: u32, h: u32) -> Shot {
        let mut s = Shot::new(w, h);
        let mut r = XorShift::new(7);
        for p in s.rgba.chunks_exact_mut(4) {
            let v = r.next();
            p.copy_from_slice(&[v as u8, (v >> 8) as u8, (v >> 16) as u8, 255]);
        }
        s
    }

    #[test]
    fn clamp_rect_cases() {
        assert_eq!(clamp_rect(10, 10, (-5, -5, 10, 10)), Some((0, 0, 5, 5)));
        assert_eq!(clamp_rect(10, 10, (8, 8, 10, 10)), Some((8, 8, 2, 2)));
        assert_eq!(clamp_rect(10, 10, (10, 0, 5, 5)), None);
        assert_eq!(clamp_rect(10, 10, (0, 0, 0, 5)), None);
        assert_eq!(clamp_rect(10, 10, (i32::MAX, 0, i32::MAX, 5)), None);
    }

    #[test]
    fn grayscale_values_and_sel() {
        let s = flat(4, 4, [255, 0, 0, 200]);
        let g = grayscale(&s, None);
        assert_eq!(g.px(0, 0), [76, 76, 76, 200]);
        let g2 = grayscale(&s, Some((1, 1, 2, 2)));
        assert_eq!(g2.px(1, 1), [76, 76, 76, 200]);
        assert_eq!(g2.px(0, 0), [255, 0, 0, 200]);
        assert_eq!(g2.px(3, 3), [255, 0, 0, 200]);
        assert_eq!(
            grayscale(&flat(2, 2, [10, 20, 30, 255]), Some((50, 50, 3, 3))).px(0, 0),
            [10, 20, 30, 255]
        );
    }

    #[test]
    fn negative_twice_identity_and_alpha() {
        let s = noisy(16, 16);
        let mut t = s.clone();
        t.rgba[3] = 17;
        let n = negative(&t, None);
        assert_eq!(n.px(0, 0)[3], 17);
        assert_eq!(n.px(0, 0)[0], 255 - t.px(0, 0)[0]);
        assert_eq!(negative(&n, None).rgba, t.rgba);
    }

    #[test]
    fn sepia_monotone_on_gray() {
        let mut prev = [0u8; 3];
        for v in 0..=255u8 {
            let r = sepia(&flat(1, 1, [v, v, v, 255]), None).px(0, 0);
            for c in 0..3 {
                assert!(r[c] >= prev[c], "v={v}");
            }
            assert!(r[0] >= r[2]);
            prev = [r[0], r[1], r[2]];
        }
        assert_eq!(
            sepia(&flat(1, 1, [255, 255, 255, 255]), None).px(0, 0),
            [255, 255, 239, 255]
        );
    }

    #[test]
    fn adjust_identity_and_effects() {
        let s = noisy(8, 8);
        assert_eq!(adjust_colors(&s, None, Adjust::default()).rgba, s.rgba);
        let g = flat(1, 1, [100, 100, 100, 255]);
        let up = adjust_colors(
            &g,
            None,
            Adjust {
                brightness: 20,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert_eq!(up[0], 151);
        let dn = adjust_colors(
            &g,
            None,
            Adjust {
                brightness: -20,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert!(dn[0] < 100);
        let ga = adjust_colors(
            &g,
            None,
            Adjust {
                gamma: 2.0,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert!(ga[0] > 100);
        let ct = adjust_colors(
            &flat(1, 1, [200, 200, 200, 255]),
            None,
            Adjust {
                contrast: 50,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert!(ct[0] > 200);
        let bl = adjust_colors(
            &g,
            None,
            Adjust {
                blue: 50,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert_eq!((bl[0], bl[1]), (100, 100));
        assert!(bl[2] > 200);
        // Saturation -100 gives gray; hue 180 turns red to cyan.
        let red = flat(1, 1, [255, 0, 0, 255]);
        let d = adjust_colors(
            &red,
            None,
            Adjust {
                saturation: -100,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert!(d[0] == d[1] && d[1] == d[2]);
        let h = adjust_colors(
            &red,
            None,
            Adjust {
                hue: 180,
                ..Default::default()
            },
        )
        .px(0, 0);
        assert_eq!(h, [0, 255, 255, 255]);
        // Selection respected.
        let r = adjust_colors(
            &flat(4, 1, [100, 100, 100, 255]),
            Some((0, 0, 2, 1)),
            Adjust {
                brightness: 50,
                ..Default::default()
            },
        );
        assert!(r.px(0, 0)[0] > 100 && r.px(3, 0)[0] == 100);
    }

    #[test]
    fn reduce_and_count() {
        let s = noisy(64, 64);
        assert!(count_colors(&s) > 1000);
        for dither in [false, true] {
            let r = reduce_colors(&s, ColorDepth::Colors256, dither);
            let n = count_colors(&r);
            assert!(n <= 256 && n > 100, "{n}");
            assert!(count_colors(&reduce_colors(&s, ColorDepth::Colors16, dither)) <= 16);
            assert!(count_colors(&reduce_colors(&s, ColorDepth::Colors2, dither)) <= 2);
            assert!(count_colors(&reduce_colors(&s, ColorDepth::Gray16, dither)) <= 16);
        }
        let g = reduce_colors(&s, ColorDepth::Gray256, false);
        assert!(g.rgba.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]));
        assert!(count_colors(&g) <= 256);
        // 2-colour threshold: dark -> black, light -> white.
        let two = reduce_colors(
            &flat(1, 1, [200, 200, 200, 255]),
            ColorDepth::Colors2,
            false,
        );
        assert_eq!(two.px(0, 0), [255, 255, 255, 255]);
        let two = reduce_colors(&flat(1, 1, [20, 30, 20, 255]), ColorDepth::Colors2, false);
        assert_eq!(two.px(0, 0), [0, 0, 0, 255]);
        // Few colours are preserved exactly-ish (palette of <= 16 bins keeps distinct colours).
        let mut four = Shot::new(2, 2);
        for (i, c) in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [9, 9, 9]]
            .iter()
            .enumerate()
        {
            four.set(i as u32 % 2, i as u32 / 2, [c[0], c[1], c[2], 255]);
        }
        assert_eq!(count_colors(&four), 4);
        assert_eq!(
            count_colors(&reduce_colors(&four, ColorDepth::Colors256, false)),
            4
        );
        // Transparent pixels do not count.
        let mut t = four.clone();
        t.rgba[3] = 0;
        assert_eq!(count_colors(&t), 3);
    }

    #[test]
    fn blur_conserves_energy_and_is_symmetric() {
        let mut s = flat(40, 40, [0, 0, 0, 255]);
        for y in 16..24 {
            for x in 16..24 {
                s.set(x, y, [255, 255, 255, 255]);
            }
        }
        let b = blur(&s, None, 3);
        let sum = |s: &Shot| s.rgba.chunks_exact(4).map(|p| p[0] as u64).sum::<u64>() as f64;
        let (e0, e1) = (sum(&s), sum(&b));
        assert!((e1 - e0).abs() / e0 < 0.02, "{e0} {e1}");
        for y in 0..40 {
            for x in 0..40 {
                assert_eq!(b.px(x, y), b.px(39 - x, y));
                assert_eq!(b.px(x, y), b.px(x, 39 - y));
            }
        }
        assert!(b.px(16, 16)[0] < 255 && b.px(12, 20)[0] > 0);
        // Single pixel: spreads out symmetrically, never negative or above original.
        let mut p = flat(21, 21, [0, 0, 0, 255]);
        p.set(10, 10, [255, 255, 255, 255]);
        let bp = blur(&p, None, 1);
        assert_eq!(bp.px(9, 10), bp.px(11, 10));
        assert!(bp.px(10, 10)[0] < 255);
        // Flat stays flat (edge clamped), selection limits effect.
        let f = flat(9, 9, [90, 120, 30, 255]);
        assert_eq!(blur(&f, None, 7).rgba, f.rgba);
        let sb = blur_selection(&s, (0, 0, 10, 10), 2);
        assert_eq!(sb.px(20, 20), s.px(20, 20));
        assert_eq!(sb.px(30, 30), s.px(30, 30));
    }

    #[test]
    fn sharpen_flat_identity_and_edges() {
        let f = flat(12, 12, [77, 150, 201, 255]);
        assert_eq!(sharpen(&f, None, 80).rgba, f.rgba);
        let mut e = flat(10, 4, [50, 50, 50, 255]);
        for y in 0..4 {
            for x in 5..10 {
                e.set(x, y, [200, 200, 200, 255]);
            }
        }
        let s = sharpen(&e, None, 100);
        assert!(s.px(4, 1)[0] < 50 && s.px(5, 1)[0] > 200);
        assert_eq!(s.px(0, 1), [50, 50, 50, 255]);
    }

    #[test]
    fn sketch_oil_spotlight() {
        let f = flat(16, 16, [90, 120, 30, 255]);
        assert_eq!(sketch(&f, None, 4).px(8, 8), [255, 255, 255, 255]);
        assert_eq!(oil_painting(&f, 2, 20).px(5, 5), [90, 120, 30, 255]);
        // Oil: a lone outlier is voted away.
        let mut o = flat(9, 9, [10, 10, 10, 255]);
        o.set(4, 4, [250, 250, 250, 255]);
        assert_eq!(oil_painting(&o, 2, 8).px(4, 4), [10, 10, 10, 255]);
        let sp = spotlight(&flat(10, 10, [200, 100, 50, 255]), (2, 2, 4, 4), 50);
        assert_eq!(sp.px(3, 3), [200, 100, 50, 255]);
        assert_eq!(sp.px(0, 0), [100, 50, 25, 255]);
        assert_eq!(sp.px(6, 6), [100, 50, 25, 255]);
        assert_eq!(
            spotlight(&f, (100, 100, 1, 1), 100).px(0, 0),
            [0, 0, 0, 255]
        );
    }

    #[test]
    fn drop_shadow_dims_and_pixels() {
        let s = flat(20, 10, [255, 0, 0, 255]);
        // blur 4 -> b = 2, ext = 6; offset 5 -> left/top margin 1, right/bottom 11.
        let d = drop_shadow(&s, 5, 4, [0, 0, 0], 200, [255, 255, 255, 255]);
        assert_eq!((d.w, d.h), (20 + 1 + 11, 10 + 1 + 11));
        assert_eq!(d.px(1, 1), [255, 0, 0, 255]);
        assert_eq!(d.px(0, 0), [255, 255, 255, 255]);
        let sh = d.px(1 + 20 + 2, 1 + 10 + 2);
        assert!(sh[0] < 255 && sh[0] == sh[1]);
        // No blur: exact hard shadow.
        let h = drop_shadow(&s, 3, 0, [0, 0, 0], 255, [255, 255, 255, 255]);
        assert_eq!((h.w, h.h), (23, 13));
        assert_eq!(h.px(22, 12), [0, 0, 0, 255]);
        assert_eq!(h.px(22, 0), [255, 255, 255, 255]);
        assert_eq!(h.px(0, 0), [255, 0, 0, 255]);
        // Negative offset puts the shadow at top-left.
        let n = drop_shadow(&s, -3, 0, [0, 0, 0], 255, [0, 0, 0, 0]);
        assert_eq!((n.w, n.h), (23, 13));
        assert_eq!(n.px(0, 0), [0, 0, 0, 255]);
        assert_eq!(n.px(3, 3), [255, 0, 0, 255]);
        assert_eq!(n.px(22, 0)[3], 0);
    }

    #[test]
    fn frames() {
        let s = flat(5, 4, [1, 2, 3, 255]);
        let f = add_frame(&s, 3, [10, 20, 30], FrameStyle::Solid);
        assert_eq!((f.w, f.h), (11, 10));
        assert_eq!(f.px(0, 0), [10, 20, 30, 255]);
        assert_eq!(f.px(3, 3), [1, 2, 3, 255]);
        let b = add_frame(&s, 3, [100, 100, 100], FrameStyle::Bevel);
        assert_eq!(b.px(5, 0)[0], 170);
        assert_eq!(b.px(0, 5)[0], 170);
        assert_eq!(b.px(10, 5)[0], 30);
        assert_eq!(b.px(5, 9)[0], 30);
        assert_eq!(b.px(5, 5), [1, 2, 3, 255]);
        assert_eq!(add_frame(&s, 0, [0; 3], FrameStyle::Bevel).rgba, s.rgba);
    }

    #[test]
    fn torn_edge_behaviour() {
        let s = flat(100, 80, [9, 9, 9, 255]);
        let sides = Sides {
            top: true,
            right: false,
            bottom: true,
            left: false,
        };
        let a = torn_edge(&s, 10, 42, sides);
        let b = torn_edge(&s, 10, 42, sides);
        let c = torn_edge(&s, 10, 43, sides);
        assert_eq!(a.rgba, b.rgba);
        assert_ne!(a.rgba, c.rgba);
        // Interior (beyond depth from the torn sides) and untorn sides are untouched.
        for y in 10..70 {
            for x in 0..100 {
                assert_eq!(a.px(x, y), s.px(x, y));
            }
        }
        assert!((0..100).any(|x| a.px(x, 0)[3] == 0));
        assert!((0..100).any(|x| a.px(x, 79)[3] == 0));
        // RGB untouched, only alpha cleared.
        assert!(a.rgba.chunks_exact(4).all(|p| p[..3] == [9, 9, 9]));
        let all = torn_edge(&s, 6, 1, Sides::ALL);
        assert_eq!(all.px(50, 40), s.px(50, 40));
        assert_eq!(torn_edge(&s, 0, 1, Sides::ALL).rgba, s.rgba);
        // Seed 0 works.
        assert_ne!(torn_edge(&s, 10, 0, sides).rgba, s.rgba);
    }

    #[test]
    fn fade_edge_alpha() {
        let s = flat(40, 30, [5, 5, 5, 255]);
        let f = fade_edge(&s, 10, Sides::ALL);
        assert_eq!(f.px(20, 15)[3], 255);
        assert_eq!(f.px(0, 15)[3], 0);
        assert_eq!(f.px(39, 15)[3], 0);
        assert_eq!(f.px(20, 0)[3], 0);
        assert_eq!(f.px(20, 29)[3], 0);
        assert_eq!(f.px(5, 15)[3], 127);
        let l = fade_edge(
            &s,
            10,
            Sides {
                top: false,
                right: false,
                bottom: false,
                left: true,
            },
        );
        assert_eq!(l.px(0, 0)[3], 0);
        assert_eq!(l.px(39, 15)[3], 255);
        assert_eq!(l.px(20, 0)[3], 255);
    }

    #[test]
    fn reflection_dims_and_fade() {
        let s = flat(10, 20, [200, 0, 0, 255]);
        let r = reflection(&s, 50, 4, 128);
        assert_eq!((r.w, r.h), (10, 20 + 4 + 10));
        assert_eq!(r.px(0, 19), [200, 0, 0, 255]);
        assert_eq!(r.px(0, 21)[3], 0);
        assert_eq!(r.px(0, 24), [200, 0, 0, 128]);
        assert!(r.px(0, 33)[3] < 20);
        assert!(r.px(0, 28)[3] < r.px(0, 25)[3]);
        assert_eq!(reflection(&s, 1, 0, 255).h, 22); // clamped to 10 %
    }

    #[test]
    fn transparent_flood_keeps_island() {
        let mut s = flat(11, 11, [255, 255, 255, 255]);
        for i in 2..9 {
            for &(x, y) in &[(i, 2), (i, 8), (2, i), (8, i)] {
                s.set(x, y, [0, 0, 0, 255]);
            }
        }
        let t = make_transparent(&s, [255, 255, 255], 0);
        assert_eq!(t.px(0, 0)[3], 0);
        assert_eq!(t.px(10, 10)[3], 0);
        assert_eq!(t.px(1, 5)[3], 0);
        assert_eq!(t.px(2, 2)[3], 255);
        assert_eq!(t.px(5, 5), [255, 255, 255, 255]); // enclosed island stays
                                                      // Tolerance.
        let mut n = flat(3, 1, [250, 250, 250, 255]);
        n.set(2, 0, [0, 0, 0, 255]);
        assert_eq!(make_transparent(&n, [255, 255, 255], 4).px(0, 0)[3], 255);
        let m = make_transparent(&n, [255, 255, 255], 5);
        assert_eq!((m.px(0, 0)[3], m.px(1, 0)[3], m.px(2, 0)[3]), (0, 0, 255));
        // Corner not matching key -> nothing cleared.
        assert_eq!(make_transparent(&s, [1, 2, 3], 0).rgba, s.rgba);
    }

    #[test]
    fn watermark_positions() {
        let s = flat(20, 20, [0, 0, 0, 255]);
        let m = flat(4, 2, [255, 255, 255, 255]);
        let w = watermark(&s, &m, WatermarkPos::BottomRight, 255, 3);
        assert_eq!(w.px(13, 15), [255, 255, 255, 255]);
        assert_eq!(w.px(16, 16), [255, 255, 255, 255]);
        assert_eq!(w.px(17, 16), [0, 0, 0, 255]);
        assert_eq!(w.px(13, 14), [0, 0, 0, 255]);
        let tl = watermark(&s, &m, WatermarkPos::TopLeft, 255, 1);
        assert_eq!(tl.px(1, 1), [255, 255, 255, 255]);
        assert_eq!(tl.px(0, 0), [0, 0, 0, 255]);
        let c = watermark(&s, &m, WatermarkPos::Center, 255, 0);
        assert_eq!(c.px(8, 9), [255, 255, 255, 255]);
        let half = watermark(&s, &m, WatermarkPos::TopLeft, 128, 0);
        assert_eq!(half.px(0, 0)[0], 128);
        let t = watermark(&s, &m, WatermarkPos::Tile, 255, 2);
        assert_eq!(t.px(0, 0)[0], 255);
        assert_eq!(t.px(6, 0)[0], 255); // second tile at x = 4 + 2
        assert_eq!(t.px(4, 0)[0], 0);
        // Oversized mark is clipped, no panic.
        let big = flat(50, 50, [255, 0, 0, 255]);
        assert_eq!(
            watermark(&s, &big, WatermarkPos::Center, 255, 0).px(0, 0),
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn caption_and_join() {
        let s = flat(10, 6, [1, 1, 1, 255]);
        let band = flat(14, 3, [250, 250, 250, 255]);
        let c = add_caption(&s, &band, false);
        assert_eq!((c.w, c.h), (14, 9));
        assert_eq!(c.px(0, 0), [250, 250, 250, 255]);
        assert_eq!(c.px(2, 0), [1, 1, 1, 255]);
        assert_eq!(c.px(5, 7), [250, 250, 250, 255]);
        let t = add_caption(&s, &band, true);
        assert_eq!(t.px(0, 1), [250, 250, 250, 255]);
        assert_eq!(t.px(7, 4), [1, 1, 1, 255]);

        let a = flat(4, 2, [255, 0, 0, 255]);
        let b = flat(3, 6, [0, 255, 0, 255]);
        let bg = [9, 9, 9, 255];
        let j = join_side_by_side(&[a.clone(), b.clone()], true, 2, bg, Align::Start);
        assert_eq!((j.w, j.h), (9, 6));
        assert_eq!(j.px(0, 0), [255, 0, 0, 255]);
        assert_eq!(j.px(0, 2), bg);
        assert_eq!(j.px(4, 0), bg);
        assert_eq!(j.px(6, 0), [0, 255, 0, 255]);
        let jc = join_side_by_side(&[a.clone(), b.clone()], true, 2, bg, Align::Center);
        assert_eq!(jc.px(0, 2), [255, 0, 0, 255]);
        assert_eq!(jc.px(0, 1), bg);
        let je = join_side_by_side(&[a.clone(), b.clone()], true, 0, bg, Align::End);
        assert_eq!((je.w, je.h), (7, 6));
        assert_eq!(je.px(0, 4), [255, 0, 0, 255]);
        assert_eq!(je.px(0, 3), bg);
        let v = join_side_by_side(&[a, b], false, 1, bg, Align::End);
        assert_eq!((v.w, v.h), (4, 9));
        assert_eq!(v.px(3, 0), [255, 0, 0, 255]);
        assert_eq!(v.px(0, 3), bg);
        assert_eq!(v.px(1, 3), [0, 255, 0, 255]);
        assert_eq!(join_side_by_side(&[], true, 0, bg, Align::Start).w, 0);
    }

    #[test]
    fn pdf_multi_structure() {
        let imgs = [
            noisy(30, 20),
            flat(16, 16, [10, 200, 30, 128]),
            noisy(8, 40),
        ];
        let pdf = make_pdf_multi(&imgs, 80).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
        assert!(find(&pdf, b"/Count 3").is_some());
        let sx = find(&pdf, b"startxref\n").unwrap() + 10;
        let end = sx + pdf[sx..].iter().position(|&b| b == b'\n').unwrap();
        let xref: usize = std::str::from_utf8(&pdf[sx..end]).unwrap().parse().unwrap();
        assert!(pdf[xref..].starts_with(b"xref\n"));
        let mut lines = pdf[xref..].split(|&b| b == b'\n');
        lines.next();
        let hdr = std::str::from_utf8(lines.next().unwrap())
            .unwrap()
            .to_string();
        let total: usize = hdr.split(' ').nth(1).unwrap().parse().unwrap();
        assert_eq!(total, 2 + 3 * 3 + 1);
        lines.next(); // free entry
        for k in 1..total {
            let l = std::str::from_utf8(lines.next().unwrap()).unwrap();
            let off: usize = l[..10].parse().unwrap();
            assert!(
                pdf[off..].starts_with(format!("{k} 0 obj").as_bytes()),
                "obj {k}"
            );
        }
        assert_eq!(pdf.windows(10).filter(|w| *w == b"/DCTDecode").count(), 3);
        assert!(find(&pdf, b"/MediaBox [0 0 22.50 15.00]").is_some());
        let one = make_pdf_multi(&imgs[..1], 80).unwrap();
        assert!(find(&one, b"/Count 1").is_some());
        assert!(make_pdf_multi(&[], 80).unwrap_err().contains("Nenhuma"));
        assert!(make_pdf_multi(&[Shot::new(0, 0)], 80).is_err());
    }

    #[test]
    fn timing_1080p() {
        let s = noisy(1920, 1080);
        let t = Instant::now();
        let g = grayscale(&s, None);
        assert_eq!(g.w, 1920);
        let b = blur(&s, None, 8);
        assert_eq!(b.h, 1080);
        let e = t.elapsed().as_secs_f32();
        assert!(e < 2.0, "took {e}s");
    }
}
