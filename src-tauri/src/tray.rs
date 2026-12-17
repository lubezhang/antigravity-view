//! Native macOS Menu Bar / Tray Icon with crisp @2x `tiny-skia` rendering:
//! Antigravity brand logo + concentric dual quota rings (inner = 5h window, outer = weekly window),
//! dynamic dark/light menu bar adaptation, popover positioning, macOS Vibrancy, and context menu.

use std::sync::Arc;

use antigravity_core::domain::QuotaProjection;
use antigravity_core::models::{Account, AppConfig};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tauri_plugin_positioner::{Position, WindowExt};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::events::{emit_event, EVENT_UPDATER_OPEN_DIALOG};
use crate::state::AppState;
use crate::updater::UpdaterOpenDialogEvent;

pub const TRAY_ID: &str = "main-tray";
const MENU_ID_OPEN_MAIN: &str = "tray_open_main";
const MENU_ID_REFRESH_ALL: &str = "tray_refresh_all";
const MENU_ID_CHECK_UPDATE: &str = "tray_check_update";
const MENU_ID_QUIT: &str = "tray_quit";

// @2x Retina dimensions (logical height = 18pt -> 36px, exact 2:1 pixel match with tray-icon)
const ICON_SIZE: u32 = 36;
const DUAL_RING_ICON_W: u32 = 64; // 32pt @2x (left logo + right concentric dual rings)

/// Apply native macOS popover vibrancy to the `tray-popover` window if present.
pub fn apply_popover_vibrancy(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        if let Some(popover) = app.get_webview_window("tray-popover") {
            let _ = window_vibrancy::apply_vibrancy(
                &popover,
                window_vibrancy::NSVisualEffectMaterial::Popover,
                None,
                Some(14.0),
            );
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
    }
}

/// Show and focus the main application window.
pub fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// Hide the tray popover window if visible.
pub fn hide_tray_popover(app: &AppHandle) {
    if let Some(popover) = app.get_webview_window("tray-popover") {
        let _ = popover.hide();
    }
}

/// Toggle the `tray-popover` window anchored right beneath (macOS) or above (Windows) the tray icon.
pub fn toggle_tray_popover(app: &AppHandle) {
    let Some(popover) = app.get_webview_window("tray-popover") else {
        show_main_window(app);
        return;
    };

    if popover.is_visible().unwrap_or(false) {
        let _ = popover.hide();
    } else {
        #[cfg(target_os = "windows")]
        if popover.move_window(Position::TrayCenter).is_err() {
            let _ = popover.move_window(Position::BottomRight);
        }
        #[cfg(not(target_os = "windows"))]
        if popover.move_window(Position::TrayBottomCenter).is_err() {
            let _ = popover.move_window(Position::TrayCenter);
        }
        let _ = popover.show();
        let _ = popover.set_focus();
    }
}

