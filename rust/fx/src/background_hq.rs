//! "Nền" in high quality (ADR-008): the same person mask, but treated so the edge follows the real
//! picture and does not flicker, and the blurred background does not carry the person's colours.
//!
//! What is new against `segmenter::blend_background` (all of it needs no new model weights):
//! - the model's person probability is kept soft (no early hardening) and smoothed over time by how
//!   sure the new look is ([`smooth_probability`]), instead of a fixed half-and-half average;
//! - the 192 x 192 probability is refined at a quarter of the picture size with a guided filter
//!   (He et al.) that uses the picture's own luma, so the alpha edge snaps to the real edge and keeps
//!   a soft ramp (hair, shoulders) ([`refine_alpha`]);
//! - the background blur is a normalised convolution: only background pixels contribute, so there is
//!   no halo of skin and shirt colour around the person (Meet's published recipe: blur at low
//!   resolution, weighted by the mask);
//! - replacement takes the old background out of the soft edge before the new one goes in
//!   ([`recompose`]), so no light rim follows the hair.
//!
//! Pure functions on slices (no Windows), so `tests/` and `examples/matte_bench.rs` can measure them.

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The knobs of the high-quality chain (the defaults are the tuned ones; `matte_bench` sweeps them).
#[derive(Clone, Copy, Debug)]
pub struct HqParams {
    /// Smoothing: the weight of a new look that changed little and is unsure.
    pub base_weight: f32,
    /// Guided filter radius = alpha height / this.
    pub radius_div: f32,
    /// Guided filter edge strength (smaller follows the picture's edges more).
    pub eps: f32,
    /// The ramp that turns the filtered value into alpha: below `lo` background, above `hi` person.
    pub lo: f32,
    pub hi: f32,
}

impl Default for HqParams {
    fn default() -> Self {
        Self {
            base_weight: 0.5,
            radius_div: 60.0,
            eps: 6e-5,
            lo: 0.35,
            hi: 0.65,
        }
    }
}

/// Blends the model's new probability (`cur`, 0..1, K x K) into the running one (`prev`). A small,
/// uncertain change (noise, a value near 0.5) moves the result a little; a big change to a sure
/// value (the person moved) takes over at once: no flicker in the still parts, no trail on the
/// moving ones. `reset`: start from `cur`.
pub fn smooth_probability(prev: &mut Vec<f32>, cur: &[f32], reset: bool) {
    smooth_probability_with(prev, cur, reset, &HqParams::default());
}

/// [`smooth_probability`] with explicit knobs.
pub fn smooth_probability_with(prev: &mut Vec<f32>, cur: &[f32], reset: bool, k: &HqParams) {
    if reset || prev.len() != cur.len() {
        prev.clear();
        prev.extend_from_slice(cur);
        return;
    }
    for (p, &c) in prev.iter_mut().zip(cur) {
        let change = (c - *p).abs();
        let sure = (2.0 * c - 1.0).abs();
        let w = k.base_weight
            + (1.0 - k.base_weight) * smoothstep(0.12, 0.5, change) * (0.4 + 0.6 * sure);
        *p += (c - *p) * w;
    }
}

/// Box mean of radius `r` over a w x h plane, edges clamped (two running-sum passes).
pub fn box_mean(src: &[f32], dst: &mut [f32], tmp: &mut [f32], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as f32;
    let (wi, hi, ri) = (w as isize, h as isize, r as isize);
    for y in 0..h {
        let s = &src[y * w..(y + 1) * w];
        let t = &mut tmp[y * w..(y + 1) * w];
        let mut sum = 0.0f32;
        for x in -ri..=ri {
            sum += s[x.clamp(0, wi - 1) as usize];
        }
        for (x, o) in t.iter_mut().enumerate() {
            *o = sum / n;
            let x = x as isize;
            sum += s[(x + ri + 1).min(wi - 1) as usize] - s[(x - ri).max(0) as usize];
        }
    }
    for x in 0..w {
        let mut sum = 0.0f32;
        for y in -ri..=ri {
            sum += tmp[y.clamp(0, hi - 1) as usize * w + x];
        }
        for y in 0..h {
            dst[y * w + x] = sum / n;
            let yi = y as isize;
            sum += tmp[(yi + ri + 1).min(hi - 1) as usize * w + x]
                - tmp[(yi - ri).max(0) as usize * w + x];
        }
    }
}

