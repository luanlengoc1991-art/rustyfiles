//! Multi-media Gallery Grid & Filmstrip Manager for DirectLook (images & videos, portrait & landscape).
//!
//! Displays images and videos together inside one fixed frame with type & orientation filters,
//! customizable card aspect ratios (Auto / 16:9 / 1:1 / 9:16), fast tile zooming, parallel compare,
//! path copy, safe Recycle Bin delete, and a synced bottom filmstrip for both images and videos.

use std::collections::HashMap;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OrientationFilter {
    #[default]
    Any,
    Landscape,
    Portrait,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardAspect {
    #[default]
    Auto,
    Landscape,
    Square,
    Portrait,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaOrient {
    Landscape,
    Portrait,
}

pub const TILE_STEPS: [f32; 6] = [120.0, 165.0, 220.0, 290.0, 380.0, 500.0];

pub fn default_tile_px(count: usize) -> f32 {
    match count {
        0..=4 => 380.0,
        5..=12 => 290.0,
        13..=30 => 220.0,
        _ => 165.0,
    }
}

pub fn step_tile_px(current: f32, bigger: bool) -> f32 {
    let idx = TILE_STEPS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - current).abs()).total_cmp(&((*b - current).abs())))
        .map_or(2, |(i, _)| i);
    let next = if bigger { (idx + 1).min(TILE_STEPS.len() - 1) } else { idx.saturating_sub(1) };
    TILE_STEPS[next]
}

pub fn card_image_height(card_w: f32, aspect: CardAspect, orient_filter: OrientationFilter) -> f32 {
    match aspect {
        CardAspect::Landscape => (card_w * 0.5625).round().clamp(84.0, 340.0),
        CardAspect::Square => card_w.round().clamp(100.0, 440.0),
        CardAspect::Portrait => (card_w * 1.45).round().clamp(150.0, 560.0),
        CardAspect::Auto => match orient_filter {
            OrientationFilter::Portrait => (card_w * 1.38).round().clamp(150.0, 520.0),
            OrientationFilter::Landscape => (card_w * 0.60).round().clamp(90.0, 340.0),
            OrientationFilter::Any => (card_w * 0.86).round().clamp(110.0, 390.0),
        },
    }
}

pub fn dim_key(path: &Path) -> String {
    path.to_string_lossy().to_ascii_lowercase()
}

pub fn orient_of(dims: (u32, u32)) -> MediaOrient {
    if dims.1 > dims.0 { MediaOrient::Portrait } else { MediaOrient::Landscape }
}