/// Build and register the native tray icon (`id = "main-tray"`), context menu, and click handlers.
pub fn setup_tray(app: &AppHandle) -> Result<(), String> {
    apply_popover_vibrancy(app);

    let open_main = MenuItem::with_id(app, MENU_ID_OPEN_MAIN, "主窗口", true, None::<&str>)
        .map_err(|e| format!("create tray menu item failed: {e}"))?;
    let refresh_all =
        MenuItem::with_id(app, MENU_ID_REFRESH_ALL, "刷新全部配额", true, None::<&str>)
            .map_err(|e| format!("create tray menu item failed: {e}"))?;
    let check_update =
        MenuItem::with_id(app, MENU_ID_CHECK_UPDATE, "检查更新", true, None::<&str>)
            .map_err(|e| format!("create tray menu item failed: {e}"))?;
    let sep = PredefinedMenuItem::separator(app)
        .map_err(|e| format!("create tray separator failed: {e}"))?;
    let quit = MenuItem::with_id(app, MENU_ID_QUIT, "退出 Antigravity View", true, None::<&str>)
        .map_err(|e| format!("create tray menu item failed: {e}"))?;

    let menu = Menu::with_items(app, &[&open_main, &refresh_all, &check_update, &sep, &quit])
        .map_err(|e| format!("build tray menu failed: {e}"))?;

    let initial_state = app.try_state::<Arc<AppState>>();
    let (initial_cfg, initial_cur) = if let Some(st) = initial_state {
        (st.config_store.load(), st.current_account())
    } else {
        (AppConfig::default(), None)
    };

    #[cfg(target_os = "macos")]
    let (initial_img, is_template) = (render_brand_template_icon(), true);
    #[cfg(not(target_os = "macos"))]
    let (initial_img, is_template) = render_tray_pixmap(&initial_cfg, initial_cur.as_ref());

    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(initial_img)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip(format_tray_tooltip(&initial_cfg, initial_cur.as_ref()));

    #[cfg(target_os = "macos")]
    {
        builder = builder.icon_as_template(is_template);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = is_template;
    }

    builder
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_ID_OPEN_MAIN => {
                hide_tray_popover(app);
                show_main_window(app);
            }
            MENU_ID_REFRESH_ALL => {
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    let st = Arc::clone(state.inner());
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = st.refresh_all_quotas_flow(&handle).await;
                    });
                }
            }
            MENU_ID_CHECK_UPDATE => {
                hide_tray_popover(app);
                show_main_window(app);
                emit_event(
                    app,
                    EVENT_UPDATER_OPEN_DIALOG,
                    &UpdaterOpenDialogEvent {
                        source: "menu".to_string(),
                    },
                );
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    let st = Arc::clone(state.inner());
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = st.updater.check_for_updates(&handle, true).await;
                    });
                }
            }
            MENU_ID_QUIT => {
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    state.mark_quitting();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            let app = tray.app_handle();
            tauri_plugin_positioner::on_tray_event(app, &event);
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_tray_popover(app);
            }
        })
        .build(app)
        .map_err(|e| format!("build tray icon failed: {e}"))?;

    #[cfg(target_os = "macos")]
    refresh_tray_icon(app, &initial_cfg, initial_cur.as_ref());

    Ok(())
}

/// Re-render the tray icon image & tooltip from the latest config and current account.
pub fn refresh_tray_icon(app: &AppHandle, config: &AppConfig, current_account: Option<&Account>) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    #[cfg(target_os = "macos")]
    {
        macos_tray::apply_native_presentation(&tray, config, current_account);
    }

    #[cfg(not(target_os = "macos"))]
    {
        let (img, _is_template) = render_tray_pixmap(config, current_account);
        let _ = tray.set_icon(Some(img));
    }

    let tooltip = format_tray_tooltip(config, current_account);
    let _ = tray.set_tooltip(Some(tooltip));
}

fn format_tray_tooltip(config: &AppConfig, current_account: Option<&Account>) -> String {
    let base = match current_account {
        Some(acc) => format!("Antigravity View · {}", acc.email),
        None => "Antigravity View".to_string(),
    };
    if !config.menu_bar_quota_enabled {
        return base;
    }
    let quotas = extract_dual_ring_quotas(current_account);
    let mut parts = Vec::new();
    if let Some(p5) = quotas.five_hour {
        parts.push(format!("5h {p5}%"));
    }
    if let Some(pw) = quotas.weekly {
        parts.push(format!("周 {pw}%"));
    }
    if parts.is_empty() {
        base
    } else {
        format!("{base} ({})", parts.join(" · "))
    }
}

// MARK: - Dual-Ring Quota Extraction (Inner = 5h, Outer = Weekly)

struct DualRingQuotas {
    /// Inner ring: 5-hour quota window (0..=100).
    five_hour: Option<i32>,
    /// Outer ring: Weekly quota window (0..=100).
    weekly: Option<i32>,
}

impl DualRingQuotas {
    fn has_any(&self) -> bool {
        self.five_hour.is_some() || self.weekly.is_some()
    }
}

fn is_weekly_period(period: &str) -> bool {
    let p = period.to_ascii_lowercase();
    p.contains("week") || p == "7d"
}

fn compute_overall_quota_percent(account: Option<&Account>) -> Option<i32> {
    let raw_q = account?.quota.as_ref()?;
    let q = QuotaProjection::effective_now(raw_q);
    let windows: Vec<_> = q
        .quota_summary_groups
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .flat_map(|g| g.windows.iter())
        .collect();
    if !windows.is_empty() {
        let sum: i32 = windows.iter().map(|w| w.percentage).sum();
        return Some(sum / windows.len() as i32);
    }
    if !q.models.is_empty() {
        let sum: i32 = q.models.iter().map(|m| m.percentage).sum();
        return Some(sum / q.models.len() as i32);
    }
    None
}

