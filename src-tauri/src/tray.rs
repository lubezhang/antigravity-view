//! Native macOS Menu Bar / Tray Icon with native AppKit `NSAttributedString` quota rendering
//! (SF Pro monospaced digits, dynamic dark/light contrast colors, @2x pixel-aligned template icon),
//! plus cross-platform `tiny-skia` + `ab_glyph` fallback, popover positioning, macOS Vibrancy, and context menu.

use std::sync::Arc;
#[cfg(not(target_os = "macos"))]
use std::sync::OnceLock;

#[cfg(not(target_os = "macos"))]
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

// @2x Retina dimensions (brand icon = 18pt -> 36px, exact 2:1 pixel match with tray-icon's 18pt height)
#[cfg(not(target_os = "macos"))]
const CANVAS_H: u32 = 44;
const ICON_SIZE: u32 = 36;

#[cfg(not(target_os = "macos"))]
static LOADED_FONT: OnceLock<Option<FontArc>> = OnceLock::new();

#[cfg(not(target_os = "macos"))]
fn load_system_font() -> Option<&'static FontArc> {
    LOADED_FONT
        .get_or_init(|| {
            let candidates = [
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

#[cfg(not(target_os = "macos"))]
fn is_dark_appearance() -> bool {
    true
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
        macos_tray::apply_native_title(&tray, config, current_account);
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

#[cfg(not(target_os = "macos"))]
fn status_rgba(pct: i32) -> [u8; 4] {
    if pct < 0 {
        [168, 168, 174, 255]
    } else if pct <= 30 {
        [255, 110, 102, 255] // Bright Coral Red #FF6E66
    } else if pct <= 60 {
        [255, 184, 71, 255] // Bright Amber #FFB847
    } else {
        [71, 224, 122, 255] // Bright Emerald #47E07A
    }
}

fn pct_text(pct: i32) -> String {
    if pct < 0 {
        "--".to_string()
    } else {
        format!("{pct}%")
    }
}

fn extract_account_prefix(config: &AppConfig, current_account: Option<&Account>) -> String {
    if !config.menu_bar_show_account_prefix {
        return String::new();
    }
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
}

/// Pure 36x36 (@2x for 18pt) brand template icon for macOS menu bar.
#[cfg(target_os = "macos")]
fn render_brand_template_icon() -> Image<'static> {
    let mut pixmap = Pixmap::new(ICON_SIZE, ICON_SIZE).expect("36x36 pixmap");
    draw_brand_icon(&mut pixmap, 0.0, 0.0, ICON_SIZE as f32, [0, 0, 0, 255]);
    let rgba = unpremultiply_rgba(pixmap.data());
    Image::new_owned(rgba, ICON_SIZE, ICON_SIZE)
}

// MARK: - Native macOS AppKit `NSAttributedString` Menu Bar Renderer

#[cfg(target_os = "macos")]
mod macos_tray {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::AnyThread;
    use objc2_app_kit::{
        NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSCellImagePosition, NSColor, NSFont, NSFontAttributeName, NSFontWeightMedium,
        NSFontWeightSemibold, NSForegroundColorAttributeName, NSMutableParagraphStyle,
        NSParagraphStyleAttributeName, NSStatusBarButton, NSStringDrawing, NSTextAlignment,
        NSTextTab,
    };
    use objc2_core_foundation::CGFloat;
    use objc2_foundation::{
        MainThreadMarker, NSArray, NSAttributedString, NSAttributedStringKey, NSDictionary,
        NSMutableAttributedString, NSString,
    };

    use super::{compute_status_bar_metrics, extract_account_prefix, pct_text};
    use antigravity_core::models::{Account, AppConfig, MenuBarQuotaLayout};

    pub(super) fn apply_native_title<R: tauri::Runtime>(
        tray: &tauri::tray::TrayIcon<R>,
        config: &AppConfig,
        current_account: Option<&Account>,
    ) {
        if !config.menu_bar_quota_enabled {
            let _ = tray.set_title(Some(""));
            let _ = tray.with_inner_tray_icon(|inner| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                if let Some(status_item) = inner.ns_status_item() {
                    if let Some(button) = status_item.button(mtm) {
                        let empty = NSAttributedString::new();
                        button.setAttributedTitle(&empty);
                        sync_button_hit_target(&button);
                    }
                }
            });
            return;
        }

        let prefix = extract_account_prefix(config, current_account);
        let metrics = compute_status_bar_metrics(
            current_account,
            config.menu_bar_quota_layout,
            &config.menu_bar_antigravity_metric,
        );
        let stacked =
            config.menu_bar_quota_layout == MenuBarQuotaLayout::Stacked && metrics.len() == 2;

        let _ = tray.with_inner_tray_icon(move |inner| {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let Some(status_item) = inner.ns_status_item() else {
                return;
            };
            let Some(button) = status_item.button(mtm) else {
                return;
            };

            let dark = is_dark_menu_bar(&button);
            let attr = if stacked {
                build_stacked_attributed_string(&prefix, &metrics[0], &metrics[1], dark)
            } else {
                build_horizontal_attributed_string(&prefix, &metrics, dark)
            };

            button.setImagePosition(NSCellImagePosition::ImageLeft);
            button.setAttributedTitle(&attr);
            sync_button_hit_target(&button);
        });
    }

    fn is_dark_menu_bar(button: &NSStatusBarButton) -> bool {
        let appearance = button.effectiveAppearance();
        let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
        if let Some(best) = appearance.bestMatchFromAppearancesWithNames(&names) {
            return best.to_string().contains("Dark");
        }
        appearance.name().to_string().contains("Dark")
    }

    /// High-contrast semantic quota color tuned for both dark and light macOS menu bars.
    fn quota_color(pct: i32, dark: bool) -> Retained<NSColor> {
        if pct < 0 {
            return NSColor::labelColor().colorWithAlphaComponent(0.72);
        }
        if dark {
            if pct <= 30 {
                // Bright Coral Red (#FF6E66) — high legibility on dark translucent menu bar
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.43, 0.40, 1.0)
            } else if pct <= 60 {
                // Bright Amber (#FFB847)
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.72, 0.28, 1.0)
            } else {
                // Bright Emerald (#47E07A)
                NSColor::colorWithSRGBRed_green_blue_alpha(0.28, 0.88, 0.48, 1.0)
            }
        } else if pct <= 30 {
            // Deep Crimson (#D60D1A)
            NSColor::colorWithSRGBRed_green_blue_alpha(0.84, 0.05, 0.10, 1.0)
        } else if pct <= 60 {
            // Deep Amber (#BD5700)
            NSColor::colorWithSRGBRed_green_blue_alpha(0.74, 0.34, 0.0, 1.0)
        } else {
            // Deep Emerald (#148F40)
            NSColor::colorWithSRGBRed_green_blue_alpha(0.08, 0.56, 0.25, 1.0)
        }
    }

    fn append_segment(
        target: &NSMutableAttributedString,
        text: &str,
        font: &NSFont,
        color: &NSColor,
        paragraph_style: Option<&NSMutableParagraphStyle>,
    ) {
        if text.is_empty() {
            return;
        }
        let ns_str = NSString::from_str(text);
        let seg = unsafe {
            let dict: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> =
                if let Some(p) = paragraph_style {
                    NSDictionary::from_slices(
                        &[
                            NSFontAttributeName,
                            NSForegroundColorAttributeName,
                            NSParagraphStyleAttributeName,
                        ],
                        &[
                            &*(font as *const NSFont as *const AnyObject),
                            &*(color as *const NSColor as *const AnyObject),
                            &*(p as *const NSMutableParagraphStyle as *const AnyObject),
                        ],
                    )
                } else {
                    NSDictionary::from_slices(
                        &[NSFontAttributeName, NSForegroundColorAttributeName],
                        &[
                            &*(font as *const NSFont as *const AnyObject),
                            &*(color as *const NSColor as *const AnyObject),
                        ],
                    )
                };
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &ns_str,
                Some(&dict),
            )
        };
        target.appendAttributedString(&seg);
    }

    fn build_horizontal_attributed_string(
        prefix: &str,
        metrics: &[(String, i32)],
        dark: bool,
    ) -> Retained<NSAttributedString> {
        let out = NSMutableAttributedString::new();

        let spacer_font = NSFont::systemFontOfSize(8.0);
        let primary_font =
            unsafe { NSFont::monospacedDigitSystemFontOfSize_weight(12.5, NSFontWeightMedium) };
        let label_font =
            unsafe { NSFont::monospacedDigitSystemFontOfSize_weight(11.5, NSFontWeightMedium) };
        let pct_font =
            unsafe { NSFont::monospacedDigitSystemFontOfSize_weight(12.5, NSFontWeightSemibold) };

        let primary_color = NSColor::labelColor();
        let secondary_color = NSColor::labelColor().colorWithAlphaComponent(if dark { 0.80 } else { 0.72 });

        // Small breathing space between the template icon and text
        append_segment(&out, " ", &spacer_font, &primary_color, None);

        if !prefix.is_empty() {
            append_segment(&out, prefix, &primary_font, &primary_color, None);
        }

        for (idx, (label, pct)) in metrics.iter().enumerate() {
            if idx > 0 {
                append_segment(&out, " · ", &label_font, &secondary_color, None);
            }
            append_segment(
                &out,
                &format!("{label} "),
                &label_font,
                &secondary_color,
                None,
            );
            let color = quota_color(*pct, dark);
            append_segment(&out, &pct_text(*pct), &pct_font, &color, None);
        }

        out.into_super()
    }

    fn measure_width(text: &str, font: &NSFont) -> CGFloat {
        if text.is_empty() {
            return 0.0;
        }
        let ns_str = NSString::from_str(text);
        unsafe {
            let dict: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> =
                NSDictionary::from_slices(
                    &[NSFontAttributeName],
                    &[&*(font as *const NSFont as *const AnyObject)],
                );
            ns_str.sizeWithAttributes(Some(&dict)).width.ceil()
        }
    }

    fn build_stacked_attributed_string(
        prefix: &str,
        first: &(String, i32),
        second: &(String, i32),
        dark: bool,
    ) -> Retained<NSAttributedString> {
        let out = NSMutableAttributedString::new();

        let compact_size: CGFloat = 9.5;
        let line_height: CGFloat = 10.0;
        let label_font = unsafe {
            NSFont::monospacedDigitSystemFontOfSize_weight(compact_size, NSFontWeightMedium)
        };
        let pct_font = unsafe {
            NSFont::monospacedDigitSystemFontOfSize_weight(compact_size, NSFontWeightSemibold)
        };

        let primary_color = NSColor::labelColor();
        let secondary_color = NSColor::labelColor().colorWithAlphaComponent(if dark { 0.80 } else { 0.72 });

        let lead_prefix = if prefix.is_empty() {
            " ".to_string()
        } else {
            format!(" {prefix}")
        };
        let prefix_w = measure_width(&lead_prefix, &label_font);
        let max_label_w = measure_width(&first.0, &label_font)
            .max(measure_width(&second.0, &label_font));
        let max_pct_w = measure_width("100%", &pct_font)
            .max(measure_width(&pct_text(first.1), &pct_font))
            .max(measure_width(&pct_text(second.1), &pct_font));
        let tab_loc = (prefix_w + max_label_w + 5.0 + max_pct_w).ceil();

        let empty_opts: Retained<NSDictionary<objc2_app_kit::NSTextTabOptionKey, AnyObject>> =
            NSDictionary::new();
        let right_tab = unsafe {
            NSTextTab::initWithTextAlignment_location_options(
                NSTextTab::alloc(),
                NSTextAlignment::Right,
                tab_loc,
                &empty_opts,
            )
        };
        let tabs = NSArray::from_retained_slice(&[right_tab]);

        let p1 = NSMutableParagraphStyle::new();
        p1.setMinimumLineHeight(line_height);
        p1.setMaximumLineHeight(line_height);
        p1.setLineSpacing(0.0);
        p1.setTabStops(Some(&tabs));

        let p2 = NSMutableParagraphStyle::new();
        p2.setMinimumLineHeight(line_height);
        p2.setMaximumLineHeight(line_height);
        p2.setLineSpacing(0.0);
        p2.setFirstLineHeadIndent(prefix_w);
        p2.setTabStops(Some(&tabs));

        // Row 1
        append_segment(&out, &lead_prefix, &label_font, &primary_color, Some(&p1));
        append_segment(
            &out,
            &format!("{}\t", first.0),
            &label_font,
            &secondary_color,
            Some(&p1),
        );
        let c1 = quota_color(first.1, dark);
        append_segment(
            &out,
            &format!("{}\n", pct_text(first.1)),
            &pct_font,
            &c1,
            Some(&p1),
        );

        // Row 2
        append_segment(
            &out,
            &format!("{}\t", second.0),
            &label_font,
            &secondary_color,
            Some(&p2),
        );
        let c2 = quota_color(second.1, dark);
        append_segment(&out, &pct_text(second.1), &pct_font, &c2, Some(&p2));

        out.into_super()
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

// MARK: - Dynamic @2x Pixmap Renderer (Windows / Linux Fallback)

/// Returns `(Image, is_template)`.
/// `is_template` is `true` only when rendering the pure monochrome icon without colored quota labels.
#[cfg(not(target_os = "macos"))]
fn render_tray_pixmap(config: &AppConfig, current_account: Option<&Account>) -> (Image<'static>, bool) {
    let dark = is_dark_appearance();
    let primary_fg: [u8; 4] = if dark {
        [245, 245, 247, 255]
    } else {
        [29, 29, 31, 255]
    };
    let secondary_fg: [u8; 4] = if dark {
        [204, 204, 212, 255]
    } else {
        [88, 88, 96, 255]
    };

    // Windows system tray expects a crisp square icon; quota details are surfaced in tooltip & popover.
    let square_icon_only = cfg!(target_os = "windows") || !config.menu_bar_quota_enabled;

    if square_icon_only {
        let mut pixmap = Pixmap::new(ICON_SIZE, ICON_SIZE).expect("36x36 pixmap");
        draw_brand_icon(&mut pixmap, 0.0, 0.0, ICON_SIZE as f32, primary_fg);
        let rgba = unpremultiply_rgba(pixmap.data());
        return (Image::new_owned(rgba, ICON_SIZE, ICON_SIZE), true);
    }

    let prefix = extract_account_prefix(config, current_account);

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

// MARK: - Text Measurement & Rendering (`ab_glyph` + 5x7 Bitmap Fallback for non-macOS)

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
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
#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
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
