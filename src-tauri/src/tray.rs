//! Native macOS Menu Bar / Tray Icon with dynamic `tiny-skia` + `ab_glyph` quota rendering
//! (with crisp 5x7 pixel-bitmap font fallback so rendering NEVER panics), popover positioning,
//! macOS Vibrancy, and fallback context menu.

use std::sync::{Arc, OnceLock};

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use antigravity_core::domain::QuotaProjection;
use antigravity_core::models::{Account, AppConfig, MenuBarQuotaLayout};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tauri_plugin_positioner::{Position, WindowExt};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::state::AppState;

pub const TRAY_ID: &str = "main-tray";
const MENU_ID_OPEN_MAIN: &str = "tray_open_main";
const MENU_ID_REFRESH_ALL: &str = "tray_refresh_all";
const MENU_ID_QUIT: &str = "tray_quit";

// @2x Retina dimensions (logical height = 22pt -> 44px; brand icon = 18pt -> 36px)
const CANVAS_H: u32 = 44;
const ICON_SIZE: u32 = 36;

static LOADED_FONT: OnceLock<Option<FontArc>> = OnceLock::new();

fn load_system_font() -> Option<&'static FontArc> {
    LOADED_FONT
        .get_or_init(|| {
            let candidates = [
                "/System/Library/Fonts/SFNSMono.ttf",
                "/System/Library/Fonts/Monaco.ttf",
                "/System/Library/Fonts/SFCompact.ttf",
                "/System/Library/Fonts/SFNS.ttf",
                "/Library/Fonts/SF-Mono-Medium.otf",
                "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "C:\\Windows\\Fonts\\consolab.ttf",
                "C:\\Windows\\Fonts\\consola.ttf",
            ];
            for path in candidates {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Ok(font) = FontArc::try_from_vec(bytes) {
                        return Some(font);
                    }
                }
            }
            None
        })
        .as_ref()
}

/// Detect whether the macOS menu bar is currently in dark mode.
fn is_dark_appearance() -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
        {
            if output.status.success() {
                let s = String::from_utf8_lossy(&output.stdout);
                return s.trim().eq_ignore_ascii_case("dark");
            }
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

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
    let sep = PredefinedMenuItem::separator(app)
        .map_err(|e| format!("create tray separator failed: {e}"))?;
    let quit = MenuItem::with_id(app, MENU_ID_QUIT, "退出 Antigravity View", true, None::<&str>)
        .map_err(|e| format!("create tray menu item failed: {e}"))?;

    let menu = Menu::with_items(app, &[&open_main, &refresh_all, &sep, &quit])
        .map_err(|e| format!("build tray menu failed: {e}"))?;

    let initial_state = app.try_state::<Arc<AppState>>();
    let (initial_img, is_template) = if let Some(st) = initial_state {
        let cfg = st.config_store.load();
        let cur = st.current_account();
        render_tray_pixmap(&cfg, cur.as_ref())
    } else {
        render_tray_pixmap(&AppConfig::default(), None)
    };

    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(initial_img)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("Antigravity View");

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

    Ok(())
}

/// Re-render the tray icon image & tooltip from the latest config and current account.
pub fn refresh_tray_icon(app: &AppHandle, config: &AppConfig, current_account: Option<&Account>) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let (img, is_template) = render_tray_pixmap(config, current_account);
    let _ = tray.set_icon(Some(img));
    #[cfg(target_os = "macos")]
    {
        let _ = tray.set_icon_as_template(is_template);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = is_template;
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
    let metrics = compute_status_bar_metrics(
        current_account,
        config.menu_bar_quota_layout,
        &config.menu_bar_antigravity_metric,
    );
    let summary: Vec<String> = metrics
        .into_iter()
        .map(|(label, pct)| format!("{label} {}", pct_text(pct)))
        .collect();
    if summary.is_empty() {
        base
    } else {
        format!("{base} ({})", summary.join(" · "))
    }
}

// MARK: - Metric Computation (mirrors MenuBarController.swift)

