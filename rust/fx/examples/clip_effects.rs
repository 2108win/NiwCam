//! Runs a real clip through the background and face-mask effects, the way the engine does, and times them.
//!
//!   ffmpeg -i in.mkv -pix_fmt nv12 -f rawvideo - | clip_effects <w> <h> <models dir> <background> [face mask]
//!     | ffmpeg -f rawvideo -pix_fmt nv12 -s <w>x<h> -r 30 -i - out.mp4
//!
//! background: off, blur, mosaic, gray, or a picture; face mask: blur, mosaic, or a mask PNG.
//! `NIWCAM_PARALLEL=1` blends on several cores. Times go to stderr.

use std::io::{Read, Write};
use std::time::Instant;

use niwcam_fx::background_hq::{blend_background_hq, Backdrop, HqScratch, PersonMask};
use niwcam_fx::face_mask::{Cover, Sprite};
use niwcam_fx::face_tracker::FaceTracker;
use niwcam_fx::matte_segmenter::MatteSegmenter;
use niwcam_fx::still_picture::{load_bgra, load_image_fill};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 5 {
        eprintln!("usage: clip_effects <w> <h> <models dir> <background> [face mask]");
        std::process::exit(2);
    }
    let (w, h): (u32, u32) = (a[1].parse().expect("width"), a[2].parse().expect("height"));
    // SAFETY: plain COM start-up of this thread (WIC needs it).
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .expect("COM")
    };
    let parallel = std::env::var_os("NIWCAM_PARALLEL").is_some();
    let mut image = Vec::new();
    let backdrop = match a[4].as_str() {
        "off" => None,
        "blur" => Some(Backdrop::Blur),
        "mosaic" => Some(Backdrop::Mosaic),
        "gray" => Some(Backdrop::Gray),
        path => {
            assert!(
                load_image_fill(path, w, h, &mut image),
                "cannot read {path}"
            );
            Some(Backdrop::Image(&image))
        }
    };
    let sprite = a
        .get(5)
        .filter(|m| *m != "blur" && *m != "mosaic")
        .map(|path| {
            let (w, h, px) = load_bgra(path).unwrap_or_else(|| panic!("cannot read {path}"));
            Sprite::new(w, h, &px).expect("a square mask")
        });
    let mut tracker = FaceTracker::new(&format!("{}/face_detection_yunet_2026may.onnx", a[3]));
    let (mut cover, mut mask_ms, mut with_face) = (Cover::default(), 0.0, 0);
    let mut matte = MatteSegmenter::new(&format!("{}/ppmattingv2_human.onnx", a[3]));
    let (mut mask, mut size, mut scratch) = (Vec::new(), (0, 0), HqScratch::default());
    let mut frame = vec![0u8; (w * h * 3 / 2) as usize];
    let split = (w * h) as usize;
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let (mut frames, mut looks) = (0u32, 0u32);
    let mut times: Vec<(f64, f64)> = Vec::new();
    while input.read_exact(&mut frame).is_ok() {
        let (y, uv) = frame.split_at_mut(split);
        if let Some(backdrop) = backdrop {
            let t = Instant::now();
            // Every frame gets its own mask, whatever the machine takes: this is about the picture.
            matte.offer(y, uv, w as usize, w, h, frames as f64);
            let start = Instant::now();
            while !matte.done() && start.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
            if let Some(s) = matte.take_mask(&mut mask) {
                size = s;
                looks += 1;
            }
            let look = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            if !mask.is_empty() {
                let m = PersonMask {
                    data: &mask,
                    w: size.0 as usize,
                    h: size.1 as usize,
                    matte: true,
                };
                blend_background_hq(
                    y,
                    uv,
                    w as usize,
                    w,
                    h,
                    m,
                    backdrop,
                    60,
                    parallel,
                    &mut scratch,
                );
            }
            times.push((look, t.elapsed().as_secs_f64() * 1000.0));
        }
        if let Some(kind) = a.get(5) {
            let now = 1000.0 / 30.0 * frames as f64;
            let (wu, hu) = (w as usize, h as usize);
            let t = Instant::now();
            tracker.update(y, uv, wu, w, h, now, 100.0);
            let start = Instant::now();
            while !tracker.done() && start.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_micros(200)); // it loads
            }
            match &sprite {
                Some(s) => tracker
                    .faces()
                    .iter()
                    .for_each(|f| s.draw(&f.frame, y, uv, wu, wu, hu)),
                None => cover.draw(&tracker.faces(), kind == "mosaic", now, y, uv, wu, wu, hu),
            }
            mask_ms += t.elapsed().as_secs_f64() * 1000.0 * (frames >= 10) as u8 as f64;
            with_face += !tracker.faces().is_empty() as u32;
        }
        frames += 1;
        output.write_all(&frame).expect("output");
    }
    if a.len() > 5 {
        eprintln!(
            "{frames} frames, {with_face} with a face; mask {:.1} ms a frame, of it the model {:.1} ms",
            mask_ms / frames.saturating_sub(10).max(1) as f64, tracker.infer_ms()
        );
    }
    let steady = &times[times.len().min(10)..];
    let avg =
        |f: fn(&(f64, f64)) -> f64| steady.iter().map(f).sum::<f64>() / steady.len().max(1) as f64;
    eprintln!(
        "{frames} frames, {looks} masks of {size:?}, model state {} at {:.1} ms; per frame: sample + wait {:.1} ms, blend {:.1} ms",
        matte.state(), matte.infer_ms(), avg(|t| t.0), avg(|t| t.1)
    );
}