pub fn matches_filters(path: &Path, filter: GalleryFilter, orient: OrientationFilter, dims: &HashMap<String, (u32, u32)>) -> bool {
    let type_ok = match filter {
        GalleryFilter::All => true,
        GalleryFilter::Images => nav::is_image(path),
        GalleryFilter::Videos => nav::is_video(path),
    };
    if !type_ok {
        return false;
    }
    match orient {
        OrientationFilter::Any => true,
        OrientationFilter::Landscape => dims.get(&dim_key(path)).is_some_and(|&d| orient_of(d) == MediaOrient::Landscape),
        OrientationFilter::Portrait => dims.get(&dim_key(path)).is_some_and(|&d| orient_of(d) == MediaOrient::Portrait),
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn ext_badge(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_uppercase()
}

fn split_gallery_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() && name.len() - i <= 16 && !name[i..].contains(' ') => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

pub struct GalleryActions {
    pub on_open: std::rc::Rc<dyn Fn(PathBuf, bool, &mut Window, &mut App)>,
    pub on_filter: std::rc::Rc<dyn Fn(GalleryFilter, &mut App)>,
    pub on_orient: std::rc::Rc<dyn Fn(OrientationFilter, &mut App)>,
    pub on_aspect: std::rc::Rc<dyn Fn(CardAspect, &mut App)>,
    pub on_zoom: std::rc::Rc<dyn Fn(bool, &mut App)>,
    pub on_trash: std::rc::Rc<dyn Fn(PathBuf, &mut Window, &mut App)>,
    pub on_exit: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
}

/// Renders the multi-image & video gallery manager inside DirectLook's fixed frame.
pub fn render_gallery(
    items: &[PathBuf],
    current: &Path,
    filter: GalleryFilter,
    orient_filter: OrientationFilter,
    aspect: CardAspect,
    tile_px: f32,
    viewport_w: f32,
    dims: &mut HashMap<String, (u32, u32)>,
    images: &Entity<ImageCache>,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    actions: GalleryActions,
) -> AnyElement {
    let total_all = items.len();
    let total_img = items.iter().filter(|p| nav::is_image(p)).count();
    let total_vid = items.iter().filter(|p| nav::is_video(p)).count();
    let type_matched: Vec<&PathBuf> = items
        .iter()
        .filter(|path| match filter {
            GalleryFilter::All => true,
            GalleryFilter::Images => nav::is_image(path),
            GalleryFilter::Videos => nav::is_video(path),
        })
        .collect();
    let total_land = type_matched.iter().filter(|p| dims.get(&dim_key(p)).is_some_and(|&d| orient_of(d) == MediaOrient::Landscape)).count();
    let total_port = type_matched.iter().filter(|p| dims.get(&dim_key(p)).is_some_and(|&d| orient_of(d) == MediaOrient::Portrait)).count();

    let filtered: Vec<&PathBuf> = items
        .iter()
        .filter(|path| matches_filters(path, filter, orient_filter, dims))
        .collect();

    let accent = p.accent;
    let pill_btn = |id: &'static str, label: String, active: bool| {
        let fg: Hsla = if active { white().into() } else { rgb(0xd8d8d8).into() };
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded(px(6.))
            .text_xs()
            .cursor_pointer()
            .bg(if active { accent } else { hsla(0., 0., 1., 0.08) })
            .text_color(fg)
            .hover(|s| s.opacity(0.9))
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };

    let tab_btn = |id: &'static str, label: String, active: bool, target: GalleryFilter| {
        let cb = actions.on_filter.clone();
        pill_btn(id, label, active).on_click(move |_, _, cx| cb(target, cx))
    };
    let orient_btn = |id: &'static str, label: String, active: bool, target: OrientationFilter| {
        let cb = actions.on_orient.clone();
        pill_btn(id, label, active).on_click(move |_, _, cx| cb(target, cx))
    };
    let aspect_btn = |id: &'static str, label: String, active: bool, target: CardAspect| {
        let cb = actions.on_aspect.clone();
        pill_btn(id, label, active).on_click(move |_, _, cx| cb(target, cx))
    };
    let zoom_btn = |id: &'static str, icon: L, bigger: bool| {
        let cb = actions.on_zoom.clone();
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
            .on_click(move |_, _, cx| cb(bigger, cx))
    };

    let sep = || div().w(px(1.)).h(px(18.)).mx_0p5().bg(hsla(0., 0., 1., 0.14));

    let header = h_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_1p5()
        .flex_wrap()
        .items_center()
        .bg(rgb(0x181818))
        .border_b_1()
        .border_color(hsla(0., 0., 1., 0.10))
        .child(tab_btn("gal-all", format!("Tất cả ({total_all})"), filter == GalleryFilter::All, GalleryFilter::All))
        .child(tab_btn("gal-img", format!("Ảnh ({total_img})"), filter == GalleryFilter::Images, GalleryFilter::Images))
        .child(tab_btn("gal-vid", format!("Video ({total_vid})"), filter == GalleryFilter::Videos, GalleryFilter::Videos))
        .child(sep())
        .child(orient_btn("gal-o-any", "Mọi hướng".into(), orient_filter == OrientationFilter::Any, OrientationFilter::Any))
        .child(orient_btn("gal-o-land", format!("Ngang ({total_land})"), orient_filter == OrientationFilter::Landscape, OrientationFilter::Landscape))
        .child(orient_btn("gal-o-port", format!("Dọc ({total_port})"), orient_filter == OrientationFilter::Portrait, OrientationFilter::Portrait))
        .child(sep())
        .child(div().text_xs().text_color(rgb(0x9a9a9a)).child("Khung:"))
        .child(aspect_btn("gal-a-auto", "Tự động".into(), aspect == CardAspect::Auto, CardAspect::Auto))
        .child(aspect_btn("gal-a-land", "16:9".into(), aspect == CardAspect::Landscape, CardAspect::Landscape))
        .child(aspect_btn("gal-a-sq", "1:1".into(), aspect == CardAspect::Square, CardAspect::Square))
        .child(aspect_btn("gal-a-port", "9:16".into(), aspect == CardAspect::Portrait, CardAspect::Portrait))
        .child(div().flex_1())
        .child(zoom_btn("gal-smaller", L::Minus, false))
        .child(zoom_btn("gal-bigger", L::Plus, true))
        .child({
            let on_exit = actions.on_exit.clone();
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
    let card_w = ((avail_w - 12.0 * (cols.saturating_sub(1)) as f32) / cols as f32).floor().max(112.0);
    let img_h = card_image_height(card_w, aspect, orient_filter);
    let scale = window.scale_factor();
    let thumb_px = ((card_w.max(img_h) * scale).round() as u32).clamp(160, 512);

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
                if let Some(im) = &thumb {
                    let s = im.size(0);
                    let (tw, th) = (s.width.0 as u32, s.height.0 as u32);
                    if tw > 0 && th > 0 {
                        dims.entry(dim_key(path)).or_insert((tw, th));
                    }
                }
                let orient_tag = dims.get(&dim_key(path)).map(|&d| match orient_of(d) {
                    MediaOrient::Portrait => ("Dọc", true),
                    MediaOrient::Landscape => ("Ngang", false),
                });
                let open_path = (*path).clone();
                let pin_path = (*path).clone();
                let copy_path = (*path).clone();
                let trash_path = (*path).clone();
                let on_open_card = actions.on_open.clone();
                let on_open_pin = actions.on_open.clone();
                let on_trash_card = actions.on_trash.clone();

                let mini_btn = |id: (&'static str, usize), icon: L, tip: &'static str, danger: bool| {
                    div()
                        .id(id)
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .bg(hsla(0., 0., 0., 0.65))
                        .hover(move |s| s.bg(if danger { rgb(0xc93636).into() } else { accent }))
                        .text_color(white())
                        .cursor_pointer()
                        .child(Icon::new(icon).size(px(11.)))
                        .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                };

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
                    .child(
                        h_flex()
                            .absolute()
                            .left(px(6.))
                            .bottom(px(6.))
                            .gap_1()
                            .items_center()
                            .when(is_vid || !ext.is_empty(), |d| {
                                d.child(
                                    h_flex()
                                        .px_1p5()
                                        .py_0p5()
                                        .gap_1()
                                        .items_center()
                                        .rounded(px(4.))
                                        .bg(hsla(0., 0., 0., 0.76))
                                        .text_color(white())
                                        .text_xs()
                                        .when(is_vid, |b| b.child(Icon::new(L::Play).size(px(10.))))
                                        .child(if ext.is_empty() { "VIDEO".to_string() } else { ext.clone() }),
                                )
                            })
                            .when_some(orient_tag, |d, (tag, is_port)| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(if is_port { accent.opacity(0.85) } else { hsla(0., 0., 0., 0.70) })
                                        .text_color(white())
                                        .text_xs()
                                        .child(tag),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .absolute()
                            .top(px(6.))
                            .right(px(6.))
                            .gap_1()
                            .child(
                                mini_btn(("gal-pin", idx), L::Pin, "Mở cửa sổ song song (Shift+Click)", false)
                                    .on_click(move |_, window, cx| on_open_pin(pin_path.clone(), true, window, cx)),
                            )
                            .child(
                                mini_btn(("gal-copy", idx), L::Copy, "Sao chép đường dẫn", false).on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_path.to_string_lossy().into_owned()));
                                }),
                            )
                            .child(
                                mini_btn(("gal-del", idx), L::Trash, "Xóa vào Thùng rác", true)
                                    .on_click(move |_, window, cx| on_trash_card(trash_path.clone(), window, cx)),
                            ),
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
                    .child({
                        let (stem, ext_dot) = split_gallery_name(&name);
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .items_center()
                            .text_xs()
                            .text_color(name_col)
                            .whitespace_nowrap()
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(stem.to_string()))
                            .when(!ext_dot.is_empty(), |d| d.child(div().flex_shrink_0().child(ext_dot.to_string())))
                    })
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

    let on_zoom_wheel = actions.on_zoom.clone();
    v_flex()
        .id("look-gallery-root")
        .size_full()
        .bg(rgb(0x141414))
        .on_scroll(move |ev: &ScrollEvent, _, cx| {
            if !ev.modifiers.control {
                return;
            }
            let dy = match ev.delta {
                ScrollDelta::Pixels(p) => f32::from(p.y),
                ScrollDelta::Lines(l) => l.y,
            };
            if dy != 0.0 {
                on_zoom_wheel(dy > 0.0, cx);
            }
        })
        .child(header)
        .child(div().id("look-gallery-scroll").flex_1().min_h_0().overflow_y_scroll().child(rows_box))
        .into_any_element()
}

