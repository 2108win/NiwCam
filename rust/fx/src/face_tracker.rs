//! Where each face is, how it is turned and how big, on every frame: what a face mask is hung on
//! (ADR-013). YuNet (MIT, the model file of [`crate::yunet_detector`]) looks at the whole picture,
//! in colour, through a [`Runner`] of its own; its five points (eyes, nose, corners of the mouth)
//! give the place, the tilt and the size. No thread and no model until the first frame.
//!
//! The whole picture every time, not a crop around the last place: a crop cut from the last answer
//! shrinks on itself after a few frames.

use crate::matte_segmenter::sample_rgb;
use crate::winml::{Job, Outputs, Runner};
use crate::yunet_detector::model_size;

type P = [f32; 2];

/// A map from face units to picture pixels: `o + u * x + v * y`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Affine {
    pub o: P,
    pub x: P,
    pub y: P,
}

/// One face in the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// Origin between the eyes; one unit is half the face's width, u to the picture's right and v
    /// down along the nose.
    pub frame: Affine,
    /// The unit circle covers the whole face, forehead to chin.
    pub oval: Affine,
}

/// The eyes (left and right in the picture), the nose, the corners of the mouth.
type Points = [P; 5];

const MAX_FACES: usize = 6;
/// A new face needs this score, a followed one less.
const START_SCORE: f32 = 0.6;
const KEEP_SCORE: f32 = 0.35;
/// A face that is not found stays this long: one missed look does not blink.
const HOLD_MS: f64 = 250.0;
/// Shorter than a covered face is held ([`crate::face_mask::Cover`]).
const BLIND_MS: f64 = 1000.0;

fn lerp(a: P, b: P, t: f32) -> P {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn minus(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn times(a: P, k: f32) -> P {
    [a[0] * k, a[1] * k]
}

fn length(a: P) -> f32 {
    a[0].hypot(a[1])
}

/// The size of a face, about half its width whichever way it is turned.
fn unit(p: &Points) -> f32 {
    length(minus(p[1], p[0]))
        .max(length(minus(lerp(p[3], p[4], 0.5), lerp(p[0], p[1], 0.5))))
        .max(1.0)
}

/// How far apart two sets of points are, on average.
fn apart(a: &Points, b: &Points) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| length(minus(*a, *b)))
        .sum::<f32>()
        / a.len() as f32
}

impl Affine {
    pub fn at(&self, u: f32, v: f32) -> P {
        [
            self.o[0] + u * self.x[0] + v * self.y[0],
            self.o[1] + u * self.x[1] + v * self.y[1],
        ]
    }

    /// The way back, picture -> units; `None` for a face seen edge on.
    pub fn inverse(&self) -> Option<Affine> {
        let det = self.x[0] * self.y[1] - self.x[1] * self.y[0];
        if !det.is_finite() || det.abs() < 1.0 {
            return None;
        }
        let x = [self.y[1] / det, -self.x[1] / det];
        let y = [-self.y[0] / det, self.x[0] / det];
        let o = Affine { o: [0.0; 2], x, y }.at(-self.o[0], -self.o[1]);
        Some(Affine { o, x, y })
    }
}

impl Face {
    fn of(p: &Points) -> Face {
        let eyes = lerp(p[0], p[1], 0.5);
        // On an average face half the width is 1.12 times the distance between the eyes, and the
        // mouth is 1.16 times that distance below them.
        let x = times(minus(p[1], p[0]), 1.12);
        let y = times(minus(lerp(p[3], p[4], 0.5), eyes), 1.12 / 1.16);
        let frame = Affine { o: eyes, x, y };
        // The oval stays wide on a face turned away and long on one bent down.
        let down = times(y, 1.0 / length(y).max(1.0));
        let (wide, long) = (
            length(x).max(0.85 * length(y)),
            length(y).max(0.85 * length(x)),
        );
        Face {
            frame,
            oval: Affine {
                o: frame.at(0.0, 0.35),
                x: times([down[1], -down[0]], 1.2 * wide),
                y: times(down, 1.45 * long),
            },
        }
    }

    /// Both are the same face.
    pub(crate) fn same(&self, other: &Face) -> bool {
        length(minus(self.oval.o, other.oval.o))
            < length(self.oval.x).max(length(other.oval.x)) * 0.7
    }
}

struct Track {
    points: Points,
    seen_ms: f64,
}

pub struct FaceTracker {
    model: Runner,
    asked_ms: f64,
    /// The size the model was given.
    asked: (u32, u32),
    tracks: Vec<Track>,
    size: (u32, u32),
    /// When the model last said where the faces are, in this source.
    answered_ms: f64,
}

impl FaceTracker {
    /// `model`: the path of `face_detection_yunet_*.onnx`.
    pub fn new(model: &str) -> FaceTracker {
        FaceTracker {
            model: Runner::new(model),
            asked_ms: -1e9,
            asked: (0, 0),
            tracks: Vec::new(),
            size: (0, 0),
            answered_ms: f64::NEG_INFINITY,
        }
    }

