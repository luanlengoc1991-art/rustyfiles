//! Hızlı Bakış (QuickLook): Boşluk ile açılan önizleme penceresi ve pencere yöneticisi.

pub mod app;
pub mod config;
pub mod geometry;
pub mod ipc;
pub mod nav;
pub mod trace;
pub mod lyrics;
pub mod stream;
pub mod system;
pub mod viewer;
pub mod viewers;
pub mod window;

use std::path::PathBuf;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

use crate::look::config::LookSettings;
use crate::settings::LookBackdrop;
use geometry::Rect;
use window::LookWindow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowOpts {
    pub topmost: bool,
    pub pin: bool,
}

/// Önizleme pencereleri: sabitlenmemiş tek bir etkin pencere ve sabitlenmişler.
#[derive(Default)]
pub struct LookManager {
    active: Option<WindowHandle<LookWindow>>,
    pinned: Vec<WindowHandle<LookWindow>>,
    /// True when the active preview was opened standalone (double-click / CLI `Msg::Show`),
    /// so arrow keys step through sibling folder files directly and the window takes focus.
    standalone: bool,
    /// Küçük resim/simge önbelleği (önizleme pencereleri paylaşır).
    images: Option<Entity<crate::image_cache::ImageCache>>,
}

impl Global for LookManager {}


fn rect(r: [f32; 4]) -> Rect {
    Rect { x: r[0], y: r[1], w: r[2], h: r[3] }
}

/// One fixed, consistent viewport size for all visual media (images, videos, and gallery):
/// 86% of the monitor work area so portrait, landscape, video, and gallery share one steady frame.
pub(crate) fn fixed_visual_size(work: Rect) -> (f32, f32) {
    let w = (work.w * 0.86).round().clamp(640.0, work.w.max(640.0));
    let h = (work.h * 0.86).round().clamp(460.0, work.h.max(460.0));
    (w, h)
}

fn backdrop(s: &LookSettings) -> WindowBackgroundAppearance {
    // (opaque with "ClearType text" while rustyfiles' material is Solid)
    crate::theme::cleartype_material(match s.look_backdrop {
        LookBackdrop::Mica => WindowBackgroundAppearance::MicaBackdrop,
        LookBackdrop::Acrylic => WindowBackgroundAppearance::Blurred,
        LookBackdrop::Tabbed => WindowBackgroundAppearance::MicaAltBackdrop,
        LookBackdrop::None => WindowBackgroundAppearance::Opaque,
    })
}

impl LookManager {
    fn global(cx: &mut App) -> &mut LookManager {
        cx.default_global::<LookManager>()
    }

    pub fn images(cx: &mut App) -> Entity<crate::image_cache::ImageCache> {
        if let Some(i) = &Self::global(cx).images {
            return i.clone();
        }
        let i = cx.new(crate::image_cache::ImageCache::new);
        Self::global(cx).images = Some(i.clone());
        i
    }

    /// Etkin pencere hâlâ açıksa onu günceller; kapanmışsa unutur.
    fn with_active<R>(cx: &mut App, f: impl FnOnce(&mut LookWindow, &mut Window, &mut Context<LookWindow>) -> R) -> Option<R> {
        let h = Self::global(cx).active?;
        match h.update(cx, f) {
            Ok(r) => Some(r),
            Err(_) => {
                Self::global(cx).active = None;
                Self::report_windows(cx);
                None
            }
        }
    }

    /// Kancaya kendi pencerelerimizi bildirir (öndeyken tuşlar geçerli olsun).
    fn report_windows(cx: &mut App) {
        let m = Self::global(cx);
        let handles: Vec<_> = m.active.iter().chain(m.pinned.iter()).copied().collect();
        let mut hwnds = Vec::new();
        let mut alive = Vec::new();
        for h in handles {
            if let Ok(hw) = h.read_with(cx, |v, _| v.hwnd) {
                hwnds.push(hw);
                alive.push(h);
            }
        }
        let m = Self::global(cx);
        m.pinned.retain(|h| alive.contains(h));
        if m.active.is_some_and(|h| !alive.contains(&h)) {
            m.active = None;
        }
        rf_win::look::hook::set_own_windows(hwnds);
    }

