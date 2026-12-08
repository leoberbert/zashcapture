//! Pixel operations used by the editor that are not colour effects (those live in `fx`):
//! strip removal/insertion, canvas anchoring, free rotation, resampling and compositing.
//! Pure functions over `Shot`; nothing here touches GL or the OS.

use crate::img::Shot;

/// Background used when an operation exposes new area: transparent for pictures that already
/// have transparency, opaque white otherwise.
pub fn background_for(img: &Shot) -> [u8; 4] {
    if img.has_alpha() {
        [0, 0, 0, 0]
    } else {
        [255, 255, 255, 255]
    }
}

/// Remove `h` rows starting at `y` (clamped). `None` when nothing is left or nothing would be removed.
pub fn remove_rows(src: &Shot, y: i32, h: i32) -> Option<Shot> {
    let y0 = y.clamp(0, src.h as i32) as u32;
    let y1 = (y.saturating_add(h)).clamp(0, src.h as i32) as u32;
    if y1 <= y0 || y1 - y0 >= src.h {
        return None;
    }
    let stride = src.w as usize * 4;
    let mut out = Shot::new(src.w, src.h - (y1 - y0));
    out.rgba[..y0 as usize * stride].copy_from_slice(&src.rgba[..y0 as usize * stride]);
    out.rgba[y0 as usize * stride..].copy_from_slice(&src.rgba[y1 as usize * stride..]);
    Some(out)
}

/// Remove `w` columns starting at `x` (clamped).
pub fn remove_cols(src: &Shot, x: i32, w: i32) -> Option<Shot> {
    let x0 = x.clamp(0, src.w as i32) as u32;
    let x1 = (x.saturating_add(w)).clamp(0, src.w as i32) as u32;
    if x1 <= x0 || x1 - x0 >= src.w {
        return None;
    }
    let mut out = Shot::new(src.w - (x1 - x0), src.h);
    for row in 0..src.h {
        let mut d = (row * out.w * 4) as usize;
        for (a, b) in [(0, x0), (x1, src.w)] {
            let s = ((row * src.w + a) * 4) as usize;
            let n = ((b - a) * 4) as usize;
            out.rgba[d..d + n].copy_from_slice(&src.rgba[s..s + n]);
            d += n;
        }
    }
    Some(out)
}

/// Insert `h` blank rows (filled with `fill`) before row `y`.
pub fn insert_rows(src: &Shot, y: i32, h: i32, fill: [u8; 4]) -> Option<Shot> {
    if h <= 0 {
        return None;
    }
    let y0 = y.clamp(0, src.h as i32) as u32;
    let stride = src.w as usize * 4;
    let mut out = Shot::filled(src.w, src.h + h as u32, fill);
    out.rgba[..y0 as usize * stride].copy_from_slice(&src.rgba[..y0 as usize * stride]);
    let d = (y0 as usize + h as usize) * stride;
    out.rgba[d..].copy_from_slice(&src.rgba[y0 as usize * stride..]);
    Some(out)
}

/// Insert `w` blank columns before column `x`.
pub fn insert_cols(src: &Shot, x: i32, w: i32, fill: [u8; 4]) -> Option<Shot> {
    if w <= 0 {
        return None;
    }
    let x0 = x.clamp(0, src.w as i32) as u32;
    let mut out = Shot::filled(src.w + w as u32, src.h, fill);
    for row in 0..src.h {
        let s = (row * src.w * 4) as usize;
        let d = (row * out.w * 4) as usize;
        let left = (x0 * 4) as usize;
        out.rgba[d..d + left].copy_from_slice(&src.rgba[s..s + left]);
        let right = ((src.w - x0) * 4) as usize;
        let d2 = d + ((x0 + w as u32) * 4) as usize;
        out.rgba[d2..d2 + right].copy_from_slice(&src.rgba[s + left..s + left + right]);
    }
    Some(out)
}