    /// Another source: these are other faces.
    pub fn reset(&mut self) {
        self.asked = (0, 0); // an answer under way is dropped
        self.tracks.clear();
        self.answered_ms = f64::NEG_INFINITY;
    }

    /// Follows the faces into this NV12 frame. Waits up to `budget_ms` when the model is known to
    /// answer within it, so the mask does not trail a moving face.
    #[expect(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        y: &[u8],
        uv: &[u8],
        pitch: usize,
        w: u32,
        h: u32,
        now_ms: f64,
        budget_ms: f64,
    ) {
        if w < 32
            || h < 32
            || y.len() < (h as usize - 1) * pitch + w as usize
            || uv.len() < (h as usize / 2 - 1) * pitch + w as usize
        {
            return;
        }
        if self.size != (w, h) {
            self.size = (w, h);
            self.reset();
        }
        self.take(now_ms);
        // At most a third of the time: a slow machine keeps breathing.
        let ms = self.model.infer_ms();
        if self.model.ready() && now_ms - self.asked_ms >= 3.0 * ms {
            self.asked_ms = now_ms;
            let (tw, th) = model_size(w, h);
            self.asked = (tw, th);
            // The model takes BGR, 0..255.
            let rgb = sample_rgb(y, uv, pitch, w, h, tw, th);
            let data = rgb
                .chunks_exact((tw * th) as usize)
                .rev()
                .flatten()
                .map(|v| v * 127.5 + 127.5)
                .collect();
            self.model.submit(vec![Job {
                shape: [1, 3, th as i64, tw as i64],
                data,
            }]);
            if ms > 0.0 && ms < budget_ms {
                self.model.wait(budget_ms);
                self.take(now_ms);
            }
        }
        self.tracks.retain(|t| now_ms - t.seen_ms < HOLD_MS);
    }

    pub fn faces(&self) -> Vec<Face> {
        self.tracks.iter().map(|t| Face::of(&t.points)).collect()
    }

    /// Nobody knows where the faces are: no answer yet for this source, or not for a while.
    pub fn blind(&self, now_ms: f64) -> bool {
        now_ms - self.answered_ms > BLIND_MS
    }

    /// 1 works or not tried yet; 0 Windows ML or the model is missing; -1 it kept failing.
    pub fn state(&self) -> i32 {
        self.model.state()
    }

    /// The model is not looking at anything now.
    pub fn done(&self) -> bool {
        self.model.ready() || self.model.state() != 1
    }

    pub fn infer_ms(&self) -> f64 {
        self.model.infer_ms()
    }

    fn take(&mut self, now_ms: f64) {
        let Some(out) = self.model.take().and_then(|mut r| r.pop()) else {
            return;
        };
        let (tw, th) = self.asked;
        if tw == 0 {
            return;
        }
        self.answered_ms = now_ms;
        let scale = [
            self.size.0 as f32 / tw as f32,
            self.size.1 as f32 / th as f32,
        ];
        for (score, p) in found(&out, tw as usize, th as usize) {
            let points = p.map(|[x, y]| [x * scale[0], y * scale[1]]);
            let near = self
                .tracks
                .iter_mut()
                .find(|t| apart(&t.points, &points) < unit(&t.points).max(unit(&points)));
            match near {
                Some(t) => {
                    follow(&mut t.points, &points, now_ms - t.seen_ms);
                    t.seen_ms = now_ms;
                }
                None if score >= START_SCORE => self.tracks.push(Track {
                    points,
                    seen_ms: now_ms,
                }),
                None => {}
            }
        }
    }
}

/// The faces of the model's answer, best first, in its own pixels. A face's points are the mean of
/// every cell that sees it, by score: much steadier than the best cell's alone.
fn found(out: &Outputs, w: usize, h: usize) -> Vec<(f32, Points)> {
    // Its outputs: cls, obj, bbox and kps, each for the strides 8, 16 and 32.
    let mut cells: Vec<(f32, Points)> = Vec::new();
    for (i, stride) in [8usize, 16, 32].into_iter().enumerate() {
        let (cols, n) = (w / stride, (w / stride) * (h / stride));
        let (Some(cls), Some(obj), Some(kps)) = (out.get(i), out.get(3 + i), out.get(9 + i)) else {
            return Vec::new();
        };
        if cls.len() != n || obj.len() != n || kps.len() != n * 10 {
            return Vec::new();
        }
        for c in 0..n {
            let score = (cls[c].clamp(0.0, 1.0) * obj[c].clamp(0.0, 1.0)).sqrt();
            let k = &kps[c * 10..][..10];
            if score > KEEP_SCORE && k.iter().all(|v| v.is_finite()) {
                let at = |v: f32, cell: usize| (v + cell as f32) * stride as f32;
                cells.push((
                    score,
                    std::array::from_fn(|p| [at(k[2 * p], c % cols), at(k[2 * p + 1], c / cols)]),
                ));
            }
        }
    }
    cells.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut faces = Vec::new();
    while let Some(&(score, best)) = cells.first() {
        let size = unit(&best);
        let (mut sum, mut total) = (Points::default(), 0.0);
        cells.retain(|(score, p)| {
            let away = apart(p, &best);
            if away < size * 0.35 {
                let weight = score.powi(4);
                total += weight;
                for (s, p) in sum.iter_mut().zip(p) {
                    *s = [s[0] + weight * p[0], s[1] + weight * p[1]];
                }
            }
            away > size
        });
        faces.push((score, sum.map(|p| times(p, 1.0 / total))));
        if faces.len() == MAX_FACES {
            break;
        }
    }
    faces
}