fn extract_dual_ring_quotas(account: Option<&Account>) -> DualRingQuotas {
    let Some(acc) = account else {
        return DualRingQuotas {
            five_hour: None,
            weekly: None,
        };
    };
    let Some(raw_q) = acc.quota.as_ref() else {
        return DualRingQuotas {
            five_hour: None,
            weekly: None,
        };
    };

    let q = QuotaProjection::effective_now(raw_q);
    let windows: Vec<_> = q
        .quota_summary_groups
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .flat_map(|g| g.windows.iter())
        .collect();

    let find_win = |pred: &dyn Fn(&str, &str) -> bool| {
        windows
            .iter()
            .copied()
            .find(|w| pred(&w.id.to_ascii_lowercase(), &w.period.to_ascii_lowercase()))
    };

    let short_5h = find_win(&|id, p| id.contains("gemini") && p == "5h")
        .or_else(|| find_win(&|id, p| id.contains("claude") && p == "5h"))
        .or_else(|| find_win(&|_id, p| p == "5h"))
        .map(|w| w.percentage);

    let weekly = find_win(&|id, p| id.contains("gemini") && is_weekly_period(p))
        .or_else(|| find_win(&|id, p| id.contains("claude") && is_weekly_period(p)))
        .or_else(|| find_win(&|_id, p| is_weekly_period(p)))
        .map(|w| w.percentage);

    if short_5h.is_some() || weekly.is_some() {
        DualRingQuotas {
            five_hour: short_5h,
            weekly,
        }
    } else {
        // Fallback when only model percentages exist
        let overall = compute_overall_quota_percent(account);
        DualRingQuotas {
            five_hour: overall,
            weekly: None,
        }
    }
}

fn status_rgba_for_theme(pct: i32, dark: bool) -> [u8; 4] {
    if dark {
        if pct <= 30 {
            [255, 94, 87, 255] // Bright Coral Red #FF5E57
        } else if pct <= 60 {
            [255, 179, 64, 255] // Bright Amber #FFB340
        } else {
            [62, 224, 116, 255] // Bright Emerald #3EE074
        }
    } else if pct <= 30 {
        [220, 20, 34, 255] // Deep Crimson #DC1422
    } else if pct <= 60 {
        [199, 93, 0, 255] // Deep Amber #C75D00
    } else {
        [22, 150, 68, 255] // Deep Emerald #169644
    }
}

/// Pure 36x36 (@2x for 18pt) monochrome brand template icon (used when quota display is off or no data).
fn render_brand_template_icon() -> Image<'static> {
    let mut pixmap = Pixmap::new(ICON_SIZE, ICON_SIZE).expect("36x36 pixmap");
    draw_brand_icon(&mut pixmap, 0.0, 0.0, ICON_SIZE as f32, [0, 0, 0, 255]);
    let rgba = unpremultiply_rgba(pixmap.data());
    Image::new_owned(rgba, ICON_SIZE, ICON_SIZE)
}

/// Draw a single circular progress ring (background track + clockwise arc from 12 o'clock).
fn draw_quota_ring(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    track_width: f32,
    arc_width: f32,
    percent: Option<i32>,
    dark: bool,
) {
    // 1. Subtle 360-degree reference track so remaining fraction is immediately legible
    let track_rgba: [u8; 4] = if dark {
        [255, 255, 255, 52]
    } else {
        [0, 0, 0, 38]
    };
    if let Some(circle) = PathBuilder::from_circle(cx, cy, radius) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(
            track_rgba[0],
            track_rgba[1],
            track_rgba[2],
            track_rgba[3],
        ));
        paint.anti_alias = true;
        let stroke = Stroke {
            width: track_width,
            ..Stroke::default()
        };
        pixmap.stroke_path(&circle, &paint, &stroke, Transform::identity(), None);
    }

    let Some(raw_pct) = percent else {
        return;
    };
    let clamped = raw_pct.clamp(0, 100);
    let arc_rgba = status_rgba_for_theme(clamped, dark);
    let mut arc_paint = Paint::default();
    arc_paint.set_color(Color::from_rgba8(
        arc_rgba[0],
        arc_rgba[1],
        arc_rgba[2],
        arc_rgba[3],
    ));
    arc_paint.anti_alias = true;

    if clamped == 0 {
        // Crisp red alert dot at 12 o'clock so 0% is clearly depleted (distinct from no-data)
        if let Some(dot) = PathBuilder::from_circle(cx, cy - radius, arc_width * 0.56) {
            pixmap.fill_path(&dot, &arc_paint, FillRule::Winding, Transform::identity(), None);
        }
    } else if clamped >= 100 {
        if let Some(full) = PathBuilder::from_circle(cx, cy, radius) {
            let stroke = Stroke {
                width: arc_width,
                ..Stroke::default()
            };
            pixmap.stroke_path(&full, &arc_paint, &stroke, Transform::identity(), None);
        }
    } else {
        let start_angle = -std::f32::consts::FRAC_PI_2;
        let sweep = (clamped as f32 / 100.0) * std::f32::consts::TAU;
        let steps = ((sweep.to_degrees() / 4.0).ceil() as usize).clamp(4, 90);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let angle = start_angle + sweep * t;
            let x = cx + radius * angle.cos();
            let y = cy + radius * angle.sin();
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if let Some(path) = pb.finish() {
            let stroke = Stroke {
                width: arc_width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &arc_paint, &stroke, Transform::identity(), None);
        }
    }
}