    pub fn set_standalone(standalone: bool, cx: &mut App) {
        Self::global(cx).standalone = standalone;
    }

    pub fn is_standalone(cx: &App) -> bool {
        cx.try_global::<LookManager>().is_some_and(|m| m.standalone)
    }

    pub fn show(path: PathBuf, opts: ShowOpts, cx: &mut App) {
        trace::start();
        // kabuk API'leri `C:/a/b` biçimini ayrıştıramaz (özellikler, küçük resimler boş gelir)
        let path = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
        let standalone = Self::is_standalone(cx);
        if opts.pin {
            Self::pin_current(cx);
        } else if Self::with_active(cx, |v, w, cx| {
            v.clear_gallery_mode();
            v.set_path(path.clone(), w, cx);
            if standalone {
                w.activate_window();
                Self::raise(v.hwnd, cx);
            }
        })
        .is_some()
        {
            if opts.topmost {
                Self::with_active(cx, |v, _, cx| v.set_topmost(true, cx));
            }
            return;
        }
        Self::open(path, opts, None, cx);
        if opts.pin {
            Self::pin_current(cx);
        }
    }

    /// Opens multiple images and/or videos together in DirectLook's Multi-Media Gallery / Compare mode.
    pub fn show_many(paths: Vec<PathBuf>, cx: &mut App) {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .map(|p| PathBuf::from(p.to_string_lossy().replace('/', "\\")))
            .collect();
        if paths.is_empty() {
            return;
        }
        if paths.len() == 1 {
            Self::show(paths.into_iter().next().unwrap(), ShowOpts::default(), cx);
            return;
        }
        trace::start();
        let first = paths[0].clone();
        if Self::with_active(cx, |v, w, cx| {
            v.open_gallery_list(paths.clone(), w, cx);
            w.activate_window();
            Self::raise(v.hwnd, cx);
        })
        .is_some()
        {
            return;
        }
        Self::open(first, ShowOpts::default(), Some(paths), cx);
    }

    /// Puts a window the user asked for by opening a file above the others. `activate_window` alone asks Windows once and leaves the
    /// window behind when it is refused; this one tries the other ways as well. In a task of its own, because the switch sends
    /// messages to our window at once, while the app is still borrowed here (and after `activate_window`, which restores a
    /// minimised window in a task too). A window that began as a Space preview has no taskbar button yet, so it gets one here.
    fn raise(hwnd: isize, cx: &mut App) {
        cx.spawn(async move |_| {
            rf_win::look::win::set_show_in_taskbar(hwnd, true);
            rf_win::window::bring_to_front_quietly(hwnd);
        })
        .detach();
    }