/// Compact bottom filmstrip shown in Single View for BOTH images AND videos, synced with filters.
pub fn render_filmstrip(
    items: &[PathBuf],
    current: &Path,
    filter_badge: Option<String>,
    images: &Entity<ImageCache>,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
    on_pick: impl Fn(PathBuf, &mut Window, &mut App) + Clone + 'static,
    on_step: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
    on_clear_filter: impl Fn(&mut App) + Clone + 'static,
    on_open_gallery: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let n = items.len();
    let cur_idx = items.iter().position(|it| same_path(it, current)).unwrap_or(0);
    // Show up to 15 thumbnails centered on the active item so rendering is always O(1) fast.
    let window_n = 15usize;
    let half = window_n / 2;
    let start = cur_idx.saturating_sub(half).min(n.saturating_sub(window_n));
    let end = (start + window_n).min(n);
    let accent = p.accent;
    let thumb_px = ((76.0 * window.scale_factor()).round() as u32).clamp(96, 160);

    let mut strip = h_flex()
        .id("look-filmstrip")
        .w_full()
        .h(px(64.))
        .px_3()
        .gap_1p5()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.78))
        .border_t_1()
        .border_color(hsla(0., 0., 1., 0.12))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(move |ev: &ScrollEvent, window, cx| {
            let dy = match ev.delta {
                ScrollDelta::Pixels(p) => f32::from(p.y),
                ScrollDelta::Lines(l) => l.y,
            };
            if dy != 0.0 {
                on_step(dy < 0.0, window, cx);
            }
        });

    if let Some(badge) = filter_badge {
        strip = strip.child(
            div()
                .id("strip-filter-reset")
                .mr_1()
                .px_2()
                .h(px(28.))
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(6.))
                .bg(accent.opacity(0.85))
                .hover(|s| s.opacity(0.9))
                .text_color(white())
                .text_xs()
                .cursor_pointer()
                .child(badge)
                .child("×")
                .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Bỏ lọc để xem tất cả").build(w, cx))
                .on_click(move |_, _, cx| on_clear_filter(cx)),
        );
    }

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
                .bg(rgb(0x161616))
                .border_2()
                .border_color(if active { accent } else { hsla(0., 0., 1., 0.14) })
                .hover(|s| s.border_color(white()))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .map(|d| match thumb {
                    Some(im) => d.child(gpui_kit::img(im).size_full().object_fit(ObjectFit::Contain)),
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
                            .bg(accent.opacity(0.9))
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
            .px_2p5()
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use super::{CardAspect, GalleryFilter, OrientationFilter, TILE_STEPS, card_image_height, dim_key, matches_filters, step_tile_px};

    #[test]
    fn auto_aspect_adapts_card_height_for_portrait_and_landscape() {
        let port_h = card_image_height(200.0, CardAspect::Auto, OrientationFilter::Portrait);
        let land_h = card_image_height(200.0, CardAspect::Auto, OrientationFilter::Landscape);
        let any_h = card_image_height(200.0, CardAspect::Auto, OrientationFilter::Any);
        assert!(port_h > any_h && any_h > land_h, "{port_h} > {any_h} > {land_h}");
        assert!(card_image_height(200.0, CardAspect::Portrait, OrientationFilter::Any) > card_image_height(200.0, CardAspect::Square, OrientationFilter::Any));
        assert!(card_image_height(200.0, CardAspect::Square, OrientationFilter::Any) > card_image_height(200.0, CardAspect::Landscape, OrientationFilter::Any));
    }

    #[test]
    fn filters_match_type_and_orientation_together() {
        let mut dims = HashMap::new();
        let p_img = Path::new(r"C:\m\port.jpg");
        let l_vid = Path::new(r"C:\m\land.mp4");
        let p_vid = Path::new(r"C:\m\reel.mp4");
        dims.insert(dim_key(p_img), (1080, 1920));
        dims.insert(dim_key(l_vid), (1920, 1080));
        dims.insert(dim_key(p_vid), (1080, 1920));
        assert!(matches_filters(p_vid, GalleryFilter::Videos, OrientationFilter::Portrait, &dims));
        assert!(!matches_filters(l_vid, GalleryFilter::Videos, OrientationFilter::Portrait, &dims));
        assert!(matches_filters(l_vid, GalleryFilter::Videos, OrientationFilter::Landscape, &dims));
        assert!(matches_filters(p_img, GalleryFilter::Images, OrientationFilter::Portrait, &dims));
        assert!(!matches_filters(p_img, GalleryFilter::Videos, OrientationFilter::Any, &dims));
    }

    #[test]
    fn tile_zoom_steps_cover_all_six_sizes() {
        let mut s = TILE_STEPS[0];
        for expected in &TILE_STEPS[1..] {
            s = step_tile_px(s, true);
            assert_eq!(s, *expected);
        }
        assert_eq!(step_tile_px(s, true), TILE_STEPS[TILE_STEPS.len() - 1]);
        assert_eq!(step_tile_px(TILE_STEPS[0], false), TILE_STEPS[0]);
    }

    #[test]
    fn split_gallery_name_keeps_extension_intact() {
        assert_eq!(
            super::split_gallery_name("LUAN GROUP — luangroup.asia copy (9x16).mp4"),
            ("LUAN GROUP — luangroup.asia copy (9x16)", ".mp4")
        );
        assert_eq!(super::split_gallery_name("banner.webp"), ("banner", ".webp"));
        assert_eq!(super::split_gallery_name("noext"), ("noext", ""));
    }
}