/// 64x36 (@2x for 32x18pt) status bar icon:
/// Left = crisp Antigravity brand 'A' logo; Right = concentric dual rings (inner = 5h, outer = weekly).
fn render_logo_and_dual_rings_icon(quotas: &DualRingQuotas, dark: bool) -> Image<'static> {
    let mut pixmap = Pixmap::new(DUAL_RING_ICON_W, ICON_SIZE).expect("64x36 pixmap");

    // 1. Left: crisp Antigravity brand logo (centered around x=13, y=18)
    let logo_rgba: [u8; 4] = if dark {
        [245, 245, 248, 250]
    } else {
        [26, 26, 28, 242]
    };
    draw_brand_icon(&mut pixmap, -4.0, 0.5, 35.0, logo_rgba);

    // 2. Right: concentric dual rings (center x=46, y=18)
    //    Outer ring (Weekly): r=14.4, stroke=3.8 -> outer edge 16.3, inner edge 12.5
    //    Air gap: 2.8px (1.4pt)
    //    Inner ring (5h):     r=7.8,  stroke=3.8 -> outer edge 9.7,  inner hole diam 11.8
    let ring_cx = 46.0f32;
    let ring_cy = 18.0f32;

    // Outer ring: Weekly quota
    draw_quota_ring(
        &mut pixmap,
        ring_cx,
        ring_cy,
        14.4,
        3.3,
        3.8,
        quotas.weekly,
        dark,
    );

    // Inner ring: 5-hour quota
    draw_quota_ring(
        &mut pixmap,
        ring_cx,
        ring_cy,
        7.8,
        3.3,
        3.8,
        quotas.five_hour,
        dark,
    );

    let rgba = unpremultiply_rgba(pixmap.data());
    Image::new_owned(rgba, DUAL_RING_ICON_W, ICON_SIZE)
}

// MARK: - Native macOS Menu Bar Presenter

#[cfg(target_os = "macos")]
mod macos_tray {
    use objc2_app_kit::{
        NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSCellImagePosition, NSStatusBarButton,
    };
    use objc2_foundation::{MainThreadMarker, NSArray, NSAttributedString};

    use super::{
        extract_dual_ring_quotas, render_brand_template_icon, render_logo_and_dual_rings_icon,
    };
    use antigravity_core::models::{Account, AppConfig};

    pub(super) fn apply_native_presentation<R: tauri::Runtime>(
        tray: &tauri::tray::TrayIcon<R>,
        config: &AppConfig,
        current_account: Option<&Account>,
    ) {
        let clear_title = || {
            let _ = tray.set_title(Some(""));
            let _ = tray.with_inner_tray_icon(|inner| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                if let Some(status_item) = inner.ns_status_item() {
                    if let Some(button) = status_item.button(mtm) {
                        let empty = NSAttributedString::new();
                        button.setAttributedTitle(&empty);
                        button.setImagePosition(NSCellImagePosition::ImageOnly);
                        sync_button_hit_target(&button);
                    }
                }
            });
        };

        if !config.menu_bar_quota_enabled {
            let _ = tray.set_icon_with_as_template(Some(render_brand_template_icon()), true);
            clear_title();
            return;
        }

        let quotas = extract_dual_ring_quotas(current_account);
        if !quotas.has_any() {
            let _ = tray.set_icon_with_as_template(Some(render_brand_template_icon()), true);
            clear_title();
            return;
        }