/// Scratch buffers of [`refine_alpha`] and [`blend_background_hq`], kept between frames.
#[derive(Default)]
pub struct HqScratch {
    guide: Vec<f32>,
    p: Vec<f32>,
    mean_i: Vec<f32>,
    mean_p: Vec<f32>,
    corr_i: Vec<f32>,
    corr_ip: Vec<f32>,
    a: Vec<f32>,
    b: Vec<f32>,
    tmp: Vec<f32>,
    pub(crate) alpha: Vec<u8>,
    pub(crate) alpha_w: u32,
    pub(crate) alpha_h: u32,
    tiny: Tiny,
}

impl HqScratch {
    /// The refined alpha of the last [`refine_alpha`] / [`blend_background_hq`] (0..255).
    pub fn alpha(&self) -> &[u8] {
        &self.alpha
    }
    pub fn alpha_w(&self) -> u32 {
        self.alpha_w
    }
    pub fn alpha_h(&self) -> u32 {
        self.alpha_h
    }
}

/// The size the alpha is refined at: a quarter of the picture, at least 16 each way.
pub fn alpha_size(w: u32, h: u32) -> (u32, u32) {
    ((w / 4).max(16), (h / 4).max(16))
}

/// The luma of a picture box-averaged to lw x lh, as 0..1.
fn luma_small(y: &[u8], pitch: usize, w: u32, h: u32, lw: u32, lh: u32, out: &mut Vec<f32>) {
    out.resize(lw as usize * lh as usize, 0.0);
    for j in 0..lh {
        let y0 = (j * h / lh) as usize;
        let y1 = (((j + 1) * h / lh) as usize).max(y0 + 1);
        for i in 0..lw {
            let x0 = (i * w / lw) as usize;
            let x1 = (((i + 1) * w / lw) as usize).max(x0 + 1);
            let (mut sum, mut count) = (0u32, 0u32);
            let mut yy = y0;
            while yy < y1 {
                let row = &y[yy * pitch..];
                let mut xx = x0;
                while xx < x1 {
                    sum += row[xx] as u32;
                    count += 1;
                    xx += 2;
                }
                yy += 2;
            }
            out[j as usize * lw as usize + i as usize] = sum as f32 / count.max(1) as f32 / 255.0;
        }
    }
}

/// Bilinear pw x ph -> ow x oh, 0..1.
fn upsample_probability(prob: &[u8], pw: usize, ph: usize, ow: u32, oh: u32, out: &mut Vec<f32>) {
    out.resize(ow as usize * oh as usize, 0.0);
    let tap = |x: u32, o: u32, n: usize| {
        let pos = ((x as f32 + 0.5) * n as f32 / o as f32 - 0.5).max(0.0);
        let i0 = (pos as usize).min(n - 1);
        (i0, (i0 + 1).min(n - 1), pos - i0 as f32)
    };
    let xt: Vec<(usize, usize, f32)> = (0..ow).map(|i| tap(i, ow, pw)).collect();
    for j in 0..oh {
        let (j0, j1, fy) = tap(j, oh, ph);
        let r0 = &prob[j0 * pw..];
        let r1 = &prob[j1 * pw..];
        for (i, o) in out[j as usize * ow as usize..(j as usize + 1) * ow as usize]
            .iter_mut()
            .enumerate()
        {
            let (i0, i1, fx) = xt[i];
            let top = r0[i0] as f32 * (1.0 - fx) + r0[i1] as f32 * fx;
            let bot = r1[i0] as f32 * (1.0 - fx) + r1[i1] as f32 * fx;
            *o = (top * (1.0 - fy) + bot * fy) / 255.0;
        }
    }
}

