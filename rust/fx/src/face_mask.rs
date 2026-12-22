//! "Mặt nạ" (ADR-013): a face hidden under a blur or tiles, or a picture hung on it (glasses, cat
//! ears), drawn into an NV12 frame.
//!
//! The pictures are square PNGs of our own (`app/Assets/Masks`): [`SPAN`] face units wide and high,
//! the point between the eyes at [`ORIGIN`]. They are flat: `shortcut: a face turned far to the
//! side shows it, bend them over the face's curve when that matters`.

use crate::background_hq::{lerp_col, lerp_row, tiny_tap, Tap, Tiny};
use crate::face_tracker::{Affine, Face};

/// Face units (half face widths) a mask picture covers.
pub const SPAN: f32 = 4.0;
/// Where the point between the eyes is in it, from its top left corner.
pub const ORIGIN: [f32; 2] = [2.0, 2.4];

/// How long a hidden face stays hidden after it was lost: turning away must not show it.
const COVER_HOLD_MS: f64 = 1500.0;

/// A mask picture: Y, U, V, alpha, already multiplied by alpha, at full size, half, quarter…
#[derive(Default)]
pub struct Sprite {
    levels: Vec<(usize, Vec<[u8; 4]>)>,
    /// The part that is not empty, in face units from the top left corner: (u0, v0, u1, v1).
    filled: [f32; 4],
}

impl Sprite {
    /// From premultiplied BGRA; `None` unless square and at least 16 x 16.
    pub fn new(w: u32, h: u32, bgra: &[u8]) -> Option<Sprite> {
        let n = w as usize;
        if w != h || n < 16 || bgra.len() < n * n * 4 {
            return None;
        }
        let first: Vec<[u8; 4]> = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .take(n * n)
            .map(|p| {
                let [b, g, r, a] = p.map(|v| v as f32);
                let k = a / 255.0;
                [
                    16.0 * k + 0.257 * r + 0.504 * g + 0.098 * b,
                    128.0 * k - 0.148 * r - 0.291 * g + 0.439 * b,
                    128.0 * k + 0.439 * r - 0.368 * g - 0.071 * b,
                    a,
                ]
                .map(|v| (v + 0.5) as u8)
            })
            .collect();
        let mut filled = [SPAN, SPAN, 0.0, 0.0];
        for (i, _) in first.iter().enumerate().filter(|(_, p)| p[3] > 0) {
            let (u, v) = ((i % n) as f32, (i / n) as f32);
            let k = SPAN / n as f32;
            filled = [
                filled[0].min((u - 1.0) * k),
                filled[1].min((v - 1.0) * k),
                filled[2].max((u + 2.0) * k),
                filled[3].max((v + 2.0) * k),
            ];
        }
        let mut levels = vec![(n, first)];
        while let Some((n, px)) = levels.last().filter(|(n, _)| *n >= 32) {
            let half = n / 2;
            let small = (0..half * half)
                .map(|i| {
                    let at = i / half * 2 * n + i % half * 2;
                    std::array::from_fn(|c| {
                        let sum = [at, at + 1, at + n, at + n + 1]
                            .iter()
                            .map(|&p| px[p][c] as u32)
                            .sum::<u32>();
                        ((sum + 2) / 4) as u8
                    })
                })
                .collect();
            levels.push((half, small));
        }
        Some(Sprite { levels, filled })
    }

    /// The picture's pixel at (s, t), between its neighbours; nothing outside.
    #[inline]
    fn at(px: &[[u8; 4]], n: usize, s: f32, t: f32) -> [f32; 4] {
        let (s, t) = (s - 0.5, t - 0.5);
        if !(s >= 0.0 && t >= 0.0) || s >= (n - 1) as f32 || t >= (n - 1) as f32 {
            return [0.0; 4];
        }
        let (i, j) = (s as usize, t as usize);
        let (fs, ft) = (s - i as f32, t - j as f32);
        let r0 = &px[j * n + i..][..2];
        let r1 = &px[(j + 1) * n + i..][..2];
        std::array::from_fn(|c| {
            let top = r0[0][c] as f32 + (r0[1][c] as f32 - r0[0][c] as f32) * fs;
            let bottom = r1[0][c] as f32 + (r1[1][c] as f32 - r1[0][c] as f32) * fs;
            top + (bottom - top) * ft
        })
    }