fn compute_status_bar_metrics(
    account: Option<&Account>,
    layout: MenuBarQuotaLayout,
    metric_filter: &str,
) -> Vec<(String, i32)> {
    let Some(acc) = account else {
        return vec![("AG".to_string(), -1)];
    };
    let Some(raw_q) = acc.quota.as_ref() else {
        return vec![("AG".to_string(), -1)];
    };
    let q = QuotaProjection::effective_now(raw_q);
    let windows: Vec<_> = q
        .quota_summary_groups
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .flat_map(|g| g.windows.iter())
        .collect();

    let filter = metric_filter.trim();
    if !filter.is_empty() {
        if let Some(hit) = windows.iter().find(|w| w.id.eq_ignore_ascii_case(filter)) {
            return vec![(short_label(&hit.id), hit.percentage)];
        }
        if let Some(hit) = q.models.iter().find(|m| m.name.eq_ignore_ascii_case(filter)) {
            return vec![(short_label(&hit.name), hit.percentage)];
        }
    }

    let gem5 = windows.iter().find(|w| w.id.eq_ignore_ascii_case("gemini:5h"));
    let claude5 = windows.iter().find(|w| w.id.eq_ignore_ascii_case("claude:5h"));
    if layout == MenuBarQuotaLayout::Stacked {
        if let (Some(g), Some(c)) = (gem5, claude5) {
            return vec![
                ("G5".to_string(), g.percentage),
                ("C5".to_string(), c.percentage),
            ];
        }
    }

    if let Some(min_win) = windows.iter().min_by_key(|w| w.percentage) {
        return vec![(short_label(&min_win.id), min_win.percentage)];
    }
    if let Some(min_mod) = q.models.iter().min_by_key(|m| m.percentage) {
        return vec![(short_label(&min_mod.name), min_mod.percentage)];
    }
    vec![("AG".to_string(), -1)]
}

fn short_label(id: &str) -> String {
    match id.to_ascii_lowercase().as_str() {
        "gemini:5h" => "G5".to_string(),
        "gemini:weekly" => "GW".to_string(),
        "claude:5h" => "C5".to_string(),
        "claude:weekly" => "CW".to_string(),
        "carbon:weekly" => "CB".to_string(),
        other => other.chars().take(3).collect::<String>().to_ascii_uppercase(),
    }
}

fn status_rgba(pct: i32) -> [u8; 4] {
    if pct < 0 {
        [142, 142, 147, 255] // Gray #8E8E93
    } else if pct <= 30 {
        [255, 59, 48, 255] // Red #FF3B30
    } else if pct <= 60 {
        [255, 149, 0, 255] // Orange #FF9500
    } else {
        [52, 199, 89, 255] // Green #34C759
    }
}

fn pct_text(pct: i32) -> String {
    if pct < 0 {
        "--".to_string()
    } else {
        format!("{pct}%")
    }
}

// MARK: - Dynamic @2x Pixmap Renderer