/// Guided filter (He et al. 2010) of `p` with the gray guide `guide`, in place of `p`.
fn guided_filter(s: &mut HqScratch, w: usize, h: usize, r: usize, eps: f32) {
    let n = w * h;
    for v in [
        &mut s.mean_i,
        &mut s.mean_p,
        &mut s.corr_i,
        &mut s.corr_ip,
        &mut s.a,
        &mut s.b,
        &mut s.tmp,
    ] {
        v.resize(n, 0.0);
    }
    let HqScratch {
        guide,
        p,
        mean_i,
        mean_p,
        corr_i,
        corr_ip,
        a,
        b,
        tmp,
        ..
    } = s;
    box_mean(guide, mean_i, tmp, w, h, r);
    box_mean(p, mean_p, tmp, w, h, r);
    // corr_i = mean(I*I), corr_ip = mean(I*p): products into `a` / `b` first.
    for k in 0..n {
        a[k] = guide[k] * guide[k];
        b[k] = guide[k] * p[k];
    }
    box_mean(a, corr_i, tmp, w, h, r);
    box_mean(b, corr_ip, tmp, w, h, r);
    for k in 0..n {
        let var = (corr_i[k] - mean_i[k] * mean_i[k]).max(0.0);
        let cov = corr_ip[k] - mean_i[k] * mean_p[k];
        let ak = cov / (var + eps);
        a[k] = ak;
        b[k] = mean_p[k] - ak * mean_i[k];
    }
    box_mean(a, corr_i, tmp, w, h, r); // mean a
    box_mean(b, corr_ip, tmp, w, h, r); // mean b
    for k in 0..n {
        p[k] = (corr_i[k] * guide[k] + corr_ip[k]).clamp(0.0, 1.0);
    }
}

/// The soft person alpha at [`alpha_size`], refined against the picture's luma. `prob` is the
/// `pw` x `ph` probability (0..255). The result is in `s.alpha` (0..255) at `s.alpha_w` x `s.alpha_h`.
#[expect(clippy::too_many_arguments)]
pub fn refine_alpha(
    y: &[u8],
    pitch: usize,
    w: u32,
    h: u32,
    prob: &[u8],
    pw: usize,
    ph: usize,
    s: &mut HqScratch,
) {
    refine_alpha_with(y, pitch, w, h, prob, pw, ph, s, &HqParams::default());
}

/// [`refine_alpha`] with explicit knobs.
#[expect(clippy::too_many_arguments)]
pub fn refine_alpha_with(
    y: &[u8],
    pitch: usize,
    w: u32,
    h: u32,
    prob: &[u8],
    pw: usize,
    ph: usize,
    s: &mut HqScratch,
    k: &HqParams,
) {
    let (lw, lh) = alpha_size(w, h);
    luma_small(y, pitch, w, h, lw, lh, &mut s.guide);
    upsample_probability(prob, pw, ph, lw, lh, &mut s.p);
    let r = ((lh as f32 / k.radius_div).round() as usize).max(2);
    guided_filter(s, lw as usize, lh as usize, r, k.eps);
    s.alpha.resize(lw as usize * lh as usize, 0);
    for (o, &v) in s.alpha.iter_mut().zip(&s.p) {
        // A little contrast, keeping the soft ramp: below 0.08 is background, above 0.92 person.
        *o = (smoothstep(k.lo, k.hi, v) * 255.0 + 0.5) as u8;
    }
    s.alpha_w = lw;
    s.alpha_h = lh;
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Tap {
    i0: u32,
    i1: u32,
    w1: u32, // 0..256
}

fn make_tap(x: u32, out: u32, inn: u32) -> Tap {
    let pos = ((x as f64 + 0.5) * inn as f64 / out as f64 - 0.5).max(0.0);
    let i0 = (pos as u32).min(inn - 1);
    Tap {
        i0,
        i1: (i0 + 1).min(inn - 1),
        w1: ((pos - i0 as f64) * 256.0) as u32,
    }
}

fn bilinear(r0: &[u8], r1: &[u8], x: &Tap, wy: u32) -> u32 {
    let top = r0[x.i0 as usize] as u32 * (256 - x.w1) + r0[x.i1 as usize] as u32 * x.w1;
    let bottom = r1[x.i0 as usize] as u32 * (256 - x.w1) + r1[x.i1 as usize] as u32 * x.w1;
    (top * (256 - wy) + bottom * wy + (1 << 15)) >> 16
}

/// What goes behind the person.
#[derive(Clone, Copy, Debug)]
pub enum Backdrop<'a> {
    /// The background itself, blurred.
    Blur,
    /// The background in big square tiles.
    Mosaic,
    /// The background without its colours.
    Gray,
    /// An NV12 picture of the same size.
    Image(&'a [u8]),
}

/// Where the person is: `data` (0..255) is `w` x `h` over the whole picture.
#[derive(Clone, Copy)]
pub struct PersonMask<'a> {
    pub data: &'a [u8],
    pub w: usize,
    pub h: usize,
    /// A true soft matte, used as it is; else a rough probability, refined against the picture's
    /// luma first ([`refine_alpha`]). Refining a good matte makes it worse (edge error 38 -> 50 on
    /// the portraits of ADR-013).
    pub matte: bool,
}