    fn open(path: PathBuf, opts: ShowOpts, gallery: Option<Vec<PathBuf>>, cx: &mut App) {
        let s = cx.global::<LookSettings>().clone();
        let work = rect(rf_win::look::win::work_area_at_cursor());
        let images = Self::images(cx);
        let in_gallery = gallery.is_some();
        let is_visual = in_gallery || nav::is_visual(&path);
        // a file in a slow place (a network drive) opens off the UI thread, in the window
        let slow = !in_gallery && rf_win::drives::slow_to_read(&path);
        let (viewer, prepared): (Box<dyn viewer::Viewer>, _) = if in_gallery {
            let n = gallery.as_ref().map_or(0, Vec::len);
            let mut p = viewer::Prepared::new(fixed_visual_size(work), format!("Thư viện ảnh & video ({n} mục)"));
            p.fit_ratio = 0.88;
            p.drag_by_body = false;
            (Box::new(window::Opening), p)
        } else if slow {
            (Box::new(window::Opening), window::Opening::prepared(&path))
        } else {
            window::prepare_viewer(&path, cx)
        };
        let size = if is_visual { fixed_visual_size(work) } else { geometry::fit(prepared.preferred, work, prepared.fit_ratio) };
        let mut r = geometry::first_rect(size, work);
        if opts.pin {
            let n = Self::global(cx).pinned.len();
            let step = ((n % 6) as f32) * 34.0;
            r.x = (r.x + step).min((work.x + work.w - r.w).max(work.x));
            r.y = (r.y + step).min((work.y + work.h - r.h).max(work.y));
        }
        let topmost = opts.topmost || s.look_topmost;
        // imlecin monitörü: GPUI koordinatları o monitörün ölçeğiyle çevirsin (çok monitörlü, farklı DPI)
        let display_id = cx
            .displays()
            .into_iter()
            .find(|d| {
                let b = d.visible_bounds();
                (f32::from(b.origin.x) - work.x).abs() < 2.0 && (f32::from(b.origin.y) - work.y).abs() < 2.0
            })
            .map(|d| d.id());
        let options = WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(r.x), px(r.y)), size: gpui_kit::size(px(r.w), px(r.h)) })),
            window_min_size: Some(gpui_kit::size(px(320.), px(180.))),
            window_background: backdrop(&s),
            focus: s.look_focus_on_open || Self::is_standalone(cx),
            ..TitleBar::window_options()
        };
        let standalone = Self::is_standalone(cx);
        // a file that was opened (not peeked at with Space) is a window to come back to, so it can be found on the taskbar
        let show_in_taskbar = s.look_show_in_taskbar || standalone;
        match cx.open_window(options, move |window, cx| {
            let hwnd = window::hwnd_of(window);
            rf_win::look::win::set_show_in_taskbar(hwnd, show_in_taskbar);
            if topmost {
                rf_win::look::win::set_topmost(hwnd, true);
            }
            cx.new(|cx| LookWindow::new(path, topmost, viewer, prepared, images, gallery, window, cx))
        }) {
            Ok(h) => {
                Self::global(cx).active = Some(h);
                Self::report_windows(cx);
                if standalone && let Ok(hwnd) = h.read_with(cx, |v, _| v.hwnd) {
                    Self::raise(hwnd, cx);
                }
                if slow {
                    let _ = h.update(cx, |v, window, cx| v.load_in_background(true, window, cx));
                }
            }
            Err(e) => log::error!("look window: {e:#}"),
        }
    }

    pub fn close(cx: &mut App) {
        Self::with_active(cx, |_, w, _| w.remove_window());
        Self::global(cx).active = None;
        viewers::image::clear_prefetch_cache();
        nav::clear_cache();
        Self::report_windows(cx);
    }

    pub fn reload(cx: &mut App) {
        Self::with_active(cx, |v, w, cx| v.reload(w, cx));
    }

    pub fn fullscreen(cx: &mut App) {
        Self::with_active(cx, |_, w, _| w.toggle_fullscreen());
    }

    /// Seçim değişti: açık pencere yeni dosyayı gösterir.
    pub fn switch(path: PathBuf, cx: &mut App) {
        let path = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
        if Self::current_path(cx).as_ref() == Some(&path) {
            return;
        }
        trace::start();
        Self::with_active(cx, |v, w, cx| v.set_path(path, w, cx));
    }

    pub fn run_and_close(cx: &mut App) {
        if let Some(p) = Self::current_path(cx) {
            rf_win::sta::run(move |_| {
                crate::open_rules_page::follow_file();
                if let Err(e) = rf_win::openrules::open(&p) {
                    log::warn!("look run: {e:#}");
                }
            });
        }
        Self::close(cx);
    }

    /// Etkin pencereyi sabitler: açık kalır, bir sonraki önizleme yeni pencere açar.
    pub fn pin_current(cx: &mut App) {
        let Some(h) = Self::global(cx).active.take() else { return };
        if h
            .update(cx, |v, _, cx| {
                v.pinned = true;
                cx.notify();
            })
            .is_ok()
        {
            Self::global(cx).pinned.push(h);
        }
        Self::report_windows(cx);
    }

    pub fn is_visible(cx: &mut App) -> bool {
        Self::with_active(cx, |_, _, _| ()).is_some()
    }

    pub fn current_path(cx: &mut App) -> Option<PathBuf> {
        Self::with_active(cx, |v, _, _| v.path.clone())
    }
}