    /// Hangs the picture on a face.
    pub fn draw(
        &self,
        frame: &Affine,
        y: &mut [u8],
        uv: &mut [u8],
        pitch: usize,
        w: usize,
        h: usize,
    ) {
        let Some(back) = frame.inverse() else { return };
        let [u0, v0, u1, v1] = self.filled;
        let corners = [u0, u1].map(|u| [v0, v1].map(|v| frame.at(u - ORIGIN[0], v - ORIGIN[1])));
        let Some((x0, y0, x1, y1)) = bounds(corners.as_flattened(), w, h) else {
            return;
        };
        // The level with at least as many pixels as the picture shows.
        let shown = (frame.x[0] * frame.y[1] - frame.x[1] * frame.y[0])
            .abs()
            .sqrt()
            * SPAN;
        let Some((n, px)) = self
            .levels
            .iter()
            .rev()
            .find(|(n, _)| *n as f32 >= shown)
            .or(self.levels.first())
        else {
            return;
        };
        let k = *n as f32 / SPAN;
        let sample = |x: f32, yy: f32| {
            let [u, v] = back.at(x, yy);
            Self::at(px, *n, (u + ORIGIN[0]) * k, (v + ORIGIN[1]) * k)
        };
        for yy in y0..y1 {
            for x in x0..x1 {
                let s = sample(x as f32 + 0.5, yy as f32 + 0.5);
                if s[3] > 0.0 {
                    let p = &mut y[yy * pitch + x];
                    *p = (*p as f32 * (1.0 - s[3] / 255.0) + s[0] + 0.5) as u8;
                }
            }
        }
        for cy in y0 / 2..y1 / 2 {
            for cx in x0 / 2..x1 / 2 {
                let s = sample((2 * cx + 1) as f32, (2 * cy + 1) as f32);
                if s[3] > 0.0 {
                    for c in 0..2 {
                        let p = &mut uv[cy * pitch + 2 * cx + c];
                        *p = (*p as f32 * (1.0 - s[3] / 255.0) + s[1 + c] + 0.5) as u8;
                    }
                }
            }
        }
    }
}

/// The even rectangle (x0, y0, x1, y1) around some points, inside the picture; `None`: outside it.
fn bounds(points: &[[f32; 2]], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let edge = |axis: usize, size: usize| {
        let (lo, hi) = points.iter().fold((f32::MAX, f32::MIN), |(l, h), p| {
            (l.min(p[axis]), h.max(p[axis]))
        });
        let even = size & !1;
        let lo = (lo.max(0.0) as usize) & !1;
        let hi = ((hi.max(0.0) as usize + 2) & !1).min(even);
        (lo < hi).then_some((lo, hi))
    };
    let ((x0, x1), (y0, y1)) = (edge(0, w)?, edge(1, h)?);
    Some((x0, y0, x1, y1))
}

/// Hides faces under a blur or tiles.
#[derive(Default)]
pub struct Cover {
    held: Vec<(Face, f64)>,
    tiny: Tiny,
}

impl Cover {
    /// `faces`: every face seen now ([`crate::face_tracker::FaceTracker::faces`]).
    #[expect(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        faces: &[Face],
        mosaic: bool,
        now_ms: f64,
        y: &mut [u8],
        uv: &mut [u8],
        pitch: usize,
        w: usize,
        h: usize,
    ) {
        self.held.retain(|(old, seen)| {
            now_ms - seen < COVER_HOLD_MS && !faces.iter().any(|f| f.same(old))
        });
        self.held.extend(faces.iter().map(|f| (*f, now_ms)));
        for (face, _) in &self.held {
            hide(&mut self.tiny, &face.oval, mosaic, y, uv, pitch, w, h);
        }
    }

    /// The whole picture, while nobody knows where the faces are.
    pub fn draw_all(mosaic: bool, y: &mut [u8], uv: &mut [u8], pitch: usize, w: usize, h: usize) {
        let (fw, fh) = (w as f32, h as f32);
        let all = Affine {
            o: [fw / 2.0, fh / 2.0],
            x: [fw, 0.0],
            y: [0.0, fh],
        };
        hide(&mut Tiny::default(), &all, mosaic, y, uv, pitch, w, h);
    }

    pub fn reset(&mut self) {
        self.held.clear();
    }
}