/// Returns `(Image, is_template)`.
/// `is_template` is `true` only when rendering the pure monochrome icon without colored quota labels.
fn render_tray_pixmap(config: &AppConfig, current_account: Option<&Account>) -> (Image<'static>, bool) {
    let dark = is_dark_appearance();
    let primary_fg: [u8; 4] = if dark {
        [245, 245, 247, 255]
    } else {
        [29, 29, 31, 255]
    };
    let secondary_fg: [u8; 4] = if dark {
        [182, 182, 190, 255]
    } else {
        [98, 98, 106, 255]
    };

    // Windows system tray expects a crisp square icon; quota details are surfaced in tooltip & popover.
    let square_icon_only = cfg!(target_os = "windows") || !config.menu_bar_quota_enabled;

    if square_icon_only {
        let mut pixmap = Pixmap::new(ICON_SIZE, ICON_SIZE).expect("36x36 pixmap");
        draw_brand_icon(&mut pixmap, 0.0, 0.0, ICON_SIZE as f32, primary_fg);
        let rgba = unpremultiply_rgba(pixmap.data());
        return (Image::new_owned(rgba, ICON_SIZE, ICON_SIZE), true);
    }

    let prefix = if config.menu_bar_show_account_prefix {
        current_account
            .map(|acc| {
                let local = acc.email.split('@').next().unwrap_or(&acc.email);
                let p: String = local
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
                    .take(4)
                    .collect();
                if p.is_empty() {
                    String::new()
                } else {
                    format!("{p} ")
                }
            })
            .unwrap_or_default()
    } else {
        String::new()
    };

    let metrics = compute_status_bar_metrics(
        current_account,
        config.menu_bar_quota_layout,
        &config.menu_bar_antigravity_metric,
    );

    let icon_pad_left = 4.0f32;
    let icon_gap = 8.0f32;
    let right_pad = 6.0f32;
    let text_start_x = icon_pad_left + ICON_SIZE as f32 + icon_gap;

    let stacked = config.menu_bar_quota_layout == MenuBarQuotaLayout::Stacked && metrics.len() == 2;

    if stacked {
        let font_size = 18.0f32; // 9pt @2x
        let prefix_w = measure_text(&prefix, font_size);
        let (ref l1, p1) = metrics[0];
        let (ref l2, p2) = metrics[1];
        let v1 = pct_text(p1);
        let v2 = pct_text(p2);

        let label_w = measure_text(l1, font_size).max(measure_text(l2, font_size));
        let val_w = measure_text("100%", font_size)
            .max(measure_text(&v1, font_size))
            .max(measure_text(&v2, font_size));
        let col_gap = 6.0f32;

        let total_w = (text_start_x + prefix_w + label_w + col_gap + val_w + right_pad)
            .ceil()
            .max(ICON_SIZE as f32 + 20.0) as u32;
        let mut pixmap = Pixmap::new(total_w, CANVAS_H).unwrap_or_else(|| {
            Pixmap::new(ICON_SIZE, CANVAS_H).expect("fallback pixmap")
        });

        let icon_y = ((CANVAS_H - ICON_SIZE) as f32) * 0.5;
        draw_brand_icon(&mut pixmap, icon_pad_left, icon_y, ICON_SIZE as f32, primary_fg);

        if !prefix.is_empty() {
            draw_text(&mut pixmap, &prefix, text_start_x, 28.0, font_size, primary_fg);
        }

        let label_x = text_start_x + prefix_w;
        let val_right_x = label_x + label_w + col_gap + val_w;

        // Top row
        draw_text(&mut pixmap, l1, label_x, 19.0, font_size, secondary_fg);
        let v1_w = measure_text(&v1, font_size);
        draw_text(&mut pixmap, &v1, val_right_x - v1_w, 19.0, font_size, status_rgba(p1));

        // Bottom row
        draw_text(&mut pixmap, l2, label_x, 38.0, font_size, secondary_fg);
        let v2_w = measure_text(&v2, font_size);
        draw_text(&mut pixmap, &v2, val_right_x - v2_w, 38.0, font_size, status_rgba(p2));

        let rgba = unpremultiply_rgba(pixmap.data());
        (Image::new_owned(rgba, total_w, CANVAS_H), false)
    } else {
        let font_size = 23.0f32; // 11.5pt @2x
        let mut segments: Vec<(String, [u8; 4])> = Vec::new();
        if !prefix.is_empty() {
            segments.push((prefix, primary_fg));
        }
        for (idx, (label, pct)) in metrics.iter().enumerate() {
            if idx > 0 {
                segments.push((" · ".to_string(), secondary_fg));
            }
            segments.push((format!("{label} "), secondary_fg));
            segments.push((pct_text(*pct), status_rgba(*pct)));
        }

        let text_w: f32 = segments
            .iter()
            .map(|(s, _)| measure_text(s, font_size))
            .sum();
        let total_w = (text_start_x + text_w + right_pad)
            .ceil()
            .max(ICON_SIZE as f32 + 20.0) as u32;

        let mut pixmap = Pixmap::new(total_w, CANVAS_H).unwrap_or_else(|| {
            Pixmap::new(ICON_SIZE, CANVAS_H).expect("fallback pixmap")
        });

        let icon_y = ((CANVAS_H - ICON_SIZE) as f32) * 0.5;
        draw_brand_icon(&mut pixmap, icon_pad_left, icon_y, ICON_SIZE as f32, primary_fg);

        let mut cursor_x = text_start_x;
        let baseline_y = 30.0;
        for (seg, color) in segments {
            draw_text(&mut pixmap, &seg, cursor_x, baseline_y, font_size, color);
            cursor_x += measure_text(&seg, font_size);
        }

        let rgba = unpremultiply_rgba(pixmap.data());
        (Image::new_owned(rgba, total_w, CANVAS_H), false)
    }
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

// MARK: - Text Measurement & Rendering (`ab_glyph` + 5x7 Bitmap Fallback)

fn measure_text(text: &str, px_size: f32) -> f32 {
    if let Some(font) = load_system_font() {
        let scaled = font.as_scaled(PxScale::from(px_size));
        let mut width = 0.0f32;
        let mut prev = None;
        for ch in text.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                width += scaled.kern(p, gid);
            }
            width += scaled.h_advance(gid);
            prev = Some(gid);
        }
        width
    } else {
        let scale = (px_size / 8.0).round().max(1.0);
        let advance = 6.0 * scale;
        text.chars().count() as f32 * advance
    }
}