/// Moves the points towards the new ones: a face at rest is held still, a moving one is followed
/// at once (one step for all points, so the face keeps its shape).
fn follow(points: &mut Points, new: &Points, dt_ms: f64) {
    let dt = (dt_ms as f32 / 1000.0).clamp(0.001, 0.5);
    let speed = apart(points, new) / unit(new) / dt; // face half-widths a second
    let cutoff = 1.0 + 7.0 * speed; // Hz
    let step = 1.0 - (-std::f32::consts::TAU * cutoff * dt).exp();
    for (a, b) in points.iter_mut().zip(new) {
        *a = lerp(*a, *b, step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: Points = [
        [-60.0, 0.0],
        [60.0, 0.0],
        [0.0, 60.0],
        [-45.0, 140.0],
        [45.0, 140.0],
    ];

    fn moved(p: &Points, dx: f32, dy: f32) -> Points {
        p.map(|p| [p[0] + dx, p[1] + dy])
    }

    #[test]
    fn a_tilted_face_gives_a_tilted_frame_that_maps_back() {
        let (s, c) = 0.5f32.sin_cos();
        let p = FACE.map(|[x, y]| [500.0 + c * x - s * y, 300.0 + s * x + c * y]);
        let f = Face::of(&p).frame;
        assert!((f.x[1].atan2(f.x[0]) - 0.5).abs() < 1e-3);
        assert!(
            (length(f.x) - length(f.y)).abs() < 5.0,
            "square on an average face"
        );
        let q = f.at(0.3, -0.8);
        let back = f.inverse().unwrap().at(q[0], q[1]);
        assert!((back[0] - 0.3).abs() < 1e-3 && (back[1] + 0.8).abs() < 1e-3);
    }

    #[test]
    fn a_face_turned_away_keeps_a_wide_oval_and_a_narrow_frame() {
        let mut p = FACE;
        (p[0][0], p[1][0]) = (-15.0, 15.0); // the eyes close together, as seen from the side
        let f = Face::of(&p);
        assert!(length(f.frame.x) < 40.0);
        assert!(length(f.oval.x) > 100.0, "{:?}", f.oval);
    }

    #[test]
    fn a_still_face_is_held_and_a_moving_one_followed() {
        let mut p = FACE;
        follow(&mut p, &moved(&FACE, 1.0, 0.0), 33.0); // a pixel of noise
        assert!(p[0][0] < -59.4, "{}", p[0][0]);
        let mut p = FACE;
        follow(&mut p, &moved(&FACE, 60.0, 0.0), 33.0); // a quick turn
        assert!(p[0][0] > -2.0, "{}", p[0][0]);
    }

    #[test]
    fn two_faces_are_found_once_each_from_many_cells() {
        // 128 x 64: 16 x 8 cells of 8, 8 x 4 of 16, 4 x 2 of 32. Three cells see a face at x 32,
        // one sees another at 96.
        let sizes = [128usize, 32, 8];
        let zero = |k: usize| sizes.map(|n| vec![0f32; n * k]);
        let (mut cls, obj, bbox, mut kps) =
            (zero(1), sizes.map(|n| vec![1f32; n]), zero(4), zero(10));
        let mut see = |col: usize, row: usize, x: f32, dy: f32, score: f32| {
            let c = row * 16 + col;
            cls[0][c] = score;
            for (p, [dx, d]) in [
                [-5.0, 0.0],
                [5.0, 0.0],
                [0.0, 5.0],
                [-4.0, 11.0],
                [4.0, 11.0f32],
            ]
            .iter()
            .enumerate()
            {
                kps[0][c * 10 + 2 * p] = (x + dx) / 8.0 - col as f32;
                kps[0][c * 10 + 2 * p + 1] = (24.0 + d + dy) / 8.0 - row as f32;
            }
        };
        see(4, 3, 32.0, 0.0, 0.81);
        see(3, 3, 32.0, 1.0, 0.81);
        see(4, 4, 32.0, -1.0, 0.81);
        see(12, 3, 96.0, 0.0, 0.64);
        let out: Outputs = [cls, obj, bbox, kps].into_iter().flatten().collect();
        let f = found(&out, 128, 64);
        assert_eq!(f.len(), 2);
        assert!(
            (f[0].1[0][0] - 27.0).abs() < 0.01 && (f[0].1[0][1] - 24.0).abs() < 0.01,
            "{f:?}"
        );
        assert!((f[1].1[1][0] - 101.0).abs() < 0.01 && (f[1].0 - 0.8).abs() < 0.01);
        assert!(
            found(&vec![vec![0.0; 3]; 12], 128, 64).is_empty(),
            "another model: no faces"
        );
    }
}
