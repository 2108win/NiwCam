//! "Nền" in high quality, the matting model (ADR-008, ADR-013): PP-MattingV2 (PaddleSeg, Apache-2.0,
//! `ppmattingv2_human.onnx`) through Windows ML on its own thread. It gives a soft alpha (hair, a
//! hand in motion blur) and is looked at in the picture's own shape (640 x 352 for 16:9, 352 x 640
//! for a phone held upright). On 100 real portraits with a true matte its error is less than half of
//! MODNet's, which it replaces, and a quarter of PP-HumanSeg's; about 7 ms a run on the GPU.
//!
//! No thread and no model until the first frame is offered. The caller may [`wait`](MatteSegmenter::wait)
//! a little for the mask of the very frame it offered, so the edge does not trail a moving person.

use crate::winml::{Job, Runner};

/// Pixels the model looks at: 640 x 352 for 16:9, or 448 x 256 on a slow machine.
const TARGET_PIXELS: f64 = 225_280.0;
const TARGET_PIXELS_SLOW: f64 = 114_688.0;
/// A run that takes longer than this gets the small size from then on.
const SLOW_MS: f64 = 22.0;
/// Still slower than this at the small size (a weak PC without a graphics card): under seven masks
/// a second trail behind the person, and the classic segmenter is the better picture.
const TOO_SLOW_MS: f64 = 50.0;
/// Runs at the small size before that is believed.
const TOO_SLOW_RUNS: u32 = 20;
/// At most 30 a second, and never more than a third of the time: a slow GPU keeps breathing.
const INTERVAL_MS: f64 = 30.0;

/// The model's input size for a w x h picture: sides multiples of 32, at least 256 (its largest
/// pooling window is 8 cells of 32), about `target` pixels, the picture's shape.
pub fn input_size(w: u32, h: u32, target: f64) -> (u32, u32) {
    let aspect = w.max(1) as f64 / h.max(1) as f64;
    let side = |v: f64| ((v / 32.0).round() as u32).max(8) * 32;
    let th = side((target / aspect).sqrt());
    (side(th as f64 * aspect), th)
}

pub struct MatteSegmenter {
    runner: Runner,
    slow: bool,
    /// Masks so far, from zero again at the small size.
    runs: u32,
    reset: bool,
    last_offer_ms: f64,
    job_size: (u32, u32),
    smooth: Vec<f32>,
}

impl MatteSegmenter {
    pub fn new(model: &str) -> MatteSegmenter {
        MatteSegmenter {
            runner: Runner::new(model),
            slow: false,
            runs: 0,
            reset: false,
            last_offer_ms: -1e9,
            job_size: (0, 0),
            smooth: Vec::new(),
        }
    }

    /// Capture thread: the last job is done and it is time for another.
    pub fn due(&self, now_ms: f64) -> bool {
        self.runner.ready()
            && now_ms - self.last_offer_ms >= INTERVAL_MS.max(self.runner.infer_ms() * 3.0)
    }

    /// No job is with the model.
    pub fn done(&self) -> bool {
        self.runner.ready()
    }

    /// Starts over (another source: the old mask is someone else).
    pub fn reset(&mut self) {
        self.reset = true;
    }

    /// Hands the worker an RGB sample of this NV12 picture (planes y / uv, `pitch` bytes a row).
    pub fn offer(&mut self, y: &[u8], uv: &[u8], pitch: usize, w: u32, h: u32, now_ms: f64) {
        if w < 32
            || h < 32
            || y.len() < (h as usize - 1) * pitch + w as usize
            || uv.len() < (h as usize / 2 - 1) * pitch + w as usize
        {
            return;
        }
        if !self.slow && self.runs > 5 && self.runner.infer_ms() > SLOW_MS {
            self.slow = true;
            self.runs = 0;
        }
        let target = if self.slow {
            TARGET_PIXELS_SLOW
        } else {
            TARGET_PIXELS
        };
        let (tw, th) = input_size(w, h, target);
        self.job_size = (tw, th);
        self.last_offer_ms = now_ms;
        self.runner.submit(vec![Job {
            shape: [1, 3, th as i64, tw as i64],
            data: sample_rgb(y, uv, pitch, w, h, tw, th),
        }]);
    }

