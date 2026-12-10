//! In-process video thumbnail fallback decoder (`rf-player` pure-Rust AV1/HEVC/VP9/H.264 + optional
//! windowless `ffmpeg` fallback) for videos that Windows Shell `IShellItemImageFactory` cannot
//! thumbnail (such as AV1 `.mp4` files without the Microsoft Store AV1 Video Extension).
//!
//! Keeps a small memory-only LRU of canonical (<= 512 px) decoded frames keyed by
//! `(path, byte_len, modified_time)` plus in-flight deduplication so Grid, Preview Pane, and
//! DirectLook never decode the same AV1 keyframe twice concurrently, while auto-invalidating
//! immediately if a file is modified.

use std::collections::{HashMap, VecDeque};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use parking_lot::{Condvar, Mutex};
use rf_win::thumbs::{Bgra, fit_to};

const CANONICAL_SIDE: u32 = 512;
const MAX_CACHED_FRAMES: usize = 24;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static FFMPEG_MISSING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, PartialEq, Eq, Hash)]
struct VideoKey {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    base_side: u32,
}

type InFlightSlot = Arc<(Mutex<Option<Option<Arc<Bgra>>>>, Condvar)>;

#[derive(Default)]
struct FrameCache {
    lru: VecDeque<(VideoKey, Arc<Bgra>)>,
    in_flight: HashMap<VideoKey, InFlightSlot>,
}

static CACHE: OnceLock<Mutex<FrameCache>> = OnceLock::new();

fn cache() -> &'static Mutex<FrameCache> {
    CACHE.get_or_init(|| Mutex::new(FrameCache::default()))
}

/// Computes aspect-preserving dimensions with `max(width, height) <= max_side`, never upscaling.
pub fn fitted_dims(fw: u32, fh: u32, max_side: u32) -> (u32, u32) {
    if fw == 0 || fh == 0 {
        return (0, 0);
    }
    let target = max_side.max(16);
    let longest = fw.max(fh);
    if longest <= target {
        return (fw, fh);
    }
    let scale = |v: u32| ((v as u64 * target as u64 + longest as u64 / 2) / longest as u64).max(1) as u32;
    (scale(fw), scale(fh))
}

/// Detects solid/near-solid black fade-in frames while preserving dark scenes that contain
/// visible highlights, logos, or text.
pub fn is_nearly_uniform_dark(bgra: &[u8]) -> bool {
    let total_px = bgra.len() / 4;
    if total_px == 0 {
        return true;
    }
    let step = (total_px / 2048).max(1);
    let mut sampled = 0usize;
    let mut luma_sum = 0u64;
    let mut bright_px = 0usize;
    for idx in (0..total_px).step_by(step) {
        let o = idx * 4;
        let b = bgra[o] as u32;
        let g = bgra[o + 1] as u32;
        let r = bgra[o + 2] as u32;
        let luma = (r * 77 + g * 150 + b * 29) >> 8;
        let peak = r.max(g).max(b);
        luma_sum += luma as u64;
        if peak >= 36 {
            bright_px += 1;
        }
        sampled += 1;
    }
    if sampled == 0 {
        return true;
    }
    let mean_luma = luma_sum / sampled as u64;
    // Uniform dark fade-in: average luma < 14 and fewer than 4% of pixels have any bright channel >= 36.
    mean_luma < 14 && bright_px * 25 < sampled
}

