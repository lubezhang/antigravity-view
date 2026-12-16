//! Gemini / Antigravity 3-layer model speed test & long-thinking idle keep-alive probe commands.

use std::sync::Arc;

use antigravity_core::models::{
    GeminiSpeedTestConfig, GeminiSpeedTestReport, SpeedTestProgressSnapshot, SpeedTestStage,
};
use antigravity_services::network::GeminiSpeedTestService;
use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;

use crate::events::{
    emit_event, emit_toast, IdleKeepAliveFinishedEvent, IdleKeepAliveTickEvent,
    SpeedTestFinishedEvent, SpeedTestStatePayload, EVENT_IDLE_KEEP_ALIVE_FINISHED,
    EVENT_IDLE_KEEP_ALIVE_TICK, EVENT_SPEED_TEST_FINISHED, EVENT_SPEED_TEST_PROGRESS,
};
use crate::state::AppState;

#[tauri::command]
pub async fn get_speed_test_state(
    state: State<'_, Arc<AppState>>,
) -> Result<SpeedTestStatePayload, String> {
    Ok(state.build_speed_test_state_payload())
}

#[tauri::command]
pub async fn start_speed_test(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    config: GeminiSpeedTestConfig,
) -> Result<(), String> {
    let cancel = CancellationToken::new();
    let total_rounds = if config.stability_double_round { 2 } else { 1 };
    let initial_progress = SpeedTestProgressSnapshot {
        stage: SpeedTestStage::EnvironmentGate,
        round_index: 1,
        total_rounds,
        fraction_completed: 0.02,
        status_message: "正在初始化 Gemini 大模型测速环境…".to_string(),
        partial_environment: None,
        partial_cold: None,
        partial_upload_150kb: None,
        partial_upload_500kb: None,
        partial_upload_1500kb: None,
        partial_concurrency: None,
        partial_downlink: None,
    };

    let detected_proxy = GeminiSpeedTestService::detect_system_proxy_summary();
    {
        let mut ui = state.ui.write().unwrap_or_else(|e| e.into_inner());
        if ui.is_running_speed_test {
            return Err("模型测速正在进行中".to_string());
        }
        ui.speed_test_config = config.clone();
        ui.detected_system_proxy = detected_proxy;
        ui.is_running_speed_test = true;
        ui.speed_test_progress = Some(initial_progress.clone());
        ui.speed_test_cancel = Some(cancel.clone());
    }
    emit_event(&app, EVENT_SPEED_TEST_PROGRESS, &initial_progress);

    let st = Arc::clone(state.inner());
    let handle = app.clone();
    tokio::spawn(async move {
        let st_progress = Arc::clone(&st);
        let handle_progress = handle.clone();
        let res = st
            .speed_test_service
            .run_full_test(config, cancel, move |snap| {
                if let Ok(mut ui) = st_progress.ui.write() {
                    ui.speed_test_progress = Some(snap.clone());
                }
                emit_event(&handle_progress, EVENT_SPEED_TEST_PROGRESS, &snap);
            })
            .await;

        match res {
            Ok(report) => {
                let history = st
                    .speed_test_history_store
                    .append(report.clone())
                    .unwrap_or_else(|_| st.speed_test_history_store.load_all());
                {
                    let mut ui = st.ui.write().unwrap_or_else(|e| e.into_inner());
                    ui.current_speed_test_report = Some(report.clone());
                    ui.is_running_speed_test = false;
                    ui.speed_test_progress = None;
                    ui.speed_test_cancel = None;
                }
                emit_event(
                    &handle,
                    EVENT_SPEED_TEST_FINISHED,
                    &SpeedTestFinishedEvent {
                        report: Some(report.clone()),
                        history,
                        error: None,
                        cancelled: false,
                    },
                );
                emit_toast(
                    &handle,
                    format!(
                        "测速完成：评级 {}（综合分 {:.2}s）",
                        report.grade.raw_value(),
                        report.final_score
                    ),
                    "success",
                );
            }
            Err(err) => {
                let cancelled = matches!(err, antigravity_services::ServiceError::Cancelled(_));
                let history = st.speed_test_history_store.load_all();
                {
                    let mut ui = st.ui.write().unwrap_or_else(|e| e.into_inner());
                    ui.is_running_speed_test = false;
                    ui.speed_test_progress = None;
                    ui.speed_test_cancel = None;
                }
                emit_event(
                    &handle,
                    EVENT_SPEED_TEST_FINISHED,
                    &SpeedTestFinishedEvent {
                        report: None,
                        history,
                        error: if cancelled { None } else { Some(err.to_string()) },
                        cancelled,
                    },
                );
                if cancelled {
                    emit_toast(&handle, "已取消模型测速", "info");
                } else {
                    emit_toast(&handle, format!("测速失败：{err}"), "error");
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn cancel_speed_test(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    if let Ok(mut ui) = state.ui.write() {
        if let Some(cancel) = ui.speed_test_cancel.take() {
            cancel.cancel();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn start_idle_keep_alive(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    config: GeminiSpeedTestConfig,
    idle_seconds: i32,
    custom_url: Option<String>,
) -> Result<(), String> {
    let clamped = idle_seconds.clamp(10, 180);
    let cancel = CancellationToken::new();
    {
        let mut ui = state.ui.write().unwrap_or_else(|e| e.into_inner());
        if ui.is_running_idle_keep_alive {
            return Err("长思考保活探测正在进行中".to_string());
        }
        ui.speed_test_config = config.clone();
        ui.is_running_idle_keep_alive = true;
        ui.idle_keep_alive_elapsed = 0;
        ui.idle_keep_alive_total = clamped;
        ui.idle_keep_alive_status_text = "正在建立长连接…".to_string();
        ui.idle_keep_alive_cancel = Some(cancel.clone());
    }
    emit_event(
        &app,
        EVENT_IDLE_KEEP_ALIVE_TICK,
        &IdleKeepAliveTickEvent {
            elapsed: 0,
            total: clamped,
            status_text: "正在建立长连接…".to_string(),
            running: true,
        },
    );

    let custom = custom_url.unwrap_or_default();
    let st = Arc::clone(state.inner());
    let handle = app.clone();
    tokio::spawn(async move {
        let st_tick = Arc::clone(&st);
        let handle_tick = handle.clone();
        let res = st
            .speed_test_service
            .run_idle_keep_alive_probe(config, clamped, &custom, cancel, move |elapsed, total, text| {
                if let Ok(mut ui) = st_tick.ui.write() {
                    ui.idle_keep_alive_elapsed = elapsed;
                    ui.idle_keep_alive_total = total;
                    ui.idle_keep_alive_status_text = text.clone();
                }
                emit_event(
                    &handle_tick,
                    EVENT_IDLE_KEEP_ALIVE_TICK,
                    &IdleKeepAliveTickEvent {
                        elapsed,
                        total,
                        status_text: text,
                        running: true,
                    },
                );
            })
            .await;

        match res {
            Ok(result) => {
                {
                    let mut ui = st.ui.write().unwrap_or_else(|e| e.into_inner());
                    ui.idle_keep_alive_result = Some(result.clone());
                    ui.is_running_idle_keep_alive = false;
                    ui.idle_keep_alive_status_text.clear();
                    ui.idle_keep_alive_cancel = None;
                }
                emit_event(
                    &handle,
                    EVENT_IDLE_KEEP_ALIVE_FINISHED,
                    &IdleKeepAliveFinishedEvent {
                        result: Some(result.clone()),
                        error: None,
                        cancelled: false,
                    },
                );
                emit_toast(
                    &handle,
                    if result.survived {
                        format!("长思考保活探测通过（{clamped}s 未断流）")
                    } else {
                        format!("长思考保活异常：{clamped}s 内连接未保持复用")
                    },
                    if result.survived { "success" } else { "warning" },
                );
            }
            Err(err) => {
                let cancelled = matches!(err, antigravity_services::ServiceError::Cancelled(_));
                {
                    let mut ui = st.ui.write().unwrap_or_else(|e| e.into_inner());
                    ui.is_running_idle_keep_alive = false;
                    ui.idle_keep_alive_status_text.clear();
                    ui.idle_keep_alive_cancel = None;
                }
                emit_event(
                    &handle,
                    EVENT_IDLE_KEEP_ALIVE_FINISHED,
                    &IdleKeepAliveFinishedEvent {
                        result: None,
                        error: if cancelled { None } else { Some(err.to_string()) },
                        cancelled,
                    },
                );
                if cancelled {
                    emit_toast(&handle, "已取消长思考保活探测", "info");
                } else {
                    emit_toast(&handle, format!("保活探测失败：{err}"), "error");
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn cancel_idle_keep_alive(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    if let Ok(mut ui) = state.ui.write() {
        if let Some(cancel) = ui.idle_keep_alive_cancel.take() {
            cancel.cancel();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn refresh_system_proxy(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<String>, String> {
    let summary = tokio::task::spawn_blocking(GeminiSpeedTestService::detect_system_proxy_summary)
        .await
        .map_err(|e| format!("检测系统代理失败: {e}"))?;
    if let Ok(mut ui) = state.ui.write() {
        ui.detected_system_proxy = summary.clone();
    }
    Ok(summary)
}

#[tauri::command]
pub async fn delete_speed_test_report(
    state: State<'_, Arc<AppState>>,
    report_id: String,
) -> Result<Vec<GeminiSpeedTestReport>, String> {
    let updated = state
        .speed_test_history_store
        .delete(&report_id)
        .map_err(|e| format!("删除测速记录失败: {e}"))?;
    if let Ok(mut ui) = state.ui.write() {
        if ui
            .current_speed_test_report
            .as_ref()
            .is_some_and(|r| r.id == report_id)
        {
            ui.current_speed_test_report = updated.first().cloned();
        }
    }
    Ok(updated)
}

#[tauri::command]
pub async fn clear_speed_test_history(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    state
        .speed_test_history_store
        .clear()
        .map_err(|e| format!("清空测速历史失败: {e}"))?;
    if let Ok(mut ui) = state.ui.write() {
        ui.current_speed_test_report = None;
    }
    emit_toast(&app, "已清空测速历史", "info");
    Ok(())
}

#[tauri::command]
pub async fn format_speed_test_markdown(
    state: State<'_, Arc<AppState>>,
    report_id: String,
) -> Result<String, String> {
    let history = state.speed_test_history_store.load_all();
    if let Some(found) = history.iter().find(|r| r.id == report_id) {
        return Ok(found.to_markdown());
    }
    if let Ok(ui) = state.ui.read() {
        if let Some(cur) = ui.current_speed_test_report.as_ref() {
            if cur.id == report_id {
                return Ok(cur.to_markdown());
            }
        }
    }
    Err("未找到指定的测速报告".to_string())
}