/// The old background in small: luma tw x th, interleaved chroma cw x ch, made from background
/// pixels only.
#[derive(Default)]
pub(crate) struct Tiny {
    tw: usize,
    th: usize,
    cw: usize,
    ch: usize,
    pub(crate) luma: Vec<u8>,
    pub(crate) chroma: Vec<u8>,
    weights: Vec<f32>,
    plane: Vec<f32>,
    weight_blur: Vec<f32>,
    out: Vec<f32>,
    tmp: Vec<f32>,
}

/// Averages `step`-spaced samples of the source block behind each cell of a cw x ch plane.
fn shrink_plane(
    at: impl Fn(usize, usize) -> u8,
    (sw, sh): (usize, usize),
    (cw, ch): (usize, usize),
    out: &mut Vec<f32>,
) {
    out.clear();
    for j in 0..ch {
        let (y0, y1) = (j * sh / ch, ((j + 1) * sh / ch).max(j * sh / ch + 1));
        let ys = ((y1 - y0) / 6).max(1);
        for i in 0..cw {
            let (x0, x1) = (i * sw / cw, ((i + 1) * sw / cw).max(i * sw / cw + 1));
            let xs = ((x1 - x0) / 6).max(1);
            let (mut sum, mut count) = (0u32, 0u32);
            for yy in (y0..y1).step_by(ys) {
                for xx in (x0..x1).step_by(xs) {
                    sum += at(xx, yy) as u32;
                    count += 1;
                }
            }
            out.push(sum as f32 / count as f32);
        }
    }
}

impl Tiny {
    /// A normalised convolution, `blur(P * w) / blur(w)` with w = (1 - alpha)^2, so the person's
    /// colours do not leak into the background. `radius` 0: no blur, just the cells.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn make(
        &mut self,
        y: &[u8],
        uv: &[u8],
        pitch: usize,
        w: usize,
        h: usize,
        alpha: (&[u8], usize, usize),
        luma_size: (usize, usize),
        chroma_size: (usize, usize),
        radius: usize,
    ) {
        (self.tw, self.th) = luma_size;
        (self.cw, self.ch) = chroma_size;
        self.luma.resize(self.tw * self.th, 0);
        self.chroma.resize(2 * self.cw * self.ch, 0);
        self.set_weights(alpha, luma_size, radius);
        shrink_plane(
            |x, yy| y[yy * pitch + x],
            (w, h),
            luma_size,
            &mut self.plane,
        );
        self.smooth_plane(luma_size, radius);
        for (o, &v) in self.luma.iter_mut().zip(&self.out) {
            *o = (v + 0.5) as u8;
        }
        if chroma_size != luma_size {
            self.set_weights(alpha, chroma_size, radius);
        }
        for c in 0..2 {
            shrink_plane(
                |x, yy| uv[yy * pitch + 2 * x + c],
                (w / 2, h / 2),
                chroma_size,
                &mut self.plane,
            );
            self.smooth_plane(chroma_size, radius);
            for (o, &v) in self.chroma[c..].iter_mut().step_by(2).zip(&self.out) {
                *o = (v + 0.5) as u8;
            }
        }
    }

    fn set_weights(
        &mut self,
        (alpha, aw, ah): (&[u8], usize, usize),
        (w, h): (usize, usize),
        radius: usize,
    ) {
        self.weights.clear();
        for j in 0..h {
            let t = make_tap(j as u32, h as u32, ah as u32);
            let r0 = &alpha[t.i0 as usize * aw..];
            let r1 = &alpha[t.i1 as usize * aw..];
            for i in 0..w {
                let a = bilinear(r0, r1, &make_tap(i as u32, w as u32, aw as u32), t.w1);
                let b = 1.0 - a as f32 / 255.0;
                self.weights.push(b * b);
            }
        }
        self.weight_blur.clone_from(&self.weights);
        blur3(
            &mut self.weight_blur,
            &mut self.out,
            &mut self.tmp,
            (w, h),
            radius,
        );
    }

    /// `plane` -> `out`, weighted.
    fn smooth_plane(&mut self, size: (usize, usize), radius: usize) {
        let mut weighted: Vec<f32> = self
            .plane
            .iter()
            .zip(&self.weights)
            .map(|(p, w)| p * w)
            .collect();
        blur3(&mut weighted, &mut self.out, &mut self.tmp, size, radius);
        blur3(&mut self.plane, &mut self.out, &mut self.tmp, size, radius);
        self.out.clear();
        self.out.extend(
            weighted
                .iter()
                .zip(&self.weight_blur)
                .zip(&self.plane)
                // Where almost no background is near, the plain blur.
                .map(|((&n, &d), &plain)| if d > 0.01 { n / d } else { plain }),
        );
    }
}