        // Probe live menu bar appearance so logo & ring colors match dark/light wallpaper.
        let dark = tray
            .with_inner_tray_icon(|inner| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return true;
                };
                inner
                    .ns_status_item()
                    .and_then(|item| item.button(mtm))
                    .map(|btn| is_dark_menu_bar(&btn))
                    .unwrap_or(true)
            })
            .unwrap_or(true);

        let img = render_logo_and_dual_rings_icon(&quotas, dark);
        let _ = tray.set_icon_with_as_template(Some(img), false);
        clear_title();
    }

    fn is_dark_menu_bar(button: &NSStatusBarButton) -> bool {
        let appearance = button.effectiveAppearance();
        let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
        if let Some(best) = appearance.bestMatchFromAppearancesWithNames(&names) {
            return best.to_string().contains("Dark");
        }
        appearance.name().to_string().contains("Dark")
    }

    /// Keep tray-icon's internal click-capturing `TaoTrayTarget` subview sized to the updated button frame.
    fn sync_button_hit_target(button: &NSStatusBarButton) {
        button.layoutSubtreeIfNeeded();
        let bounds = button.bounds();
        for subview in button.subviews() {
            subview.setFrame(bounds);
        }
        objc2_app_kit::NSView::setNeedsDisplay(button, true);
    }
}

// MARK: - Non-macOS Tray Renderer (Windows / Linux)

#[cfg(not(target_os = "macos"))]
fn render_tray_pixmap(config: &AppConfig, current_account: Option<&Account>) -> (Image<'static>, bool) {
    // Windows system tray expects a crisp square icon; quota details are surfaced in tooltip & popover.
    let square_icon_only = cfg!(target_os = "windows") || !config.menu_bar_quota_enabled;
    if square_icon_only {
        let mut pixmap = Pixmap::new(ICON_SIZE, ICON_SIZE).expect("36x36 pixmap");
        draw_brand_icon(&mut pixmap, 0.0, 0.0, ICON_SIZE as f32, [245, 245, 247, 255]);
        let rgba = unpremultiply_rgba(pixmap.data());
        return (Image::new_owned(rgba, ICON_SIZE, ICON_SIZE), true);
    }

    let quotas = extract_dual_ring_quotas(current_account);
    if !quotas.has_any() {
        return (render_brand_template_icon(), true);
    }
    (render_logo_and_dual_rings_icon(&quotas, true), false)
}

/// Draw crisp Antigravity vector brand glyph (ascending apex chevron + orbital arc + dot) into `pixmap`.
fn draw_brand_icon(pixmap: &mut Pixmap, ox: f32, oy: f32, size: f32, rgba: [u8; 4]) {
    let s = size / 36.0;
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
    paint.anti_alias = true;

    let stroke = Stroke {
        width: 3.1 * s,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    // Ascending 'A' apex chevron
    let mut pb = PathBuilder::new();
    pb.move_to(ox + 8.0 * s, oy + 28.5 * s);
    pb.line_to(ox + 18.0 * s, oy + 7.5 * s);
    pb.line_to(ox + 28.0 * s, oy + 28.5 * s);
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    // Floating orbital crossbar arc (anti-gravity signature)
    let mut arc = PathBuilder::new();
    arc.move_to(ox + 11.0 * s, oy + 22.0 * s);
    arc.quad_to(ox + 18.0 * s, oy + 17.0 * s, ox + 25.0 * s, oy + 22.0 * s);
    if let Some(path) = arc.finish() {
        let thin_stroke = Stroke {
            width: 2.5 * s,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &thin_stroke, Transform::identity(), None);
    }

    // Center levitation dot
    if let Some(dot) = PathBuilder::from_circle(ox + 18.0 * s, oy + 26.8 * s, 2.3 * s) {
        pixmap.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

/// Convert premultiplied tiny-skia buffer into straight RGBA required by `tauri::image::Image`.
fn unpremultiply_rgba(premul: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(premul.len());
    for chunk in premul.chunks_exact(4) {
        let a = chunk[3];
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(chunk);
        } else {
            let af = a as f32 / 255.0;
            let r = ((chunk[0] as f32 / af).min(255.0)).round() as u8;
            let g = ((chunk[1] as f32 / af).min(255.0)).round() as u8;
            let b = ((chunk[2] as f32 / af).min(255.0)).round() as u8;
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    out
}