/// Parses a binary PPM (`P6`) image buffer directly into opaque top-down `Bgra` (`[B, G, R, 255]`).
pub fn ppm_p6_to_bgra(bytes: &[u8]) -> Option<Bgra> {
    if bytes.len() < 11 || &bytes[..2] != b"P6" {
        return None;
    }
    let mut i = 2;
    let next_token = |pos: &mut usize| -> Option<u32> {
        while *pos < bytes.len() {
            let c = bytes[*pos];
            if c.is_ascii_whitespace() {
                *pos += 1;
            } else if c == b'#' {
                while *pos < bytes.len() && bytes[*pos] != b'\n' {
                    *pos += 1;
                }
            } else {
                break;
            }
        }
        let start = *pos;
        while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
            *pos += 1;
        }
        if *pos == start {
            return None;
        }
        std::str::from_utf8(&bytes[start..*pos]).ok()?.parse::<u32>().ok()
    };

    let width = next_token(&mut i)?;
    let height = next_token(&mut i)?;
    let maxval = next_token(&mut i)?;
    if width == 0 || height == 0 || maxval != 255 || i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
        return None;
    }
    // Exactly one whitespace byte separates maxval from raw RGB24 pixel bytes in P6.
    i += 1;
    let px_count = (width as usize).checked_mul(height as usize)?;
    let rgb_len = px_count.checked_mul(3)?;
    let rgb = bytes.get(i..i + rgb_len)?;
    let mut data = vec![0u8; px_count.checked_mul(4)?];
    for (dst, src) in data.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }
    Some(Bgra { width, height, data })
}

fn decode_via_rf_player(path: &Path, max_side: u32) -> Option<Bgra> {
    let media = rf_player::open(path).ok()?;
    let frame0 = media.frame_at(0.0).ok()?;
    if frame0.width == 0 || frame0.height == 0 {
        return None;
    }
    let (tw, th) = fitted_dims(frame0.width, frame0.height, max_side);
    let mut best = Bgra { width: tw, height: th, data: rf_player::to_bgra(&frame0, tw, th) };

    if is_nearly_uniform_dark(&best.data) {
        let dur = media.duration();
        if dur.is_finite() && dur > 0.4 {
            let t1 = (dur * 0.25).clamp(0.8, 2.2).min((dur - 0.08).max(0.1));
            let mut probes = vec![t1];
            if dur > 4.0 {
                let t2 = (dur * 0.35).clamp(2.5, 5.0).min(dur - 0.1);
                if (t2 - t1).abs() > 0.3 {
                    probes.push(t2);
                }
            }
            for t in probes {
                if let Ok(f) = media.frame_at(t)
                    && f.width > 0
                    && f.height > 0
                {
                    let (pw, ph) = fitted_dims(f.width, f.height, max_side);
                    let cand = Bgra { width: pw, height: ph, data: rf_player::to_bgra(&f, pw, ph) };
                    if !is_nearly_uniform_dark(&cand.data) {
                        best = cand;
                        break;
                    }
                }
            }
        }
    }
    Some(best)
}

fn run_ffmpeg_ppm(path: &Path, seek_secs: f32, max_side: u32) -> Option<Bgra> {
    if FFMPEG_MISSING.load(Ordering::Relaxed) {
        return None;
    }
    let scale_cap = max_side.clamp(64, 1024);
    let vf = format!("scale='min({scale_cap},iw)':-2");
    let mut cmd = Command::new("ffmpeg");
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if seek_secs > 0.0 {
        cmd.arg("-ss").arg(format!("{seek_secs:.2}"));
    }
    cmd.arg("-i")
        .arg(path)
        .args(["-frames:v", "1", "-vf", &vf, "-f", "image2pipe", "-vcodec", "ppm", "-"]);

    let out = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                FFMPEG_MISSING.store(true, Ordering::Relaxed);
            }
            return None;
        }
    };
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    ppm_p6_to_bgra(&out.stdout).map(|b| fit_to(b, max_side))
}

fn decode_via_ffmpeg(path: &Path, max_side: u32) -> Option<Bgra> {
    let first = run_ffmpeg_ppm(path, 0.0, max_side)?;
    if is_nearly_uniform_dark(&first.data)
        && let Some(later) = run_ffmpeg_ppm(path, 1.5, max_side)
        && !is_nearly_uniform_dark(&later.data)
    {
        return Some(later);
    }
    Some(first)
}

fn decode_uncached(path: &Path, max_side: u32) -> Option<Bgra> {
    decode_via_rf_player(path, max_side).or_else(|| decode_via_ffmpeg(path, max_side))
}

