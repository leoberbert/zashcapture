//! Editor selection model: rectangle, ellipse, freehand polygon and the inverse of any of them.
//! Pure geometry over image pixels (no GL, no OS), so everything here is unit-tested.
//!
//! A selection is described by its clamped bounding box `rect` plus a membership test
//! (`contains`). Rectangles and ellipses are analytic (no stored mask); freehand polygons keep a
//! mask over their bounding box; the inverse wraps the original selection.

use crate::img::Shot;
use std::rc::Rc;

/// `(x, y, w, h)` in image pixels.
pub type IRect = (i32, i32, i32, i32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SelShape {
    Rect,
    Ellipse,
    Freehand,
}

#[derive(Clone, Debug)]
enum Kind {
    Rect,
    Ellipse,
    Poly {
        pts: Rc<Vec<(f32, f32)>>,
        mask: Rc<Vec<u8>>,
    },
    Inverted(Box<Selection>),
}

#[derive(Clone, Debug)]
pub struct Selection {
    /// Bounding box, always inside the image and never empty.
    pub rect: IRect,
    kind: Kind,
}

/// Intersect `r` with a `w` x `h` image. `None` when nothing is left.
pub fn clamp(w: u32, h: u32, r: IRect) -> Option<IRect> {
    let x0 = (r.0 as i64).max(0);
    let y0 = (r.1 as i64).max(0);
    let x1 = (r.0 as i64 + r.2 as i64).min(w as i64);
    let y1 = (r.1 as i64 + r.3 as i64).min(h as i64);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
}

/// Normalised rectangle spanned by two corner points (image coordinates, rounded outwards to pixels).
pub fn rect_from_points(a: (f32, f32), b: (f32, f32)) -> IRect {
    let x0 = a.0.min(b.0).floor() as i32;
    let y0 = a.1.min(b.1).floor() as i32;
    let x1 = a.0.max(b.0).ceil() as i32;
    let y1 = a.1.max(b.1).ceil() as i32;
    (x0, y0, x1 - x0, y1 - y0)
}

impl Selection {
    pub fn rect(img_w: u32, img_h: u32, r: IRect) -> Option<Selection> {
        clamp(img_w, img_h, r).map(|rect| Selection {
            rect,
            kind: Kind::Rect,
        })
    }

    pub fn ellipse(img_w: u32, img_h: u32, r: IRect) -> Option<Selection> {
        clamp(img_w, img_h, r).map(|rect| Selection {
            rect,
            kind: Kind::Ellipse,
        })
    }

    /// Whole image.
    pub fn all(img_w: u32, img_h: u32) -> Option<Selection> {
        Selection::rect(img_w, img_h, (0, 0, img_w as i32, img_h as i32))
    }

    /// Rectangle or ellipse of the given shape; freehand falls back to a rectangle.
    pub fn of_shape(shape: SelShape, img_w: u32, img_h: u32, r: IRect) -> Option<Selection> {
        match shape {
            SelShape::Ellipse => Selection::ellipse(img_w, img_h, r),
            _ => Selection::rect(img_w, img_h, r),
        }
    }

    /// Even-odd polygon selection through pixel centres. `None` for fewer than 3 points or an empty area.
    pub fn polygon(img_w: u32, img_h: u32, pts: &[(f32, f32)]) -> Option<Selection> {
        if pts.len() < 3 {
            return None;
        }
        let mut lo = (f32::MAX, f32::MAX);
        let mut hi = (f32::MIN, f32::MIN);
        for p in pts {
            lo = (lo.0.min(p.0), lo.1.min(p.1));
            hi = (hi.0.max(p.0), hi.1.max(p.1));
        }
        let rect = clamp(img_w, img_h, rect_from_points(lo, hi))?;
        let (rw, rh) = (rect.2 as usize, rect.3 as usize);
        let mut mask = vec![0u8; rw * rh];
        let mut xs: Vec<f32> = Vec::new();
        for row in 0..rh {
            let yc = (rect.1 as usize + row) as f32 + 0.5;
            xs.clear();
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                if (a.1 <= yc && b.1 > yc) || (b.1 <= yc && a.1 > yc) {
                    xs.push(a.0 + (yc - a.1) / (b.1 - a.1) * (b.0 - a.0));
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks_exact(2) {
                let c0 = (pair[0] - 0.5 - rect.0 as f32).ceil().max(0.0) as i64;
                let c1 = (pair[1] - 0.5 - rect.0 as f32).ceil().min(rw as f32) as i64;
                for c in c0..c1 {
                    mask[row * rw + c as usize] = 255;
                }
            }
        }
        if mask.iter().all(|m| *m == 0) {
            return None;
        }
        Some(Selection {
            rect,
            kind: Kind::Poly {
                pts: Rc::new(pts.to_vec()),
                mask: Rc::new(mask),
            },
        })
    }

    /// Complement over the whole `img_w` x `img_h` image. `None` when nothing would remain selected.
    pub fn invert(&self, img_w: u32, img_h: u32) -> Option<Selection> {
        if let Kind::Inverted(inner) = &self.kind {
            return Some((**inner).clone());
        }
        if self.covers(img_w, img_h) {
            return None;
        }
        Some(Selection {
            rect: (0, 0, img_w as i32, img_h as i32),
            kind: Kind::Inverted(Box::new(self.clone())),
        })
    }

    /// True when every pixel of the image is selected.
    pub fn covers(&self, img_w: u32, img_h: u32) -> bool {
        matches!(self.kind, Kind::Rect) && self.rect == (0, 0, img_w as i32, img_h as i32)
    }

    pub fn shape(&self) -> SelShape {
        match &self.kind {
            Kind::Rect => SelShape::Rect,
            Kind::Ellipse => SelShape::Ellipse,
            _ => SelShape::Freehand,
        }
    }

    #[cfg(test)]
    pub fn is_inverted(&self) -> bool {
        matches!(self.kind, Kind::Inverted(_))
    }

    /// Rectangles and ellipses can be moved and resized by their bounding box.
    pub fn is_parametric(&self) -> bool {
        matches!(self.kind, Kind::Rect | Kind::Ellipse)
    }

    /// Rectangle kind (no mask needed).
    pub fn is_plain_rect(&self) -> bool {
        matches!(self.kind, Kind::Rect)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        let (rx, ry, rw, rh) = self.rect;
        match &self.kind {
            Kind::Inverted(inner) => !inner.contains(x, y),
            _ if x < rx || y < ry || x >= rx + rw || y >= ry + rh => false,
            Kind::Rect => true,
            Kind::Ellipse => {
                let a = rw as f32 / 2.0;
                let b = rh as f32 / 2.0;
                let dx = (x - rx) as f32 + 0.5 - a;
                let dy = (y - ry) as f32 + 0.5 - b;
                (dx * dx) / (a * a) + (dy * dy) / (b * b) <= 1.0
            }
            Kind::Poly { mask, .. } => mask[((y - ry) * rw + (x - rx)) as usize] != 0,
        }
    }

    /// Closed polylines (image coordinates) tracing the border, for drawing marching ants.
    pub fn outline(&self) -> Vec<Vec<(f32, f32)>> {
        let (x, y, w, h) = self.rect;
        let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
        match &self.kind {
            Kind::Rect => vec![vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]],
            Kind::Ellipse => vec![ellipse_points(x0, y0, x1, y1)],
            Kind::Poly { pts, .. } => vec![pts.as_ref().clone()],
            Kind::Inverted(inner) => {
                let mut v = vec![vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]];
                v.extend(inner.outline());
                v
            }
        }
    }

    /// Same shape moved by `(dx, dy)`; rectangles and ellipses only (clamped to the image).
    pub fn moved(&self, dx: i32, dy: i32, img_w: u32, img_h: u32) -> Option<Selection> {
        if !self.is_parametric() {
            return None;
        }
        let (x, y, w, h) = self.rect;
        let nx = (x + dx).clamp(0, (img_w as i32 - w).max(0));
        let ny = (y + dy).clamp(0, (img_h as i32 - h).max(0));
        Selection::of_shape(self.shape(), img_w, img_h, (nx, ny, w, h))
    }

    // ------------------------------------------------------------------ pixel access

    /// Copy of the selected pixels, bounding-box sized; pixels outside the shape become transparent.
    pub fn extract(&self, src: &Shot) -> Option<Shot> {
        let (x, y, w, h) = self.rect;
        let mut out = src.crop(x, y, w, h)?;
        if !self.is_plain_rect() {
            for row in 0..out.h as i32 {
                for col in 0..out.w as i32 {
                    if !self.contains(x + col, y + row) {
                        let i = ((row as u32 * out.w + col as u32) * 4) as usize;
                        out.rgba[i + 3] = 0;
                    }
                }
            }
        }
        Some(out)
    }

    /// Run a same-size filter on the bounding box and keep the result only inside the shape.
    /// `None` when `f` changed the size of the region.
    pub fn apply(&self, src: &Shot, f: impl FnOnce(&Shot) -> Shot) -> Option<Shot> {
        let (x, y, w, h) = self.rect;
        let crop = src.crop(x, y, w, h)?;
        let res = f(&crop);
        if res.w != crop.w || res.h != crop.h {
            return None;
        }
        let mut out = src.clone();
        let stride = src.w as usize * 4;
        for row in 0..h {
            if self.is_plain_rect() {
                let d = (y + row) as usize * stride + x as usize * 4;
                let s = row as usize * w as usize * 4;
                out.rgba[d..d + w as usize * 4].copy_from_slice(&res.rgba[s..s + w as usize * 4]);
            } else {
                for col in 0..w {
                    if self.contains(x + col, y + row) {
                        let d = (y + row) as usize * stride + (x + col) as usize * 4;
                        let s = (row as usize * w as usize + col as usize) * 4;
                        out.rgba[d..d + 4].copy_from_slice(&res.rgba[s..s + 4]);
                    }
                }
            }
        }
        Some(out)
    }

    /// Run a whole-image filter and keep its result only OUTSIDE the shape (used by spotlight).
    pub fn keep_inside(&self, src: &Shot, f: impl FnOnce(&Shot) -> Shot) -> Option<Shot> {
        let res = f(src);
        if res.w != src.w || res.h != src.h {
            return None;
        }
        let mut out = res;
        for y in 0..src.h as i32 {
            for x in 0..src.w as i32 {
                if self.contains(x, y) {
                    let i = ((y as u32 * src.w + x as u32) * 4) as usize;
                    out.rgba[i..i + 4].copy_from_slice(&src.rgba[i..i + 4]);
                }
            }
        }
        Some(out)
    }

    /// Fill the selected pixels with `c`.
    pub fn fill(&self, src: &Shot, c: [u8; 4]) -> Shot {
        let mut out = src.clone();
        let (x, y, w, h) = self.rect;
        for row in y..y + h {
            for col in x..x + w {
                if self.contains(col, row) {
                    let i = ((row as u32 * out.w + col as u32) * 4) as usize;
                    out.rgba[i..i + 4].copy_from_slice(&c);
                }
            }
        }
        out
    }
}