/// Three box passes, about a Gaussian. `swap` and `tmp` are scratch.
fn blur3(
    v: &mut Vec<f32>,
    swap: &mut Vec<f32>,
    tmp: &mut Vec<f32>,
    (w, h): (usize, usize),
    radius: usize,
) {
    if radius == 0 {
        return;
    }
    swap.resize(w * h, 0.0);
    tmp.resize(w * h, 0.0);
    for _ in 0..3 {
        box_mean(v, swap, tmp, w, h, radius);
        std::mem::swap(v, swap);
    }
}

/// Everything a chunk of rows reads.
struct Rows<'a> {
    w: usize,
    h: usize,
    pitch: usize,
    alpha: (&'a [u8], usize, usize),
    /// Mask value -> alpha 0..256.
    curve: [u16; 256],
    backdrop: Backdrop<'a>,
    tiny: &'a Tiny,
    xa: Vec<Tap>, // half-width column -> mask columns
    xl: Vec<Tap>, // luma column -> tiny columns
    xc: Vec<Tap>, // chroma column -> tiny chroma columns
}

/// Rows a chunk covers: 64 of luma, 32 of chroma.
const CHUNK: usize = 32;

/// One row of a small plane between two of its rows, x256.
pub(crate) fn lerp_row(plane: &[u8], stride: usize, t: Tap, out: &mut Vec<u32>) {
    let r0 = &plane[t.i0 as usize * stride..][..stride];
    let r1 = &plane[t.i1 as usize * stride..][..stride];
    out.clear();
    out.extend(
        r0.iter()
            .zip(r1)
            .map(|(&a, &b)| a as u32 * (256 - t.w1) + b as u32 * t.w1),
    );
}

#[inline]
pub(crate) fn lerp_col(row: &[u32], t: &Tap, step: usize, c: usize) -> i32 {
    ((row[t.i0 as usize * step + c] * (256 - t.w1)
        + row[t.i1 as usize * step + c] * t.w1
        + (1 << 15))
        >> 16) as i32
}

/// A person pixel `c` over a new background `new`: the old background `old` that shone through the
/// soft edge is taken out first, so no light rim follows the hair. `a` 1..255 of 256.
#[inline]
fn recompose(c: u8, old: i32, new: u8, a: i32, hi: i32) -> u8 {
    let person = (c as i32 * 256 - (256 - a) * old).clamp(16 * a, hi * a);
    ((person + (256 - a) * new as i32 + 128) >> 8) as u8
}

