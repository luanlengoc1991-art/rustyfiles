//! Sibling folder navigation, mixed image+video discovery, and neighbor lookup for DirectLook.
//!
//! Images and videos are grouped together under `MediaGroup::Visual` so folders containing both
//! photos and videos can be browsed seamlessly with arrow keys, filmstrip, and Gallery Grid mode.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use parking_lot::Mutex;

use super::viewers::image::EXTENSIONS as IMAGE_EXTENSIONS;

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpeg", "mpg", "ts", "m2ts", "mts", "mxf", "vob", "m2v", "3gp", "ogv", "asf",
];

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma", "aiff", "aif"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaGroup {
    Visual,
    Audio,
}

fn ext_lower(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn is_image(path: &Path) -> bool {
    let ext = ext_lower(path);
    !ext.is_empty() && (IMAGE_EXTENSIONS.contains(&ext.as_str()) || rf_win::design::is_design_ext(&ext))
}

pub fn is_video(path: &Path) -> bool {
    let ext = ext_lower(path);
    !ext.is_empty() && VIDEO_EXTENSIONS.contains(&ext.as_str())
}

pub fn is_visual(path: &Path) -> bool {
    is_image(path) || is_video(path)
}

pub fn group_of(path: &Path) -> Option<MediaGroup> {
    let ext = ext_lower(path);
    if ext.is_empty() {
        return None;
    }
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) || rf_win::design::is_design_ext(&ext) || VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        Some(MediaGroup::Visual)
    } else if AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        Some(MediaGroup::Audio)
    } else {
        None
    }
}

struct CachedDir {
    dir: PathBuf,
    modified: Option<SystemTime>,
    group: Option<MediaGroup>,
    files: Vec<PathBuf>,
}

static DIR_CACHE: Mutex<Option<CachedDir>> = Mutex::new(None);

fn file_name_lower(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn should_skip_name(name: &str) -> bool {
    name.is_empty() || name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db")
}

fn sibling_list(dir: &Path, group: Option<MediaGroup>) -> Vec<PathBuf> {
    let modified = std::fs::metadata(dir).ok().and_then(|m| m.modified().ok());
    {
        let cache = DIR_CACHE.lock();
        if let Some(c) = cache.as_ref() {
            if same_path(&c.dir, dir) && c.modified == modified && c.group == group {
                return c.files.clone();
            }
        }
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let path = entry.path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if should_skip_name(&name) {
            continue;
        }
        if let Some(g) = group {
            if group_of(&path) != Some(g) {
                continue;
            }
        }
        files.push((name, path));
    }
    files.sort_by(|(a, _), (b, _)| rf_core::sort::natural_cmp(a, b));
    let out: Vec<PathBuf> = files.into_iter().map(|(_, p)| p).collect();
    *DIR_CACHE.lock() = Some(CachedDir { dir: dir.to_path_buf(), modified, group, files: out.clone() });
    out
}

fn find_index(files: &[PathBuf], current: &Path) -> Option<usize> {
    let target = file_name_lower(current);
    files.iter().position(|p| same_path(p, current) || file_name_lower(p) == target)
}

/// Clears the cached sibling folder listing (e.g. when the DirectLook window closes).
pub fn clear_cache() {
    *DIR_CACHE.lock() = None;
}

/// Returns all visual media files (images and videos) in `dir`, naturally sorted.
pub fn visual_in_dir(dir: &Path) -> Vec<PathBuf> {
    sibling_list(dir, Some(MediaGroup::Visual))
}

/// Returns all visual media siblings (images + videos) in `current`'s parent folder.
pub fn visual_siblings(current: &Path) -> Vec<PathBuf> {
    let Some(dir) = current.parent() else {
        return Vec::new();
    };
    visual_in_dir(dir)
}

/// Steps within an explicit slice of paths (used for multi-selection galleries).
pub fn step_in_list(files: &[PathBuf], current: &Path, forward: bool) -> Option<PathBuf> {
    if files.len() < 2 {
        return None;
    }
    let idx = find_index(files, current).unwrap_or(0);
    let next = if forward { (idx + 1) % files.len() } else { (idx + files.len() - 1) % files.len() };
    Some(files[next].clone())
}

/// Returns `(1-based index, total)` of `current` within `files`.
pub fn position_in_list(files: &[PathBuf], current: &Path) -> Option<(usize, usize)> {
    if files.is_empty() {
        return None;
    }
    let idx = find_index(files, current)?;
    Some((idx + 1, files.len()))
}

/// Returns the next (`forward == true`) or previous (`forward == false`) sibling file in `current`'s parent folder,
/// wrapping smoothly around the folder when there are at least 2 matching files.
pub fn step_in_folder(current: &Path, forward: bool) -> Option<PathBuf> {
    let dir = current.parent()?;
    let group = group_of(current);
    let files = sibling_list(dir, group);
    step_in_list(&files, current, forward)
}

/// Returns up to two nearest neighbor image paths (`[next_img, prev_img]`) for background prefetching.
pub fn neighbor_images(current: &Path) -> Vec<PathBuf> {
    if !is_visual(current) {
        return Vec::new();
    }
    let Some(dir) = current.parent() else {
        return Vec::new();
    };
    let files = sibling_list(dir, Some(MediaGroup::Visual));
    if files.len() < 2 {
        return Vec::new();
    }
    let Some(idx) = find_index(&files, current) else {
        return Vec::new();
    };
    let n = files.len();
    let mut out = Vec::with_capacity(2);
    for step in 1..n {
        let cand = &files[(idx + step) % n];
        if is_image(cand) {
            out.push(cand.clone());
            break;
        }
    }
    for step in 1..n {
        let cand = &files[(idx + n - step) % n];
        if is_image(cand) && !out.iter().any(|p| same_path(p, cand)) {
            out.push(cand.clone());
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rf-look-nav-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn steps_naturally_across_mixed_images_and_videos() {
        let dir = temp_dir("visual");
        for name in ["m1.jpg", "m2.mp4", "m10.webp", "notes.txt", "desktop.ini"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        clear_cache();
        let a = dir.join("m1.jpg");
        let b = dir.join("m2.mp4");
        let c = dir.join("m10.webp");
        assert_eq!(step_in_folder(&a, true), Some(b.clone()));
        assert_eq!(step_in_folder(&b, true), Some(c.clone()));
        assert_eq!(step_in_folder(&c, true), Some(a.clone()));
        assert_eq!(step_in_folder(&a, false), Some(c.clone()));
        assert_eq!(visual_siblings(&a), vec![a.clone(), b.clone(), c.clone()]);
        assert_eq!(neighbor_images(&b), vec![c.clone(), a.clone()]);
        assert_eq!(position_in_list(&[a.clone(), b.clone(), c.clone()], &b), Some((2, 3)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn neighbor_images_deduplicates_two_item_folder() {
        let dir = temp_dir("two");
        for name in ["one.jpg", "two.jpg"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        clear_cache();
        assert_eq!(neighbor_images(&dir.join("one.jpg")), vec![dir.join("two.jpg")]);
        let _ = fs::remove_dir_all(&dir);
    }
}