fn ellipse_points(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<(f32, f32)> {
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (rx, ry) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let n = 72;
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            (cx + a.cos() * rx, cy + a.sin() * ry)
        })
        .collect()
}

/// Which of the 8 resize handles (0..8: NW N NE E SE S SW W) of `r` lies within `tol` of `p`.
pub fn hit_handle(r: IRect, p: (f32, f32), tol: f32) -> Option<u8> {
    let (x0, y0, x1, y1) = (
        r.0 as f32,
        r.1 as f32,
        (r.0 + r.2) as f32,
        (r.1 + r.3) as f32,
    );
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let pts = [
        (x0, y0),
        (mx, y0),
        (x1, y0),
        (x1, my),
        (x1, y1),
        (mx, y1),
        (x0, y1),
        (x0, my),
    ];
    pts.iter()
        .position(|h| (h.0 - p.0).abs() <= tol && (h.1 - p.1).abs() <= tol)
        .map(|i| i as u8)
}

/// Rectangle `r` after dragging `handle` to `p`, normalised (flipping when dragged past the opposite side).
pub fn drag_handle(r: IRect, handle: u8, p: (f32, f32)) -> IRect {
    let (mut x0, mut y0, mut x1, mut y1) = (
        r.0 as f32,
        r.1 as f32,
        (r.0 + r.2) as f32,
        (r.1 + r.3) as f32,
    );
    let (west, east) = (matches!(handle, 0 | 6 | 7), matches!(handle, 2 | 3 | 4));
    let (north, south) = (matches!(handle, 0..=2), matches!(handle, 4..=6));
    if west {
        x0 = p.0;
    }
    if east {
        x1 = p.0;
    }
    if north {
        y0 = p.1;
    }
    if south {
        y1 = p.1;
    }
    rect_from_points((x0, y0), (x1, y1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: u32, h: u32) -> Shot {
        let mut s = Shot::new(w, h);
        for y in 0..h {
            for x in 0..w {
                s.set(x, y, [x as u8, y as u8, 7, 255]);
            }
        }
        s
    }

    #[test]
    fn rect_is_clamped_and_empty_is_none() {
        let s = Selection::rect(10, 10, (-5, -5, 10, 10)).unwrap();
        assert_eq!(s.rect, (0, 0, 5, 5));
        assert!(Selection::rect(10, 10, (20, 20, 5, 5)).is_none());
        assert!(Selection::rect(10, 10, (2, 2, 0, 5)).is_none());
    }

    #[test]
    fn rect_from_points_rounds_outwards() {
        assert_eq!(rect_from_points((5.2, 8.9), (1.1, 2.0)), (1, 2, 5, 7));
    }

    #[test]
    fn ellipse_excludes_corners() {
        let s = Selection::ellipse(100, 100, (0, 0, 100, 100)).unwrap();
        assert!(s.contains(50, 50));
        assert!(!s.contains(1, 1));
        assert!(!s.contains(98, 98));
        assert!(s.contains(50, 1));
    }

    #[test]
    fn polygon_triangle_membership() {
        let s = Selection::polygon(20, 20, &[(0.0, 0.0), (20.0, 0.0), (0.0, 20.0)]).unwrap();
        assert!(s.contains(2, 2));
        assert!(!s.contains(18, 18));
        assert_eq!(s.rect, (0, 0, 20, 20));
        assert!(Selection::polygon(20, 20, &[(0.0, 0.0), (5.0, 5.0)]).is_none());
    }

    #[test]
    fn invert_complements_and_round_trips() {
        let r = Selection::rect(10, 10, (2, 2, 3, 3)).unwrap();
        let inv = r.invert(10, 10).unwrap();
        assert!(inv.is_inverted());
        assert!(!inv.contains(3, 3));
        assert!(inv.contains(0, 0));
        assert!(inv.contains(9, 9));
        assert_eq!(inv.rect, (0, 0, 10, 10));
        let back = inv.invert(10, 10).unwrap();
        assert!(back.contains(3, 3) && !back.contains(0, 0));
        assert!(Selection::all(10, 10).unwrap().invert(10, 10).is_none());
        assert_eq!(inv.outline().len(), 2);
    }

    #[test]
    fn extract_masks_outside_shape() {
        let src = grid(10, 10);
        let s = Selection::ellipse(10, 10, (0, 0, 10, 10)).unwrap();
        let e = s.extract(&src).unwrap();
        assert_eq!((e.w, e.h), (10, 10));
        assert_eq!(e.px(0, 0)[3], 0);
        assert_eq!(e.px(5, 5), [5, 5, 7, 255]);
        let r = Selection::rect(10, 10, (2, 3, 4, 2))
            .unwrap()
            .extract(&src)
            .unwrap();
        assert_eq!((r.w, r.h), (4, 2));
        assert_eq!(r.px(0, 0), [2, 3, 7, 255]);
    }

    #[test]
    fn apply_only_touches_selection() {
        let src = grid(10, 10);
        let s = Selection::rect(10, 10, (2, 2, 3, 3)).unwrap();
        let out = s
            .apply(&src, |c| Shot::filled(c.w, c.h, [9, 9, 9, 255]))
            .unwrap();
        assert_eq!(out.px(2, 2), [9, 9, 9, 255]);
        assert_eq!(out.px(4, 4), [9, 9, 9, 255]);
        assert_eq!(out.px(5, 5), src.px(5, 5));
        assert_eq!(out.px(1, 1), src.px(1, 1));
        // size-changing filters are rejected
        assert!(s.apply(&src, |c| Shot::new(c.w + 1, c.h)).is_none());
        // inverse selection touches everything else
        let inv = s.invert(10, 10).unwrap();
        let o2 = inv
            .apply(&src, |c| Shot::filled(c.w, c.h, [1, 1, 1, 255]))
            .unwrap();
        assert_eq!(o2.px(3, 3), src.px(3, 3));
        assert_eq!(o2.px(0, 0), [1, 1, 1, 255]);
    }

    #[test]
    fn keep_inside_darkens_outside_only() {
        let src = Shot::filled(6, 6, [200, 200, 200, 255]);
        let s = Selection::ellipse(6, 6, (1, 1, 4, 4)).unwrap();
        let out = s
            .keep_inside(&src, |x| Shot::filled(x.w, x.h, [0, 0, 0, 255]))
            .unwrap();
        assert_eq!(out.px(3, 3), [200, 200, 200, 255]);
        assert_eq!(out.px(0, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn fill_respects_mask() {
        let src = Shot::filled(6, 6, [1, 2, 3, 255]);
        let s = Selection::ellipse(6, 6, (0, 0, 6, 6)).unwrap();
        let out = s.fill(&src, [0, 0, 0, 0]);
        assert_eq!(out.px(3, 3)[3], 0);
        assert_eq!(out.px(0, 0), [1, 2, 3, 255]);
    }

    #[test]
    fn move_clamps_inside_image() {
        let s = Selection::rect(10, 10, (2, 2, 4, 4)).unwrap();
        let m = s.moved(100, -100, 10, 10).unwrap();
        assert_eq!(m.rect, (6, 0, 4, 4));
        let poly = Selection::polygon(10, 10, &[(0.0, 0.0), (5.0, 0.0), (0.0, 5.0)]).unwrap();
        assert!(poly.moved(1, 1, 10, 10).is_none());
    }

    #[test]
    fn handles_hit_and_drag() {
        let r = (10, 10, 20, 20);
        assert_eq!(hit_handle(r, (10.0, 10.0), 3.0), Some(0));
        assert_eq!(hit_handle(r, (20.0, 30.0), 3.0), Some(5));
        assert_eq!(hit_handle(r, (20.0, 20.0), 3.0), None);
        assert_eq!(drag_handle(r, 4, (40.0, 50.0)), (10, 10, 30, 40));
        assert_eq!(drag_handle(r, 7, (5.0, 99.0)), (5, 10, 25, 20));
        // dragging past the opposite edge flips
        assert_eq!(drag_handle(r, 2, (0.0, 40.0)), (0, 30, 10, 10));
    }
}