    /// Waits for the mask of the frame just offered, when it is known to come within `budget_ms`.
    pub fn wait(&self, budget_ms: f64) {
        let ms = self.runner.infer_ms();
        if ms > 0.0 && ms < budget_ms {
            self.runner.wait(budget_ms);
        }
    }

    /// The newest soft alpha (0..255, smoothed over time) when it changed since the last call, with
    /// its size.
    pub fn take_mask(&mut self, mask: &mut Vec<u8>) -> Option<(u32, u32)> {
        let mut out = self.runner.take()?.pop()?.into_iter().next()?;
        let (tw, th) = self.job_size;
        if out.len() < tw as usize * th as usize {
            return None;
        }
        self.runs = self.runs.saturating_add(1);
        out.truncate(tw as usize * th as usize);
        drop_scraps(&mut out, tw as usize, th as usize);
        crate::background_hq::smooth_probability(
            &mut self.smooth,
            &out,
            std::mem::take(&mut self.reset),
        );
        mask.clear();
        mask.extend(
            self.smooth
                .iter()
                .map(|&p| (p.clamp(0.0, 1.0) * 255.0 + 0.5) as u8),
        );
        Some((tw, th))
    }

    /// 1 works or not tried yet; 0 Windows ML or the model is missing; -1 it failed and gave up.
    pub fn state(&self) -> i32 {
        self.runner.state()
    }

    /// This PC cannot keep up even at the small size: use the classic segmenter.
    pub fn too_slow(&self) -> bool {
        self.slow && self.runs > TOO_SLOW_RUNS && self.runner.infer_ms() > TOO_SLOW_MS
    }

    pub fn infer_ms(&self) -> f64 {
        self.runner.infer_ms()
    }
}

/// Clears the small islands of a matte (the rim of a cup, a hand-shaped shadow): anything not
/// joined to a shape with at least a 40th of the largest one's alpha. A raised hand has more.
fn drop_scraps(alpha: &mut [f32], w: usize, h: usize) {
    const CELL: usize = 4;
    let (cw, ch) = (w / CELL, h / CELL);
    let most: Vec<f32> = (0..cw * ch)
        .map(|i| {
            let (x, y) = (i % cw * CELL, i / cw * CELL);
            (y..y + CELL)
                .flat_map(|r| &alpha[r * w + x..][..CELL])
                .fold(0.0, |m, &a| a.max(m))
        })
        .collect();
    // 0 empty, 1 not visited, else the island's number.
    let mut shape: Vec<u16> = most.iter().map(|&a| (a > 0.02) as u16).collect();
    let (mut areas, mut todo) = (vec![0f32; 2], Vec::new());
    for i in 0..shape.len() {
        if shape[i] != 1 || areas.len() > u16::MAX as usize {
            continue;
        }
        let id = areas.len() as u16;
        areas.push(0.0);
        shape[i] = id;
        todo.push(i);
        while let Some(c) = todo.pop() {
            areas[id as usize] += most[c];
            let (x, y) = (c % cw, c / cw);
            for ny in y.saturating_sub(1)..(y + 2).min(ch) {
                for nx in x.saturating_sub(1)..(x + 2).min(cw) {
                    let near = &mut shape[ny * cw + nx];
                    if *near == 1 {
                        *near = id;
                        todo.push(ny * cw + nx);
                    }
                }
            }
        }
    }
    let keep = areas.iter().fold(0.0, |m, &a| a.max(m)) / 40.0;
    for (i, &s) in shape.iter().enumerate() {
        if s > 1 && areas[s as usize] < keep {
            for r in 0..CELL {
                alpha[(i / cw * CELL + r) * w + i % cw * CELL..][..CELL].fill(0.0);
            }
        }
    }
}