/// Decodes a video frame thumbnail scaled to fit `size` (its longer side) in top-down `Bgra`.
pub fn decode(path: &Path, size: u32) -> Option<Bgra> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let req_side = size.max(16);
    let base_side = req_side.max(CANONICAL_SIDE);
    let key = VideoKey {
        path: path.to_path_buf(),
        len: meta.len(),
        modified: meta.modified().ok(),
        base_side,
    };

    enum Action {
        Hit(Arc<Bgra>),
        Wait(InFlightSlot),
        Compute(InFlightSlot),
    }

    let action = {
        let mut guard = cache().lock();
        if let Some(idx) = guard.lru.iter().position(|(k, _)| k == &key) {
            let entry = guard.lru.remove(idx).unwrap();
            let img = entry.1.clone();
            guard.lru.push_back(entry);
            Action::Hit(img)
        } else if let Some(slot) = guard.in_flight.get(&key).cloned() {
            Action::Wait(slot)
        } else {
            let slot: InFlightSlot = Arc::new((Mutex::new(None), Condvar::new()));
            guard.in_flight.insert(key.clone(), slot.clone());
            Action::Compute(slot)
        }
    };

    let base_arc = match action {
        Action::Hit(img) => img,
        Action::Wait(slot) => {
            let (lock, cvar) = &*slot;
            let mut ready = lock.lock();
            while ready.is_none() {
                cvar.wait(&mut ready);
            }
            ready.as_ref().and_then(|opt| opt.clone())?
        }
        Action::Compute(slot) => {
            struct FinishGuard {
                key: VideoKey,
                slot: InFlightSlot,
                finished: bool,
            }
            impl Drop for FinishGuard {
                fn drop(&mut self) {
                    if !self.finished {
                        cache().lock().in_flight.remove(&self.key);
                        let (lock, cvar) = &*self.slot;
                        *lock.lock() = Some(None);
                        cvar.notify_all();
                    }
                }
            }
            let mut guard_drop = FinishGuard { key: key.clone(), slot: slot.clone(), finished: false };
            let decoded = decode_uncached(path, base_side).map(Arc::new);
            {
                let mut guard = cache().lock();
                guard.in_flight.remove(&key);
                if let Some(ref arc) = decoded {
                    if guard.lru.len() >= MAX_CACHED_FRAMES {
                        guard.lru.pop_front();
                    }
                    guard.lru.push_back((key, arc.clone()));
                }
            }
            let (lock, cvar) = &*slot;
            *lock.lock() = Some(decoded.clone());
            cvar.notify_all();
            guard_drop.finished = true;
            decoded?
        }
    };

    if base_arc.width.max(base_arc.height) <= req_side {
        Some((*base_arc).clone())
    } else {
        Some(fit_to((*base_arc).clone(), req_side))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_dims_preserves_aspect_ratio_without_upscaling() {
        assert_eq!(fitted_dims(1920, 1080, 256), (256, 144));
        assert_eq!(fitted_dims(1080, 1920, 256), (144, 256));
        assert_eq!(fitted_dims(1440, 1440, 256), (256, 256));
        assert_eq!(fitted_dims(120, 80, 256), (120, 80));
    }

    #[test]
    fn detects_uniform_black_fade_in_vs_dark_scene_with_highlights() {
        let solid_black = [2u8, 2, 2, 255].repeat(32 * 32);
        assert!(is_nearly_uniform_dark(&solid_black), "fade-in black frame must be detected");

        // Dark background (90%) + bright text/logo highlights (10%) must NOT be treated as blank.
        let mut dark_with_logo = [4u8, 4, 4, 255].repeat(32 * 32);
        for px in dark_with_logo.chunks_exact_mut(4).take(110) {
            px.copy_from_slice(&[240, 240, 240, 255]);
        }
        assert!(!is_nearly_uniform_dark(&dark_with_logo), "dark scene with bright logo must be kept");

        let normal_bright = [80u8, 140, 200, 255].repeat(32 * 32);
        assert!(!is_nearly_uniform_dark(&normal_bright));
    }

    #[test]
    fn parses_ppm_p6_into_opaque_bgra_with_swapped_rb_channels() {
        let mut ppm = b"P6\n# ffmpeg frame\n2 1\n255\n".to_vec();
        // Pixel 0: R=255, G=10, B=20 -> BGRA [20, 10, 255, 255]
        // Pixel 1: R=30,  G=40, B=200 -> BGRA [200, 40, 30, 255]
        ppm.extend_from_slice(&[255, 10, 20, 30, 40, 200]);
        let img = ppm_p6_to_bgra(&ppm).expect("valid P6 PPM");
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.data, vec![20, 10, 255, 255, 200, 40, 30, 255]);
    }

    #[test]
    fn decodes_av1_mp4_skipping_black_intro_and_invalidates_cache_on_file_change() {
        let ffmpeg_ok = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
        if !ffmpeg_ok {
            return;
        }
        let dir = std::env::temp_dir().join(format!("rf-av1-tdd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("fade_in_av1.mp4");

        let status = Command::new("ffmpeg")
            .stderr(Stdio::null())
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=160x90:d=0.6:r=10",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=160x90:d=1.4:r=10",
                "-filter_complex",
                "[0:v][1:v]concat=n=2:v=1:a=0,format=yuv420p",
                "-c:v",
                "libsvtav1",
                "-g",
                "10",
            ])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg failed to synthesize AV1 test clip");

        let big = decode(&clip, 256).expect("AV1 clip must decode in-process");
        assert_eq!((big.width, big.height), (160, 90), "small source must not be upscaled");
        let mid = ((big.height as usize / 2) * big.width as usize + (big.width as usize / 2)) * 4;
        let (b, g, r, a) = (big.data[mid], big.data[mid + 1], big.data[mid + 2], big.data[mid + 3]);
        assert!(r > 180 && g < 60 && b < 60 && a == 255, "expected red BGRA frame after skipping black intro, got B={b} G={g} R={r} A={a}");

        // Requesting a smaller size hits the in-memory cache and downscales preserving aspect ratio.
        let small = decode(&clip, 80).expect("cached downscale");
        assert_eq!((small.width, small.height), (80, 45));

        // Overwrite the same path with a pure BLUE AV1 video (different size/mtime) -> cache MUST auto-invalidate!
        let status2 = Command::new("ffmpeg")
            .stderr(Stdio::null())
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=120x120:d=1.0:r=10,format=yuv420p",
                "-c:v",
                "libsvtav1",
            ])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(status2.success());

        let updated = decode(&clip, 256).expect("overwritten AV1 clip must re-decode fresh frame");
        assert_eq!((updated.width, updated.height), (120, 120));
        let mid2 = ((updated.height as usize / 2) * updated.width as usize + (updated.width as usize / 2)) * 4;
        let (b2, g2, r2, a2) = (updated.data[mid2], updated.data[mid2 + 1], updated.data[mid2 + 2], updated.data[mid2 + 3]);
        assert!(b2 > 180 && r2 < 60 && g2 < 60 && a2 == 255, "expected fresh blue BGRA frame after cache invalidation, got B={b2} G={g2} R={r2} A={a2}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_video_dir_produces_thumbnails_through_rf_win_hook_when_configured() {
        let Some(dir) = std::env::var_os("RF_TEST_VIDEO_DIR") else {
            return;
        };
        let dir = Path::new(&dir);
        if !dir.exists() {
            return;
        }
        rf_win::thumbs::set_video_thumbnailer(decode);
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| rf_win::thumbs::is_video_ext(p))
            .collect();
        entries.sort();
        assert!(!entries.is_empty());
        for p in entries {
            let t0 = std::time::Instant::now();
            let via_rf_player = decode_via_rf_player(&p, 256).is_some();
            let img = rf_win::thumbs::get_image(&p, 256, rf_win::thumbs::Kind::ThumbnailOnly)
                .unwrap_or_else(|e| panic!("failed to produce thumbnail for {}: {e:#}", p.display()));
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            assert!(img.width > 0 && img.height > 0 && img.data.len() == (img.width * img.height * 4) as usize);
            println!(
                "THUMB OK {:>6.1} ms  rf_player={:<5}  {:>4}x{:<4}  {}",
                ms,
                via_rf_player,
                img.width,
                img.height,
                p.file_name().unwrap().to_string_lossy()
            );
        }
    }
}