/// Straight-alpha "source over destination" of `src` onto `dst` at `(x, y)` (may be partly outside).
pub fn composite(dst: &mut Shot, src: &Shot, x: i32, y: i32) {
    for sy in 0..src.h as i64 {
        let dy = y as i64 + sy;
        if dy < 0 || dy >= dst.h as i64 {
            continue;
        }
        for sx in 0..src.w as i64 {
            let dx = x as i64 + sx;
            if dx < 0 || dx >= dst.w as i64 {
                continue;
            }
            let si = ((sy as u32 * src.w + sx as u32) * 4) as usize;
            let di = ((dy as u32 * dst.w + dx as u32) * 4) as usize;
            let sa = src.rgba[si + 3] as u32;
            if sa == 0 {
                continue;
            }
            let da = dst.rgba[di + 3] as u32;
            if sa == 255 || da == 0 {
                dst.rgba[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
                continue;
            }
            let t = da * (255 - sa) / 255;
            let oa = sa + t;
            for c in 0..3 {
                dst.rgba[di + c] =
                    ((src.rgba[si + c] as u32 * sa + dst.rgba[di + c] as u32 * t + oa / 2) / oa)
                        as u8;
            }
            dst.rgba[di + 3] = oa as u8;
        }
    }
}

/// New canvas of `nw` x `nh`. The old picture is anchored on a 3x3 grid (`ax`, `ay` in 0..=2,
/// 0 = left/top, 1 = centre, 2 = right/bottom); parts outside are cropped, new area gets `fill`.
pub fn canvas_resize(src: &Shot, nw: u32, nh: u32, ax: u8, ay: u8, fill: [u8; 4]) -> Shot {
    let (nw, nh) = (nw.max(1), nh.max(1));
    let off = |anchor: u8, old: u32, new: u32| -> i64 {
        match anchor {
            0 => 0,
            1 => (new as i64 - old as i64) / 2,
            _ => new as i64 - old as i64,
        }
    };
    let (ox, oy) = (off(ax, src.w, nw), off(ay, src.h, nh));
    let mut out = Shot::filled(nw, nh, fill);
    for y in 0..src.h as i64 {
        let dy = oy + y;
        if dy < 0 || dy >= nh as i64 {
            continue;
        }
        let x0 = (-ox).max(0);
        let x1 = (nw as i64 - ox).min(src.w as i64);
        if x1 <= x0 {
            continue;
        }
        let s = ((y as u32 * src.w + x0 as u32) * 4) as usize;
        let d = ((dy as u32 * nw + (ox + x0) as u32) * 4) as usize;
        let n = ((x1 - x0) * 4) as usize;
        out.rgba[d..d + n].copy_from_slice(&src.rgba[s..s + n]);
    }
    out
}

/// Canvas needed to hold a `w` x `h` picture rotated by `degrees`.
pub fn rotated_size(w: u32, h: u32, degrees: f32) -> (u32, u32) {
    let th = degrees.to_radians();
    let (s, c) = (th.sin().abs(), th.cos().abs());
    let (w, h) = (w as f32, h as f32);
    (
        ((w * c + h * s) - 1e-3).ceil().max(1.0) as u32,
        ((w * s + h * c) - 1e-3).ceil().max(1.0) as u32,
    )
}

/// Rotate by `degrees` clockwise with bilinear sampling. With `expand` the canvas grows to hold
/// the whole rotated picture, otherwise the size is kept and corners are cropped. Uncovered area is `fill`.
/// A result larger than 16000 px on a side is refused (the picture is returned unchanged).
pub fn rotate_free(src: &Shot, degrees: f32, expand: bool, fill: [u8; 4]) -> Shot {
    if src.is_empty() || !degrees.is_finite() {
        return src.clone();
    }
    let th = degrees.to_radians();
    let (s, c) = (th.sin(), th.cos());
    let (w, h) = (src.w as f32, src.h as f32);
    let (nw, nh) = if expand {
        rotated_size(src.w, src.h, degrees)
    } else {
        (src.w, src.h)
    };
    if nw > 16000 || nh > 16000 {
        return src.clone();
    }
    let mut out = Shot::filled(nw, nh, fill);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (ncx, ncy) = (nw as f32 / 2.0, nh as f32 / 2.0);
    let sample = |x: i64, y: i64| -> [f32; 4] {
        if x < 0 || y < 0 || x >= src.w as i64 || y >= src.h as i64 {
            fill.map(|v| v as f32)
        } else {
            src.px(x as u32, y as u32).map(|v| v as f32)
        }
    };
    for dy in 0..nh {
        for dx in 0..nw {
            let (px, py) = (dx as f32 + 0.5 - ncx, dy as f32 + 0.5 - ncy);
            let sx = px * c + py * s + cx - 0.5;
            let sy = -px * s + py * c + cy - 0.5;
            let (fx, fy) = (sx.floor(), sy.floor());
            let (tx, ty) = (sx - fx, sy - fy);
            let (ix, iy) = (fx as i64, fy as i64);
            let (a, b, cc, d) = (
                sample(ix, iy),
                sample(ix + 1, iy),
                sample(ix, iy + 1),
                sample(ix + 1, iy + 1),
            );
            // Fully outside the source: keep the fill colour exactly.
            if sx < -1.0 || sy < -1.0 || sx > w || sy > h {
                continue;
            }
            let mut o = [0u8; 4];
            for k in 0..4 {
                let top = a[k] * (1.0 - tx) + b[k] * tx;
                let bot = cc[k] * (1.0 - tx) + d[k] * tx;
                o[k] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
            }
            out.set(dx, dy, o);
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resample {
    Nearest,
    Bilinear,
    Bicubic,
    Lanczos,
}

impl Resample {
    pub const ALL: [Resample; 4] = [
        Resample::Nearest,
        Resample::Bilinear,
        Resample::Bicubic,
        Resample::Lanczos,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Resample::Nearest => "Vizinho",
            Resample::Bilinear => "Bilinear",
            Resample::Bicubic => "Bicúbico",
            Resample::Lanczos => "Lanczos",
        }
    }
}

/// Resize with the chosen resampling filter (`nw`/`nh` clamped to at least 1).
pub fn resize_with(src: &Shot, nw: u32, nh: u32, f: Resample) -> Shot {
    use image::imageops::FilterType;
    let (nw, nh) = (nw.max(1), nh.max(1));
    if src.is_empty() {
        return Shot::new(nw, nh);
    }
    let Some(img) = image::RgbaImage::from_raw(src.w, src.h, src.rgba.clone()) else {
        return src.clone();
    };
    let ft = match f {
        Resample::Nearest => FilterType::Nearest,
        Resample::Bilinear => FilterType::Triangle,
        Resample::Bicubic => FilterType::CatmullRom,
        Resample::Lanczos => FilterType::Lanczos3,
    };
    let r = image::imageops::resize(&img, nw, nh, ft);
    Shot {
        w: nw,
        h: nh,
        rgba: r.into_raw(),
    }
}

/// Size after scaling `(w, h)` by `pct` percent (each side at least 1).
pub fn scaled_size(w: u32, h: u32, pct: f32) -> (u32, u32) {
    let k = (pct / 100.0).max(0.0);
    (
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
    )
}

/// Height that keeps the aspect ratio of `(w, h)` for a new width.
pub fn height_for_width(w: u32, h: u32, nw: u32) -> u32 {
    ((nw as f64 * h as f64 / w.max(1) as f64).round() as u32).max(1)
}

/// Width that keeps the aspect ratio of `(w, h)` for a new height.
pub fn width_for_height(w: u32, h: u32, nh: u32) -> u32 {
    ((nh as f64 * w as f64 / h.max(1) as f64).round() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: u32, h: u32) -> Shot {
        let mut s = Shot::new(w, h);
        for y in 0..h {
            for x in 0..w {
                s.set(x, y, [x as u8, y as u8, 0, 255]);
            }
        }
        s
    }

    #[test]
    fn remove_rows_and_cols_shift_content() {
        let s = grid(6, 6);
        let r = remove_rows(&s, 2, 2).unwrap();
        assert_eq!((r.w, r.h), (6, 4));
        assert_eq!(r.px(1, 1), [1, 1, 0, 255]);
        assert_eq!(r.px(1, 2), [1, 4, 0, 255]);
        let c = remove_cols(&s, 1, 3).unwrap();
        assert_eq!((c.w, c.h), (3, 6));
        assert_eq!(c.px(0, 4), [0, 4, 0, 255]);
        assert_eq!(c.px(1, 4), [4, 4, 0, 255]);
        // clamped at the border, never removes everything
        assert_eq!(remove_rows(&s, 4, 10).unwrap().h, 4);
        assert!(remove_rows(&s, 0, 6).is_none());
        assert!(remove_cols(&s, 0, 100).is_none());
        assert!(remove_rows(&s, 10, 2).is_none());
    }

    #[test]
    fn insert_rows_and_cols_add_blank_strip() {
        let s = grid(4, 4);
        let r = insert_rows(&s, 1, 2, [9, 9, 9, 9]).unwrap();
        assert_eq!((r.w, r.h), (4, 6));
        assert_eq!(r.px(2, 0), [2, 0, 0, 255]);
        assert_eq!(r.px(2, 1), [9, 9, 9, 9]);
        assert_eq!(r.px(2, 2), [9, 9, 9, 9]);
        assert_eq!(r.px(2, 3), [2, 1, 0, 255]);
        let c = insert_cols(&s, 3, 1, [5, 5, 5, 5]).unwrap();
        assert_eq!((c.w, c.h), (5, 4));
        assert_eq!(c.px(2, 2), [2, 2, 0, 255]);
        assert_eq!(c.px(3, 2), [5, 5, 5, 5]);
        assert_eq!(c.px(4, 2), [3, 2, 0, 255]);
        assert!(insert_rows(&s, 1, 0, [0; 4]).is_none());
        // inserting at the very end appends
        assert_eq!(insert_rows(&s, 4, 1, [1; 4]).unwrap().px(0, 4), [1; 4]);
    }

    #[test]
    fn strips_round_trip() {
        let s = grid(5, 7);
        let ins = insert_rows(&s, 3, 2, [0, 0, 0, 0]).unwrap();
        let back = remove_rows(&ins, 3, 2).unwrap();
        assert_eq!(back.rgba, s.rgba);
        let ins = insert_cols(&s, 2, 3, [0, 0, 0, 0]).unwrap();
        assert_eq!(remove_cols(&ins, 2, 3).unwrap().rgba, s.rgba);
    }

    #[test]
    fn composite_blends_and_clips() {
        let mut d = Shot::filled(3, 3, [0, 0, 0, 255]);
        let mut s = Shot::filled(2, 2, [255, 255, 255, 255]);
        s.set(1, 1, [255, 255, 255, 0]);
        composite(&mut d, &s, 2, 2); // only (2,2) lands inside
        assert_eq!(d.px(2, 2), [255, 255, 255, 255]);
        assert_eq!(d.px(1, 1), [0, 0, 0, 255]);
        let half = Shot::filled(1, 1, [200, 100, 0, 128]);
        composite(&mut d, &half, 0, 0);
        let p = d.px(0, 0);
        assert!(p[0] > 90 && p[0] < 110 && p[3] == 255, "{p:?}");
        composite(&mut d, &s, -10, -10); // fully outside: no panic, no change
        assert_eq!(d.px(1, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn canvas_resize_anchors() {
        let s = Shot::filled(2, 2, [1, 1, 1, 255]);
        let f = [9, 9, 9, 255];
        let tl = canvas_resize(&s, 4, 4, 0, 0, f);
        assert_eq!(tl.px(0, 0), [1, 1, 1, 255]);
        assert_eq!(tl.px(3, 3), f);
        let br = canvas_resize(&s, 4, 4, 2, 2, f);
        assert_eq!(br.px(3, 3), [1, 1, 1, 255]);
        assert_eq!(br.px(0, 0), f);
        let c = canvas_resize(&s, 4, 4, 1, 1, f);
        assert_eq!(c.px(1, 1), [1, 1, 1, 255]);
        assert_eq!(c.px(0, 0), f);
        // shrinking crops from the anchor
        let g = grid(4, 4);
        let crop = canvas_resize(&g, 2, 2, 2, 2, f);
        assert_eq!(crop.px(0, 0), [2, 2, 0, 255]);
        let crop = canvas_resize(&g, 2, 2, 0, 0, f);
        assert_eq!(crop.px(1, 1), [1, 1, 0, 255]);
    }

    #[test]
    fn rotate_free_90_expands_and_maps_corners() {
        let g = grid(4, 2);
        let r = rotate_free(&g, 90.0, true, [0, 0, 0, 0]);
        assert_eq!((r.w, r.h), (2, 4));
        // clockwise: top-left pixel moves to top-right
        assert_eq!(r.px(1, 0), [0, 0, 0, 255]);
        let same = rotate_free(&g, 0.0, false, [0, 0, 0, 0]);
        assert_eq!(same.rgba, g.rgba);
        let k = rotate_free(&g, 33.0, false, [7, 7, 7, 255]);
        assert_eq!((k.w, k.h), (4, 2));
        assert!(rotate_free(&g, f32::NAN, true, [0; 4]).rgba == g.rgba);
    }

    #[test]
    fn rotated_size_matches_geometry_and_oversized_results_are_refused() {
        assert_eq!(rotated_size(4, 2, 90.0), (2, 4));
        assert_eq!(rotated_size(100, 100, 0.0), (100, 100));
        let (w, h) = rotated_size(16000, 16000, 45.0);
        assert!(
            w > 16000 && h > 16000,
            "{w}x{h} must trip the 16000 px limit"
        );
        assert_eq!(rotated_size(10, 10, 180.0), (10, 10));
    }

    #[test]
    fn rotate_free_45_grows_canvas_with_fill() {
        let s = Shot::filled(10, 10, [200, 0, 0, 255]);
        let r = rotate_free(&s, 45.0, true, [0, 0, 0, 0]);
        assert!(r.w >= 14 && r.w <= 15, "{}", r.w);
        assert_eq!(r.px(0, 0)[3], 0);
        assert_eq!(r.px(r.w / 2, r.h / 2), [200, 0, 0, 255]);
    }

    #[test]
    fn resample_changes_size_for_every_filter() {
        let g = grid(8, 8);
        for f in Resample::ALL {
            let r = resize_with(&g, 4, 16, f);
            assert_eq!((r.w, r.h), (4, 16));
        }
        let up = resize_with(
            &Shot::filled(2, 2, [10, 20, 30, 255]),
            6,
            6,
            Resample::Nearest,
        );
        assert_eq!(up.px(5, 5), [10, 20, 30, 255]);
        assert_eq!(resize_with(&g, 0, 0, Resample::Bilinear).w, 1);
    }

    #[test]
    fn size_math() {
        assert_eq!(scaled_size(200, 100, 50.0), (100, 50));
        assert_eq!(scaled_size(1, 1, 1.0), (1, 1));
        assert_eq!(height_for_width(400, 300, 200), 150);
        assert_eq!(width_for_height(400, 300, 150), 200);
        assert_eq!(height_for_width(0, 0, 10), 1);
    }

    #[test]
    fn background_depends_on_alpha() {
        assert_eq!(
            background_for(&Shot::filled(2, 2, [1, 1, 1, 255])),
            [255, 255, 255, 255]
        );
        let mut s = Shot::filled(2, 2, [1, 1, 1, 255]);
        s.set(0, 0, [1, 1, 1, 0]);
        assert_eq!(background_for(&s), [0, 0, 0, 0]);
    }
}