fn draw_text(
    pixmap: &mut Pixmap,
    text: &str,
    start_x: f32,
    baseline_y: f32,
    px_size: f32,
    rgba: [u8; 4],
) {
    if let Some(font) = load_system_font() {
        let scaled = font.as_scaled(PxScale::from(px_size));
        let mut caret_x = start_x;
        let mut prev = None;
        for ch in text.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                caret_x += scaled.kern(p, gid);
            }
            let glyph = gid.with_scale_and_position(
                PxScale::from(px_size),
                ab_glyph::point(caret_x, baseline_y),
            );
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    blend_pixel(pixmap, px, py, rgba, cov);
                });
            }
            caret_x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    } else {
        draw_bitmap_text(pixmap, text, start_x, baseline_y, px_size, rgba);
    }
}

fn blend_pixel(pixmap: &mut Pixmap, x: i32, y: i32, rgba: [u8; 4], coverage: f32) {
    if x < 0 || y < 0 {
        return;
    }
    let ux = x as u32;
    let uy = y as u32;
    if ux >= pixmap.width() || uy >= pixmap.height() {
        return;
    }
    let alpha = ((rgba[3] as f32 / 255.0) * coverage.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if alpha <= 0.002 {
        return;
    }

    let idx = ((uy * pixmap.width() + ux) * 4) as usize;
    let data = pixmap.data_mut();

    // tiny-skia stores premultiplied RGBA
    let sr = (rgba[0] as f32 / 255.0) * alpha;
    let sg = (rgba[1] as f32 / 255.0) * alpha;
    let sb = (rgba[2] as f32 / 255.0) * alpha;

    let dr = data[idx] as f32 / 255.0;
    let dg = data[idx + 1] as f32 / 255.0;
    let db = data[idx + 2] as f32 / 255.0;
    let da = data[idx + 3] as f32 / 255.0;

    let inv = 1.0 - alpha;
    data[idx] = ((sr + dr * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
    data[idx + 1] = ((sg + dg * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
    data[idx + 2] = ((sb + db * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
    data[idx + 3] = ((alpha + da * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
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

/// Crisp built-in 5x7 pixel bitmap font fallback (zero external dependencies, never panics).
fn draw_bitmap_text(
    pixmap: &mut Pixmap,
    text: &str,
    start_x: f32,
    baseline_y: f32,
    px_size: f32,
    rgba: [u8; 4],
) {
    let scale = (px_size / 8.0).round().max(1.0) as i32;
    let top_y = (baseline_y.round() as i32) - 7 * scale;
    let mut cursor_x = start_x.round() as i32;

    for ch in text.chars() {
        let rows = glyph_5x7(ch.to_ascii_uppercase());
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            blend_pixel(
                                pixmap,
                                cursor_x + rx * scale + dx,
                                top_y + (ry as i32) * scale + dy,
                                rgba,
                                1.0,
                            );
                        }
                    }
                }
            }
        }
        cursor_x += 6 * scale;
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '-' | '—' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '·' | '.' => [0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        _ => [0x00; 7],
    }
}