impl Rows<'_> {
    /// The alpha of row `row` of `rows`, one value per two luma columns, with one more at each end.
    fn alpha_row(&self, row: usize, rows: usize, mrow: &mut Vec<u32>, out: &mut [u16]) {
        let (mask, aw, ah) = self.alpha;
        let hw = self.w / 2;
        lerp_row(mask, aw, make_tap(row as u32, rows as u32, ah as u32), mrow);
        for (o, x) in out[1..].iter_mut().zip(&self.xa) {
            *o = self.curve[lerp_col(mrow, x, 1, 0) as usize];
        }
        out[0] = out[1];
        out[hw + 1] = out[hw];
    }

    /// Luma rows in pairs with their chroma row. `y` / `uv` start at the chunk's first row.
    fn chunk(&self, chunk: usize, y: &mut [u8], uv: &mut [u8]) {
        let (hw, hh) = (self.w / 2, self.h / 2);
        let t = self.tiny;
        let (mut mrow, mut small) = (Vec::new(), Vec::new());
        let mut alpha = vec![0u16; hw + 2];
        for cy in chunk * CHUNK..hh.min((chunk + 1) * CHUNK) {
            let local = cy - chunk * CHUNK;
            if !matches!(self.backdrop, Backdrop::Gray) {
                for k in 0..2 {
                    let yy = 2 * cy + k;
                    let row = &mut y[(2 * local + k) * self.pitch..][..self.w];
                    self.alpha_row(yy, self.h, &mut mrow, &mut alpha);
                    lerp_row(&t.luma, t.tw, self.tiny_row(yy, self.h, t.th), &mut small);
                    let image = match self.backdrop {
                        Backdrop::Image(image) => Some(&image[yy * self.w..][..self.w]),
                        _ => None,
                    };
                    for i in 0..hw {
                        let (left, a, right) = (alpha[i], alpha[i + 1], alpha[i + 2]);
                        if left & a & right == 256 {
                            continue; // the person: untouched
                        }
                        // Between the two columns' values: no steps two pixels wide.
                        let pair = [(3 * a + left + 2) >> 2, (3 * a + right + 2) >> 2];
                        for (x, a) in (2 * i..).zip(pair) {
                            let a = a as i32;
                            row[x] = match image {
                                Some(image) if a == 0 => image[x],
                                Some(image) => {
                                    let old = lerp_col(&small, &self.xl[x], 1, 0);
                                    recompose(row[x], old, image[x], a, 235)
                                }
                                None => {
                                    let bg = lerp_col(&small, &self.xl[x], 1, 0);
                                    ((row[x] as i32 * a + bg * (256 - a)) >> 8) as u8
                                }
                            };
                        }
                    }
                }
            }
            self.alpha_row(cy, hh, &mut mrow, &mut alpha);
            let row = &mut uv[local * self.pitch..][..2 * hw];
            if !matches!(self.backdrop, Backdrop::Gray) {
                lerp_row(&t.chroma, 2 * t.cw, self.tiny_row(cy, hh, t.ch), &mut small);
            }
            for (i, &a) in alpha[1..=hw].iter().enumerate() {
                let a = a as i32;
                if a == 256 {
                    continue;
                }
                for c in 0..2 {
                    let p = &mut row[2 * i + c];
                    *p = match self.backdrop {
                        Backdrop::Gray => ((*p as i32 * a + 128 * (256 - a)) >> 8) as u8,
                        Backdrop::Image(image) => {
                            let new = image[self.w * self.h + cy * self.w + 2 * i + c];
                            if a == 0 {
                                new
                            } else {
                                recompose(*p, lerp_col(&small, &self.xc[i], 2, c), new, a, 240)
                            }
                        }
                        _ => {
                            let bg = lerp_col(&small, &self.xc[i], 2, c);
                            ((*p as i32 * a + bg * (256 - a)) >> 8) as u8
                        }
                    };
                }
            }
        }
    }

    fn tiny_row(&self, row: usize, rows: usize, n: usize) -> Tap {
        tiny_tap(row, rows, n, matches!(self.backdrop, Backdrop::Mosaic))
    }
}

/// Column (or row) of the small background behind column `x` of `of`: smooth, or one hard tile.
pub(crate) fn tiny_tap(x: usize, of: usize, n: usize, tile: bool) -> Tap {
    if tile {
        let i = (x * n / of) as u32;
        Tap {
            i0: i,
            i1: i,
            w1: 0,
        }
    } else {
        make_tap(x as u32, of as u32, n as u32)
    }
}