/// The model's input: RGB, (value - 127.5) / 127.5, planar (NCHW), each cell the mean of 2 x 2
/// samples of the picture (BT.601 limited range like the rest of the pipeline).
#[doc(hidden)]
pub fn sample_rgb(y: &[u8], uv: &[u8], pitch: usize, w: u32, h: u32, tw: u32, th: u32) -> Vec<f32> {
    let (twu, thu) = (tw as usize, th as usize);
    let (wu, hu) = (w as usize, h as usize);
    let mut job = vec![0f32; 3 * twu * thu];
    let (r, rest) = job.split_at_mut(twu * thu);
    let (g, b) = rest.split_at_mut(twu * thu);
    // The two columns (or rows) of cell k: its first and its last.
    let pair = |k: usize, n: usize, of: usize| {
        let a = k * of / n;
        (a, (((k + 1) * of / n).max(a + 1) - 1).min(of - 1))
    };
    let cols: Vec<(usize, usize)> = (0..twu).map(|i| pair(i, twu, wu)).collect();
    for j in 0..thu {
        let (y0, y1) = pair(j, thu, hu);
        let (ly0, ly1) = (&y[y0 * pitch..], &y[y1 * pitch..]);
        let lc = [&uv[(y0 / 2) * pitch..], &uv[(y1 / 2) * pitch..]];
        for (i, &(x0, x1)) in cols.iter().enumerate() {
            let luma = ly0[x0] as i32 + ly0[x1] as i32 + ly1[x0] as i32 + ly1[x1] as i32;
            let (c0, c1) = (x0 & !1, x1 & !1);
            let sum = |o: usize| {
                lc[0][c0 + o] as i32
                    + lc[0][c1 + o] as i32
                    + lc[1][c0 + o] as i32
                    + lc[1][c1 + o] as i32
            };
            let yy = 1.164 * (luma as f32 * 0.25 - 16.0);
            let u = sum(0) as f32 * 0.25 - 128.0;
            let v = sum(1) as f32 * 0.25 - 128.0;
            let at = j * twu + i;
            let norm = |c: f32| (c.clamp(0.0, 255.0) - 127.5) / 127.5;
            r[at] = norm(yy + 1.596 * v);
            g[at] = norm(yy - 0.392 * u - 0.813 * v);
            b[at] = norm(yy + 2.017 * u);
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_sizes_follow_the_picture() {
        assert_eq!(input_size(1920, 1080, TARGET_PIXELS), (640, 352));
        assert_eq!(input_size(1080, 1920, TARGET_PIXELS), (352, 640));
        assert_eq!(input_size(1920, 1080, TARGET_PIXELS_SLOW), (448, 256));
        // Never below the model's largest pooling window, whatever the shape.
        for (w, h) in [
            (64, 64),
            (3440, 1440),
            (1440, 1080),
            (400, 2000),
            (5120, 1440),
        ] {
            for t in [TARGET_PIXELS, TARGET_PIXELS_SLOW] {
                let (tw, th) = input_size(w, h, t);
                assert!(
                    tw % 32 == 0 && th % 32 == 0 && tw >= 256 && th >= 256,
                    "{tw}x{th}"
                );
            }
        }
    }

    #[test]
    fn scraps_go_and_a_hand_stays() {
        let (w, h) = (640usize, 352usize);
        let mut a = vec![0f32; w * h];
        let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize| {
            (y0..y1).for_each(|y| a[y * w + x0..y * w + x1].fill(0.9));
        };
        fill(200, 100, 440, 352); // the person
        fill(520, 60, 580, 130); // a hand, apart
        fill(40, 300, 70, 310); // a scrap
        drop_scraps(&mut a, w, h);
        let at = |x: usize, y: usize| a[y * w + x];
        assert_eq!((at(300, 200), at(550, 100), at(50, 305)), (0.9, 0.9, 0.0));
    }

    #[test]
    fn sampling_is_normalised_and_planar() {
        let (w, h) = (64usize, 64usize);
        let y = vec![235u8; w * h]; // white
        let uv = vec![128u8; w * h / 2];
        let job = sample_rgb(&y, &uv, w, w as u32, h as u32, 32, 32);
        assert_eq!(job.len(), 3 * 32 * 32);
        assert!(job.iter().all(|&v| (v - 1.0).abs() < 0.02), "white is +1");
        let black = sample_rgb(&vec![16u8; w * h], &uv, w, w as u32, h as u32, 32, 32);
        assert!(black.iter().all(|&v| (v + 1.0).abs() < 0.02));
    }
}
