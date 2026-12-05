//! Multi-media Gallery Grid & Filmstrip UI for DirectLook.
//!
//! Displays multiple images and videos together with fast WIC + Shell thumbnails, type filters,
//! zoomable tile sizes, single-click full view, and Shift+Click / Pin multi-window comparison.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::image_cache::ImageCache;
use crate::look::nav;
use crate::theme::Palette;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GalleryFilter {
    #[default]
    All,
    Images,
    Videos,
}

pub const TILE_STEPS: [f32; 4] = [150.0, 210.0, 290.0, 420.0];

pub fn default_tile_px(count: usize) -> f32 {
    match count {
        0..=4 => 420.0,
        5..=12 => 290.0,
        _ => 210.0,
    }
}

pub fn step_tile_px(current: f32, bigger: bool) -> f32 {
    let idx = TILE_STEPS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - current).abs()).total_cmp(&((*b - current).abs())))
        .map_or(1, |(i, _)| i);
    let next = if bigger { (idx + 1).min(TILE_STEPS.len() - 1) } else { idx.saturating_sub(1) };
    TILE_STEPS[next]
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn ext_badge(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_uppercase()
}

/// Renders the multi-image & video gallery grid inside DirectLook.
pub fn render_gallery(
    items: &[PathBuf],
    current: &Path,
    filter: GalleryFilter,
    tile_px: f32,
    viewport_w: f32,
    images: &Entity<ImageCache>,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    on_open: impl Fn(PathBuf, bool, &mut Window, &mut App) + Clone + 'static,
    on_filter: impl Fn(GalleryFilter, &mut App) + Clone + 'static,
    on_zoom: impl Fn(bool, &mut App) + Clone + 'static,
    on_exit: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let total_all = items.len();
    let total_img = items.iter().filter(|p| nav::is_image(p)).count();
    let total_vid = items.iter().filter(|p| nav::is_video(p)).count();

    let filtered: Vec<&PathBuf> = items
        .iter()
        .filter(|path| match filter {
            GalleryFilter::All => true,
            GalleryFilter::Images => nav::is_image(path),
            GalleryFilter::Videos => nav::is_video(path),
        })
        .collect();

    let accent = p.accent;
    let tab_btn = |id: &'static str, label: String, active: bool, target: GalleryFilter| {
        let on_filter = on_filter.clone();
        let fg: Hsla = if active { white().into() } else { rgb(0xd8d8d8).into() };
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .text_xs()
            .cursor_pointer()
            .bg(if active { accent } else { hsla(0., 0., 1., 0.08) })
            .text_color(fg)
            .hover(|s| s.opacity(0.9))
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| on_filter(target, cx))
    };

    let zoom_btn = |id: &'static str, icon: L, bigger: bool| {
        let on_zoom = on_zoom.clone();
        div()
            .id(id)
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .bg(hsla(0., 0., 1., 0.08))
            .hover(|s| s.bg(hsla(0., 0., 1., 0.16)))
            .text_color(white())
            .child(Icon::new(icon).size(px(14.)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| on_zoom(bigger, cx))
    };

    let header = h_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_2()
        .items_center()
        .bg(rgb(0x181818))
        .border_b_1()
        .border_color(hsla(0., 0., 1., 0.10))
        .child(tab_btn("gal-all", format!("Tất cả ({total_all})"), filter == GalleryFilter::All, GalleryFilter::All))
        .child(tab_btn("gal-img", format!("Ảnh ({total_img})"), filter == GalleryFilter::Images, GalleryFilter::Images))
        .child(tab_btn("gal-vid", format!("Video ({total_vid})"), filter == GalleryFilter::Videos, GalleryFilter::Videos))
        .child(div().flex_1())
        .child(
            div()
                .text_xs()
                .text_color(rgb(0x9a9a9a))
                .child("Click: xem lớn · Shift+Click / Ghim: mở song song"),
        )
        .child(zoom_btn("gal-smaller", L::Minus, false))
        .child(zoom_btn("gal-bigger", L::Plus, true))
        .child({
            let on_exit = on_exit.clone();
            div()
                .id("gal-single")
                .px_2p5()
                .py_1()
                .rounded(px(6.))
                .text_xs()
                .cursor_pointer()
                .bg(hsla(0., 0., 1., 0.10))
                .hover(|s| s.bg(hsla(0., 0., 1., 0.18)))
                .text_color(white())
                .child("Xem 1 mục (G)")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| on_exit(window, cx))
        });

    let avail_w = (viewport_w - 24.0).max(200.0);
    let cols = ((avail_w + 12.0) / (tile_px + 12.0)).floor().max(1.0) as usize;
    let card_w = ((avail_w - 12.0 * (cols.saturating_sub(1)) as f32) / cols as f32).floor().max(120.0);
    let img_h = (card_w * 0.68).round().clamp(92.0, 320.0);
    let scale = window.scale_factor();
    let thumb_px = ((card_w * scale).round() as u32).clamp(160, 512);

    let mut rows_box = v_flex().w_full().p_3().gap_3();
    if filtered.is_empty() {
        rows_box = rows_box.child(
            div()
                .w_full()
                .py(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(0x9a9a9a))
                .child("Không có ảnh hoặc video nào khớp bộ lọc."),
        );
    } else {
        for (row_ix, chunk) in filtered.chunks(cols).enumerate() {
            let mut row = h_flex().id(("gal-row", row_ix)).w_full().gap_3().items_start();
            for (col_ix, path) in chunk.iter().enumerate() {
                let idx = row_ix * cols + col_ix;
                let is_cur = same_path(path, current);
                let is_vid = nav::is_video(path);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let ext = ext_badge(path);
                let thumb = images.update(cx, |c, cx| c.media_thumb(path, thumb_px, cx));
                let open_path = (*path).clone();
                let pin_path = (*path).clone();
                let on_open_card = on_open.clone();
                let on_open_pin = on_open.clone();

                let visual = div()
                    .relative()
                    .w_full()
                    .h(px(img_h))
                    .rounded_t(px(8.))
                    .overflow_hidden()
                    .bg(rgb(0x111111))
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|d| match thumb {
                        Some(im) => d.child(gpui_kit::img(im).size_full().object_fit(ObjectFit::Contain)),
                        None => d.child(
                            Icon::new(if is_vid { L::Play } else { L::Image })
                                .size(px(30.))
                                .text_color(rgb(0x555555)),
                        ),
                    })
                    .when(is_vid, |d| {
                        d.child(
                            h_flex()
                                .absolute()
                                .left(px(6.))
                                .bottom(px(6.))
                                .px_1p5()
                                .py_0p5()
                                .gap_1()
                                .items_center()
                                .rounded(px(4.))
                                .bg(hsla(0., 0., 0., 0.72))
                                .text_color(white())
                                .text_xs()
                                .child(Icon::new(L::Play).size(px(10.)))
                                .child(if ext.is_empty() { "VIDEO".to_string() } else { ext.clone() }),
                        )
                    })
                    .child(
                        div()
                            .id(("gal-pin", idx))
                            .absolute()
                            .top(px(6.))
                            .right(px(6.))
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .bg(hsla(0., 0., 0., 0.62))
                            .hover(|s| s.bg(accent))
                            .text_color(white())
                            .cursor_pointer()
                            .child(Icon::new(L::Pin).size(px(12.)))
                            .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Mở cửa sổ song song").build(w, cx))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| on_open_pin(pin_path.clone(), true, window, cx)),
                    );

                let name_col: Hsla = if is_cur { white().into() } else { rgb(0xd4d4d4).into() };
                let card = v_flex()
                    .id(("gal-item", idx))
                    .w(px(card_w))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .bg(rgb(0x202020))
                    .border_2()
                    .border_color(if is_cur { accent } else { hsla(0., 0., 1., 0.08) })
                    .hover(|s| s.border_color(accent))
                    .cursor_pointer()
                    .child(visual)
                    .child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(name_col)
                                    .child(name),
                            ),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |ev: &ClickEvent, window, cx| {
                        let pin = ev.modifiers().shift || ev.modifiers().control;
                        on_open_card(open_path.clone(), pin, window, cx);
                    });

                row = row.child(card);
            }
            rows_box = rows_box.child(row);
        }
    }

    v_flex()
        .id("look-gallery-root")
        .size_full()
        .bg(rgb(0x141414))
        .child(header)
        .child(div().id("look-gallery-scroll").flex_1().min_h_0().overflow_y_scroll().child(rows_box))
        .into_any_element()
}