/// Puts `backdrop` behind the person of an NV12 picture (`strength` 0..100: how far the blur goes,
/// how big the tiles are). Same buffer contract as `segmenter::blend_background`; `parallel` spreads
/// the rows over several cores (less time, more CPU in all).
#[expect(clippy::too_many_arguments)]
pub fn blend_background_hq(
    y: &mut [u8],
    uv: &mut [u8],
    pitch: usize,
    w: u32,
    h: u32,
    mask: PersonMask,
    backdrop: Backdrop,
    strength: i32,
    parallel: bool,
    s: &mut HqScratch,
) {
    let (wu, hu) = (w as usize, h as usize);
    if w < 16
        || h < 16
        || mask.w == 0
        || mask.h == 0
        || mask.data.len() != mask.w * mask.h
        || pitch < wu
    {
        return;
    }
    let need_y = (hu - 1) * pitch + wu;
    let need_uv = (hu / 2 - 1) * pitch + (wu / 2) * 2;
    if y.len() < need_y
        || uv.len() < need_uv
        || matches!(backdrop, Backdrop::Image(i) if i.len() < wu * hu * 3 / 2)
    {
        return;
    }
    if !mask.matte {
        refine_alpha(y, pitch, w, h, mask.data, mask.w, mask.h, s);
    }
    let mut tiny = std::mem::take(&mut s.tiny);
    let alpha: (&[u8], usize, usize) = if mask.matte {
        (mask.data, mask.w, mask.h)
    } else {
        (&s.alpha, s.alpha_w as usize, s.alpha_h as usize)
    };

    let strength = strength.clamp(0, 100) as usize;
    let tile = matches!(backdrop, Backdrop::Mosaic);
    // Source pixels a cell of the small background covers, at 1080 lines, and its blur radius.
    let (block, radius) = match backdrop {
        Backdrop::Blur => (8.0 + strength as f64 * 0.32, 1 + strength / 50),
        Backdrop::Mosaic => (16.0 + strength as f64 * 0.64, 0),
        _ => (12.0, 2), // the old background behind the soft edge, about 70 px into the person
    };
    if !matches!(backdrop, Backdrop::Gray) {
        let block = (block * h.min(w) as f64 / 1080.0).max(2.0);
        let cells = |n: usize| ((n as f64 / block) as usize).max(4) & !1;
        let size = (cells(wu), cells(hu));
        let chroma = if tile { size } else { (size.0 / 2, size.1 / 2) };
        tiny.make(y, uv, pitch, wu, hu, alpha, size, chroma, radius);
    }

    // Almost nothing and almost everything are cut off: a matte is never quite 0 or 1.
    let mut curve = [0u16; 256];
    for (v, o) in curve.iter_mut().enumerate() {
        *o = (smoothstep(0.02, 0.98, v as f32 / 255.0) * 256.0 + 0.5) as u16;
    }
    let taps = |n: usize, small: usize| {
        (0..n)
            .map(|x| tiny_tap(x, n, small, tile))
            .collect::<Vec<_>>()
    };
    let gray = matches!(backdrop, Backdrop::Gray);
    let rows = Rows {
        w: wu,
        h: hu,
        pitch,
        alpha,
        curve,
        backdrop,
        tiny: &tiny,
        xa: (0..w / 2)
            .map(|x| make_tap(x, w / 2, alpha.1 as u32))
            .collect(),
        xl: if gray { Vec::new() } else { taps(wu, tiny.tw) },
        xc: if gray {
            Vec::new()
        } else {
            taps(wu / 2, tiny.cw)
        },
    };
    let work = y[..need_y]
        .chunks_mut(2 * CHUNK * pitch)
        .zip(uv[..need_uv].chunks_mut(CHUNK * pitch))
        .enumerate();
    if parallel {
        // Six at most: more threads only cost more.
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(6);
        let queue = std::sync::Mutex::new(work);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| loop {
                    let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let Some((i, (yc, uc))) = next else { break };
                    rows.chunk(i, yc, uc);
                });
            }
        });
    } else {
        work.for_each(|(i, (yc, uc))| rows.chunk(i, yc, uc));
    }
    s.tiny = tiny;
}