#[expect(clippy::too_many_arguments)]
fn hide(
    tiny: &mut Tiny,
    oval: &Affine,
    mosaic: bool,
    y: &mut [u8],
    uv: &mut [u8],
    pitch: usize,
    w: usize,
    h: usize,
) {
    let Some(back) = oval.inverse() else { return };
    let (hx, hy) = (oval.x[0].hypot(oval.y[0]), oval.x[1].hypot(oval.y[1]));
    let corners = [
        [oval.o[0] - hx, oval.o[1] - hy],
        [oval.o[0] + hx, oval.o[1] + hy],
    ];
    let Some((x0, y0, x1, y1)) = bounds(&corners, w, h) else {
        return;
    };
    let (rw, rh) = (x1 - x0, y1 - y0);
    // About a dozen cells across a face: nobody is recognised from that.
    let block = (hx.max(hy) / 6.0).max(2.0);
    let size = [rw, rh].map(|n| ((n as f32 / block) as usize).max(1));
    let size = (size[0], size[1]);
    let radius = if mosaic { 0 } else { 1 };
    let (y, uv) = (&mut y[y0 * pitch + x0..], &mut uv[y0 / 2 * pitch + x0..]);
    tiny.make(y, uv, pitch, rw, rh, (&[0], 1, 1), size, size, radius);
    let cover = |x: usize, yy: usize| {
        let [u, v] = back.at((x0 + x) as f32 + 0.5, (y0 + yy) as f32 + 0.5);
        // Whole inside, soft over the last tenth.
        (((1.0 - (u * u + v * v)) * 5.0).clamp(0.0, 1.0) * 256.0) as i32
    };
    let taps = |n: usize| {
        (0..n)
            .map(|x| tiny_tap(x, n, size.0, mosaic))
            .collect::<Vec<Tap>>()
    };
    let (luma_cols, chroma_cols) = (taps(rw), taps(rw / 2));
    let mut small = Vec::new();
    for yy in 0..rh {
        lerp_row(
            &tiny.luma,
            size.0,
            tiny_tap(yy, rh, size.1, mosaic),
            &mut small,
        );
        for (x, p) in y[yy * pitch..][..rw].iter_mut().enumerate() {
            let a = cover(x, yy);
            *p = ((*p as i32 * (256 - a) + lerp_col(&small, &luma_cols[x], 1, 0) * a) >> 8) as u8;
        }
    }
    for cy in 0..rh / 2 {
        lerp_row(
            &tiny.chroma,
            2 * size.0,
            tiny_tap(cy, rh / 2, size.1, mosaic),
            &mut small,
        );
        for (i, p) in uv[cy * pitch..][..rw].iter_mut().enumerate() {
            let a = cover(i & !1, 2 * cy);
            *p = ((*p as i32 * (256 - a) + lerp_col(&small, &chroma_cols[i / 2], 2, i % 2) * a)
                >> 8) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 320;
    const H: usize = 240;

    fn face(cx: f32, cy: f32) -> Face {
        let to = |k: f32| Affine {
            o: [cx, cy],
            x: [k, 0.0],
            y: [0.0, k],
        };
        Face {
            frame: to(40.0),
            oval: to(50.0),
        }
    }

    /// Black and white columns two pixels wide: any detail left shows.
    fn stripes() -> (Vec<u8>, Vec<u8>) {
        (
            (0..W * H)
                .map(|i| if i & 2 == 0 { 16 } else { 235 })
                .collect(),
            vec![128; W * H / 2],
        )
    }

    #[test]
    fn a_sprite_lands_where_the_face_is_and_nowhere_else() {
        // An opaque white picture with an empty border.
        let n = 64usize;
        let inside = |i: usize| (8..56).contains(&(i % n)) && (8..56).contains(&(i / n));
        let bgra: Vec<u8> = (0..n * n)
            .flat_map(|i| [if inside(i) { 255u8 } else { 0 }; 4])
            .collect();
        let sprite = Sprite::new(64, 64, &bgra).unwrap();
        let (mut y, mut uv) = (vec![16u8; W * H], vec![90u8; W * H / 2]);
        sprite.draw(&face(160.0, 120.0).frame, &mut y, &mut uv, W, W, H);
        assert_eq!(y[120 * W + 160], 235);
        assert!(uv[60 * W + 160].abs_diff(128) <= 1);
        assert_eq!(
            (y[120 * W + 160 - 85], uv[60 * W + 160 - 86]),
            (16, 90),
            "outside its width"
        );
        // Half outside the picture, or edge on: no panic.
        sprite.draw(&face(-20.0, 235.0).frame, &mut y, &mut uv, W, W, H);
        sprite.draw(&Affine::default(), &mut y, &mut uv, W, W, H);
        assert!(Sprite::new(64, 32, &bgra).is_none());
    }

    #[test]
    fn a_hidden_face_shows_no_detail_and_stays_hidden_when_lost() {
        for mosaic in [false, true] {
            let mut cover = Cover::default();
            for (now, faces) in [(0.0, vec![face(160.0, 120.0)]), (1000.0, vec![])] {
                let (mut y, mut uv) = stripes();
                cover.draw(&faces, mosaic, now, &mut y, &mut uv, W, W, H);
                let row = &y[120 * W + 125..120 * W + 195];
                let (lo, hi) = (row.iter().min().unwrap(), row.iter().max().unwrap());
                assert!(hi - lo < 60, "{lo}..{hi} at {now}");
                assert_eq!(y[120 * W + 20], 16, "outside: untouched");
            }
            let (mut y, mut uv) = stripes();
            cover.draw(&[], mosaic, 1600.0, &mut y, &mut uv, W, W, H);
            assert_eq!((y, uv), stripes(), "forgotten after a while");
        }
    }

    #[test]
    fn a_moving_face_leaves_no_ghosts() {
        let mut cover = Cover::default();
        let (mut y, mut uv) = stripes();
        for i in 0..10 {
            cover.draw(
                &[face(60.0 + 20.0 * i as f32, 120.0)],
                true,
                33.0 * i as f64,
                &mut y,
                &mut uv,
                W,
                W,
                H,
            );
        }
        assert_eq!(cover.held.len(), 1);
    }
}