/// Compact bottom filmstrip shown in Single View for quick jumping across sibling photos & videos.
pub fn render_filmstrip(
    items: &[PathBuf],
    current: &Path,
    images: &Entity<ImageCache>,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    on_pick: impl Fn(PathBuf, &mut Window, &mut App) + Clone + 'static,
    on_open_gallery: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let n = items.len();
    let cur_idx = items.iter().position(|it| same_path(it, current)).unwrap_or(0);
    // Show up to 13 thumbnails centered on the active item so rendering is always O(1) fast.
    let half = 6usize;
    let start = cur_idx.saturating_sub(half).min(n.saturating_sub(13));
    let end = (start + 13).min(n);
    let accent = p.accent;
    let thumb_px = ((72.0 * window.scale_factor()).round() as u32).clamp(96, 160);

    let mut strip = h_flex()
        .id("look-filmstrip")
        .w_full()
        .h(px(64.))
        .px_3()
        .gap_1p5()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.72))
        .border_t_1()
        .border_color(hsla(0., 0., 1., 0.10))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    for (i, path) in items[start..end].iter().enumerate() {
        let abs_idx = start + i;
        let active = abs_idx == cur_idx;
        let is_vid = nav::is_video(path);
        let thumb = images.update(cx, |c, cx| c.media_thumb(path, thumb_px, cx));
        let pick_path = path.clone();
        let on_pick = on_pick.clone();
        strip = strip.child(
            div()
                .id(("strip-item", abs_idx))
                .relative()
                .w(px(60.))
                .h(px(46.))
                .flex_shrink_0()
                .rounded(px(5.))
                .overflow_hidden()
                .bg(rgb(0x1c1c1c))
                .border_2()
                .border_color(if active { accent } else { hsla(0., 0., 1., 0.14) })
                .hover(|s| s.border_color(white()))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .map(|d| match thumb {
                    Some(im) => d.child(gpui_kit::img(im).size_full().object_fit(ObjectFit::Cover)),
                    None => d.child(Icon::new(if is_vid { L::Play } else { L::Image }).size(px(14.)).text_color(rgb(0x777777))),
                })
                .when(is_vid, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(2.))
                            .bottom(px(2.))
                            .p(px(2.))
                            .rounded(px(3.))
                            .bg(hsla(0., 0., 0., 0.75))
                            .text_color(white())
                            .child(Icon::new(L::Play).size(px(8.))),
                    )
                })
                .on_click(move |_, window, cx| on_pick(pick_path.clone(), window, cx)),
        );
    }

    strip = strip.child(
        div()
            .id("strip-open-gallery")
            .ml_2()
            .px_2()
            .h(px(32.))
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(6.))
            .bg(hsla(0., 0., 1., 0.12))
            .hover(|s| s.bg(accent))
            .text_color(white())
            .text_xs()
            .cursor_pointer()
            .child(Icon::new(L::LayoutGrid).size(px(13.)))
            .child(format!("{}/{n}", cur_idx + 1))
            .on_click(move |_, window, cx| on_open_gallery(window, cx)),
    );

    strip.into_any_element()
}
