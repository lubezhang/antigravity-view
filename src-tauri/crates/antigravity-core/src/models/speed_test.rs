use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// MARK: - Speed Test Target & Configuration

/// Gemini / Antigravity 模型服务测速目标端点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum GeminiSpeedTestEndpoint {
    #[default]
    #[serde(rename = "daily_cloudcode")]
    DailyCloudCode,
    #[serde(rename = "prod_cloudcode")]
    ProdCloudCode,
    #[serde(rename = "generativelanguage")]
    GenerativeLanguage,
}

impl GeminiSpeedTestEndpoint {
    pub const ALL: &'static [Self] = &[
        Self::DailyCloudCode,
        Self::ProdCloudCode,
        Self::GenerativeLanguage,
    ];

    pub fn id(&self) -> &'static str {
        match self {
            Self::DailyCloudCode => "daily_cloudcode",
            Self::ProdCloudCode => "prod_cloudcode",
            Self::GenerativeLanguage => "generativelanguage",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::DailyCloudCode => "Antigravity 主力 (daily)",
            Self::ProdCloudCode => "Cloud Code 正式 (prod)",
            Self::GenerativeLanguage => "Gemini API 官方",
        }
    }

    pub fn host(&self) -> &'static str {
        match self {
            Self::DailyCloudCode => "daily-cloudcode-pa.googleapis.com",
            Self::ProdCloudCode => "cloudcode-pa.googleapis.com",
            Self::GenerativeLanguage => "generativelanguage.googleapis.com",
        }
    }

    /// 冷建连预热 GET URL。
    pub fn warmup_url(&self) -> &'static str {
        match self {
            Self::DailyCloudCode => "https://daily-cloudcode-pa.googleapis.com/",
            Self::ProdCloudCode => "https://cloudcode-pa.googleapis.com/",
            Self::GenerativeLanguage => "https://generativelanguage.googleapis.com/v1beta/models",
        }
    }

    /// 零消耗大上下文上行 POST 探测端点（服务端收完整请求体后返回 401/403/400，不扣模型配额）。
    pub fn upload_probe_url(&self) -> &'static str {
        match self {
            Self::DailyCloudCode => {
                "https://daily-cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse"
            }
            Self::ProdCloudCode => {
                "https://cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse"
            }
            Self::GenerativeLanguage => {
                "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
            }
        }
    }

    pub fn description_text(&self) -> &'static str {
        match self {
            Self::DailyCloudCode => "Antigravity Desktop / IDE 默认推理与安全审核域名",
            Self::ProdCloudCode => "GCP ToS 企业/正式项目主力推理域名",
            Self::GenerativeLanguage => "Google AI Studio / Gemini SDK 直连推理域名",
        }
    }
}

/// 测速网络代理模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeedTestNetworkMode {
    #[default]
    SystemProxy,
    CustomProxy,
    Direct,
}

impl SpeedTestNetworkMode {
    pub const ALL: &'static [Self] = &[Self::SystemProxy, Self::CustomProxy, Self::Direct];

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::SystemProxy => "系统代理",
            Self::CustomProxy => "自定义代理",
            Self::Direct => "直连",
        }
    }
}

/// 测速配置参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GeminiSpeedTestConfig {
    pub endpoint: GeminiSpeedTestEndpoint,
    pub network_mode: SpeedTestNetworkMode,
    #[serde(rename = "customProxyURL")]
    pub custom_proxy_url: String,
    #[serde(rename = "expectedExitIP")]
    pub expected_exit_ip: String,
    pub route_label: String,
    pub stability_double_round: bool,
    pub include_downlink_check: bool,
    pub request_timeout_seconds: f64,
}

impl Default for GeminiSpeedTestConfig {
    fn default() -> Self {
        Self {
            endpoint: GeminiSpeedTestEndpoint::DailyCloudCode,
            network_mode: SpeedTestNetworkMode::SystemProxy,
            custom_proxy_url: String::new(),
            expected_exit_ip: String::new(),
            route_label: String::new(),
            stability_double_round: false,
            include_downlink_check: true,
            request_timeout_seconds: 15.0,
        }
    }
}

// MARK: - Layer 1: Environment & Exit IP Gate

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyProcessHealth {
    pub process_name: String,
    pub pid: i32,
    pub cpu_percent: f64,
    pub memory_percent: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ExitIPStatus {
    #[default]
    Pass,
    WarningDualStack,
    FailDrift,
    FailDualStackLeak,
    FailUnreachable,
}

impl ExitIPStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pass => "单栈零漂移",
            Self::WarningDualStack => "检测到双栈 IPv6",
            Self::FailDrift => "出口 IP 漂移",
            Self::FailDualStackLeak => "双栈泄漏",
            Self::FailUnreachable => "出口探测失败",
        }
    }

    pub fn is_hard_failure(&self) -> bool {
        matches!(
            self,
            Self::FailDrift | Self::FailDualStackLeak | Self::FailUnreachable
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvironmentGateResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_system_proxy: Option<String>,
    pub effective_network_summary: String,
    pub proxy_processes: Vec<ProxyProcessHealth>,
    pub high_cpu_warning: bool,
    pub ipv4_samples: Vec<String>,
    pub dual_stack_samples: Vec<String>,
    #[serde(rename = "primaryExitIP", skip_serializing_if = "Option::is_none")]
    pub primary_exit_ip: Option<String>,
    #[serde(rename = "expectedExitIP", skip_serializing_if = "Option::is_none")]
    pub expected_exit_ip: Option<String>,
    pub ip_status: ExitIPStatus,
    pub ip_detail: String,
}

impl Default for EnvironmentGateResult {
    fn default() -> Self {
        Self {
            detected_system_proxy: None,
            effective_network_summary: "直连".to_string(),
            proxy_processes: Vec::new(),
            high_cpu_warning: false,
            ipv4_samples: Vec::new(),
            dual_stack_samples: Vec::new(),
            primary_exit_ip: None,
            expected_exit_ip: None,
            ip_status: ExitIPStatus::Pass,
            ip_detail: String::new(),
        }
    }
}

// MARK: - Layer 2: HTTP/2 Warm Connection, Context Upload & Concurrency

/// 单次网络请求的精确分段耗时指标（单位：秒）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SpeedProbeMetrics {
    pub label: String,
    pub payload_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_tokens_label: Option<String>,
    pub succeeded: bool,
    pub timed_out: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_name: Option<String>,
    pub reused_connection: bool,
    pub dns_seconds: f64,
    pub tcp_seconds: f64,
    pub tls_seconds: f64,
    /// 冷握手总计（DNS + TCP + TLS）。
    pub handshake_seconds: f64,
    /// 扣除握手后的纯传输 + 服务端首字节耗时（大包上行核心体验指标）。
    pub warm_transfer_seconds: f64,
    /// 端到端总耗时。
    pub total_seconds: f64,
    /// 扣除握手后的纯有效传输速率（KB/s）。
    #[serde(rename = "pureThroughputKBps")]
    pub pure_throughput_kbps: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

/// 并发多智能体压测汇总（如 4 × 300KB 同时上行）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConcurrencyBurstResult {
    pub concurrency: i32,
    pub payload_bytes_each: usize,
    pub succeeded_count: i32,
    pub failed_count: i32,
    pub min_seconds: f64,
    pub median_seconds: f64,
    pub max_seconds: f64,
    pub wall_seconds: f64,
    #[serde(rename = "aggregateThroughputKBps")]
    pub aggregate_throughput_kbps: f64,
    pub probes: Vec<SpeedProbeMetrics>,
}

impl Default for ConcurrencyBurstResult {
    fn default() -> Self {
        Self {
            concurrency: 4,
            payload_bytes_each: 307_200,
            succeeded_count: 0,
            failed_count: 0,
            min_seconds: 0.0,
            median_seconds: 0.0,
            max_seconds: 0.0,
            wall_seconds: 0.0,
            aggregate_throughput_kbps: 0.0,
            probes: Vec::new(),
        }
    }
}

/// 单轮核心测速结果（冷建连 + 150KB/500KB/1.5MB 热连接上行 + 4×300KB 并发 + 下行验证）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestRoundResult {
    pub round_index: i32,
    pub cold_handshake: SpeedProbeMetrics,
    #[serde(rename = "upload150KB")]
    pub upload_150kb: SpeedProbeMetrics,
    #[serde(rename = "upload500KB")]
    pub upload_500kb: SpeedProbeMetrics,
    #[serde(rename = "upload1500KB")]
    pub upload_1500kb: SpeedProbeMetrics,
    pub concurrency_burst: ConcurrencyBurstResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downlink_check: Option<SpeedProbeMetrics>,
    /// 单轮大模型综合体感耗时分（秒，越低越好）。
    #[serde(default)]
    pub round_score: f64,
}

// MARK: - Layer 3: Long Thinking Idle Keep-Alive Probe

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IdleKeepAliveMode {
    #[serde(rename = "h2_pool_reuse")]
    Http2PoolReuse,
    #[serde(rename = "custom_delayed_endpoint")]
    CustomDelayedEndpoint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleKeepAliveResult {
    pub mode: IdleKeepAliveMode,
    pub target_description: String,
    pub idle_duration_seconds: i32,
    pub survived: bool,
    pub reused_connection: bool,
    pub probe_latency_seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<i32>,
    pub detail: String,
    #[serde(default = "now_unix_seconds")]
    pub tested_at: i64,
}

// MARK: - Final Report & Rating

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpeedTestGrade {
    S,
    A,
    B,
    C,
    F,
}

impl SpeedTestGrade {
    pub fn raw_value(&self) -> &'static str {
        match self {
            Self::S => "S",
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::F => "F",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::S => "极速流畅",
            Self::A => "良好可用",
            Self::B => "轻度偏慢",
            Self::C => "明显卡顿",
            Self::F => "未达红线",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiSpeedTestReport {
    #[serde(default = "new_uuid")]
    pub id: String,
    #[serde(default = "now_unix_seconds")]
    pub created_at: i64,
    pub duration_seconds: f64,
    pub config: GeminiSpeedTestConfig,
    pub environment: EnvironmentGateResult,
    pub rounds: Vec<SpeedTestRoundResult>,
    #[serde(default)]
    pub red_line_violations: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// 最终综合体感耗时分（秒，越低越好；含双轮方差惩罚）。
    pub final_score: f64,
    /// 稳定度抖动（双轮时为 |r1 - r2|）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stability_variance: Option<f64>,
    pub grade: SpeedTestGrade,
    pub diagnosis_summary: String,
    #[serde(default)]
    pub recommendations: Vec<String>,
}

impl GeminiSpeedTestReport {
    pub fn primary_round(&self) -> Option<&SpeedTestRoundResult> {
        self.rounds.last()
    }

    /// Format a Markdown summary report matching the desktop UI export format.
    pub fn to_markdown(&self) -> String {
        let mut lines = Vec::new();
        lines.push(format!(
            "## Gemini 模型服务测速报告（评级 {} · {:.2}s）",
            self.grade.raw_value(),
            self.final_score
        ));
        lines.push(format!("- 目标端点：`{}`", self.config.endpoint.host()));
        if !self.config.route_label.is_empty() {
            lines.push(format!("- 线路备注：{}", self.config.route_label));
        }
        lines.push(format!(
            "- 网络模式：{}",
            self.environment.effective_network_summary
        ));
        lines.push(format!(
            "- 出口 IP：`{}`（{}）",
            self.environment
                .primary_exit_ip
                .as_deref()
                .unwrap_or("探测失败"),
            self.environment.ip_status.label()
        ));
        if let Some(latest) = self.primary_round() {
            lines.push(format!(
                "- 冷启动握手：{:.2}s（TLS {:.2}s）",
                latest.cold_handshake.total_seconds, latest.cold_handshake.tls_seconds
            ));
            lines.push(format!(
                "- 150KB (~40K token) 上行：{}",
                if latest.upload_150kb.succeeded {
                    format!(
                        "{:.2}s ({:.0} KB/s)",
                        latest.upload_150kb.warm_transfer_seconds,
                        latest.upload_150kb.pure_throughput_kbps
                    )
                } else {
                    "失败".to_string()
                }
            ));
            lines.push(format!(
                "- 500KB (~120K token) 上行：{}",
                if latest.upload_500kb.succeeded {
                    format!(
                        "{:.2}s ({:.0} KB/s)",
                        latest.upload_500kb.warm_transfer_seconds,
                        latest.upload_500kb.pure_throughput_kbps
                    )
                } else {
                    "失败".to_string()
                }
            ));
            lines.push(format!(
                "- 1.5MB (~350K token) 上行：{}",
                if latest.upload_1500kb.succeeded {
                    format!(
                        "{:.2}s ({:.0} KB/s)",
                        latest.upload_1500kb.warm_transfer_seconds,
                        latest.upload_1500kb.pure_throughput_kbps
                    )
                } else {
                    "失败".to_string()
                }
            ));
            lines.push(format!(
                "- 4×300KB 多智能体并发：{}/{} 成功，尾延迟 Max {:.2}s，聚合 {:.0} KB/s",
                latest.concurrency_burst.succeeded_count,
                latest.concurrency_burst.concurrency,
                latest.concurrency_burst.max_seconds,
                latest.concurrency_burst.aggregate_throughput_kbps
            ));
            if let Some(down) = &latest.downlink_check {
                lines.push(format!(
                    "- 512KB SSE 下行：{}",
                    if down.succeeded {
                        format!(
                            "{:.0} KB/s ({:.2}s)",
                            down.pure_throughput_kbps, down.warm_transfer_seconds
                        )
                    } else {
                        "失败".to_string()
                    }
                ));
            }
        }
        lines.push(format!("- 诊断结论：{}", self.diagnosis_summary));
        lines.join("\n")
    }
}

// MARK: - Live Progress Event

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeedTestStage {
    EnvironmentGate,
    ColdHandshake,
    #[serde(rename = "warmUpload150KB")]
    WarmUpload150KB,
    #[serde(rename = "warmUpload500KB")]
    WarmUpload500KB,
    #[serde(rename = "warmUpload1500KB")]
    WarmUpload1500KB,
    ConcurrencyBurst,
    DownlinkCheck,
    Scoring,
}

impl SpeedTestStage {
    pub fn title(&self) -> &'static str {
        match self {
            Self::EnvironmentGate => "环境与出口 IP 门禁",
            Self::ColdHandshake => "冷启动 TLS 握手",
            Self::WarmUpload150KB => "热连接 150KB 上行",
            Self::WarmUpload500KB => "热连接 500KB 上行",
            Self::WarmUpload1500KB => "热连接 1.5MB 上行",
            Self::ConcurrencyBurst => "4×300KB 多智能体并发",
            Self::DownlinkCheck => "SSE 下行流畅度",
            Self::Scoring => "综合评分与诊断",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestProgressSnapshot {
    pub stage: SpeedTestStage,
    pub round_index: i32,
    pub total_rounds: i32,
    pub fraction_completed: f64,
    pub status_message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_environment: Option<EnvironmentGateResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_cold: Option<SpeedProbeMetrics>,
    #[serde(
        rename = "partialUpload150KB",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub partial_upload_150kb: Option<SpeedProbeMetrics>,
    #[serde(
        rename = "partialUpload500KB",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub partial_upload_500kb: Option<SpeedProbeMetrics>,
    #[serde(
        rename = "partialUpload1500KB",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub partial_upload_1500kb: Option<SpeedProbeMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_concurrency: Option<ConcurrencyBurstResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_downlink: Option<SpeedProbeMetrics>,
}

// MARK: - Scoring Engine & Payload Builder

/// 大模型专用测速评分引擎（一票否决红线 + 加权体感分 + 双轮抖动惩罚）。
pub struct GeminiSpeedTestScorer;

impl GeminiSpeedTestScorer {
    /// 计算单轮综合体感耗时分（单位：秒，越低越好）：
    /// `score = 0.15 * t_cold_tls + 0.35 * t_warm_500kb + 0.30 * (t_warm_1.5mb / 3.0) + 0.20 * (t_conc_max / 2.0)`
    pub fn compute_round_score(
        cold_handshake_seconds: f64,
        warm_500kb_seconds: f64,
        warm_1500kb_seconds: f64,
        concurrency_max_seconds: f64,
    ) -> f64 {
        let cold = cold_handshake_seconds.max(0.0);
        let u500 = warm_500kb_seconds.max(0.0);
        let u1500 = warm_1500kb_seconds.max(0.0);
        let conc_max = concurrency_max_seconds.max(0.0);
        0.15 * cold + 0.35 * u500 + 0.30 * (u1500 / 3.0) + 0.20 * (conc_max / 2.0)
    }

    /// 评估整份测速报告：判定红线、计算双轮稳定性惩罚分、生成评级与诊断建议。
    pub fn evaluate(
        config: GeminiSpeedTestConfig,
        environment: EnvironmentGateResult,
        rounds: Vec<SpeedTestRoundResult>,
        duration_seconds: f64,
    ) -> GeminiSpeedTestReport {
        let mut violations = Vec::new();
        let mut warnings = Vec::new();
        let mut recommendations = Vec::new();

        // 1. 红线一：出口 IP 漂移 / 双栈泄漏
        match environment.ip_status {
            ExitIPStatus::FailDrift => {
                violations.push(format!("出口 IP 漂移：{}", environment.ip_detail));
                recommendations.push(
                    "检查代理规则或关闭负载均衡，锁定唯一固定出口 IP 以防风控与 429。"
                        .to_string(),
                );
            }
            ExitIPStatus::FailDualStackLeak => {
                violations.push(format!("双栈泄漏：{}", environment.ip_detail));
                recommendations.push(
                    "在代理配置中禁用 IPv6 出口或固定单栈路由，防止 IPv4/IPv6 归属地漂移。"
                        .to_string(),
                );
            }
            ExitIPStatus::FailUnreachable => {
                violations.push(format!("出口 IP 探测不可达：{}", environment.ip_detail));
                recommendations.push("确认当前代理端口正常监听且网络可连通外网。".to_string());
            }
            ExitIPStatus::WarningDualStack => {
                warnings.push(format!(
                    "检测到 IPv6 双栈地址（{}），建议尽量保持单栈出口。",
                    environment.ip_detail
                ));
            }
            ExitIPStatus::Pass => {}
        }

        if environment.high_cpu_warning {
            warnings.push(
                "本机代理内核 CPU 占用偏高（≥ 15%），可能存在异常连接或带宽抢占。".to_string(),
            );
            recommendations.push(
                "检查代理面板是否存在长期占满带宽的僵尸连接或异常 UDP 流量。".to_string(),
            );
        }

        // 2. 红线二 & 三：大包上传超时 & 并发丢包/断连
        for r in &rounds {
            if !r.upload_500kb.succeeded {
                let reason = if r.upload_500kb.timed_out {
                    "超时"
                } else {
                    r.upload_500kb.error_message.as_deref().unwrap_or("错误")
                };
                violations.push(format!("第 {} 轮 500KB 上行失败（{reason}）", r.round_index));
            }
            if !r.upload_1500kb.succeeded {
                let reason = if r.upload_1500kb.timed_out {
                    "超时"
                } else {
                    r.upload_1500kb.error_message.as_deref().unwrap_or("错误")
                };
                violations.push(format!(
                    "第 {} 轮 1.5MB 大上下文上行失败（{reason}）",
                    r.round_index
                ));
            }
            if r.concurrency_burst.failed_count > 0 {
                violations.push(format!(
                    "第 {} 轮 4×300KB 并发存在 {} 路失败/断连",
                    r.round_index, r.concurrency_burst.failed_count
                ));
            }
        }

        // 3. 综合评分与双轮稳定性修正
        let round_scores: Vec<f64> = rounds.iter().map(|r| r.round_score).collect();
        let (final_score, stability_variance) = if round_scores.len() >= 2 {
            let s1 = round_scores[0];
            let s2 = round_scores[1];
            let diff = (s1 - s2).abs();
            if diff > 1.2 {
                warnings.push(format!(
                    "两轮测速抖动较大（Δ {:.2}s），线路存在明显波动。",
                    diff
                ));
            }
            ((s1 + s2) / 2.0 + 0.5 * diff, Some(diff))
        } else {
            (round_scores.first().copied().unwrap_or(99.0), None)
        };

        // 4. 细分性能告警与建议（基于最后一轮数据）
        if let Some(latest) = rounds.last() {
            if latest.cold_handshake.total_seconds > 2.5 {
                warnings.push(format!(
                    "冷启动握手偏慢（{:.2}s），首轮建连略有延迟。",
                    latest.cold_handshake.total_seconds
                ));
            }
            if latest.upload_500kb.succeeded && latest.upload_500kb.warm_transfer_seconds > 2.0 {
                warnings.push(format!(
                    "500KB（~120K token）热上行耗时 {:.2}s，超过 2.0s 目标线。",
                    latest.upload_500kb.warm_transfer_seconds
                ));
                recommendations.push(
                    "更换上行更稳的中转节点，或在长会话超过 150K token 时使用 /compact 压缩上下文。"
                        .to_string(),
                );
            }
            if latest.upload_1500kb.succeeded && latest.upload_1500kb.warm_transfer_seconds > 5.0 {
                warnings.push(format!(
                    "1.5MB（~350K token）大上下文上行耗时 {:.2}s（纯速 {:.0} KB/s），超长对话易卡顿。",
                    latest.upload_1500kb.warm_transfer_seconds,
                    latest.upload_1500kb.pure_throughput_kbps
                ));
            }
            if latest.concurrency_burst.failed_count == 0
                && latest.concurrency_burst.max_seconds > 6.0
            {
                warnings.push(format!(
                    "4 路并发尾延迟（Max）达 {:.2}s，超过 6.0s 合格线。",
                    latest.concurrency_burst.max_seconds
                ));
                recommendations.push(
                    "多子智能体并发时上行带宽吃紧，建议减少并发数或切换更高带宽中转节点。"
                        .to_string(),
                );
            }
            if let Some(down) = &latest.downlink_check {
                if down.succeeded && down.pure_throughput_kbps < 300.0 {
                    warnings.push(format!(
                        "下行速率仅 {:.0} KB/s（低于 300 KB/s），大段代码流式吐字可能卡顿。",
                        down.pure_throughput_kbps
                    ));
                }
            }
            if !latest.upload_500kb.reused_connection
                && !latest.upload_1500kb.reused_connection
                && latest.upload_500kb.succeeded
            {
                warnings.push(
                    "热上行阶段未检测到 HTTP/2 连接复用，可能存在代理短连接退化。".to_string(),
                );
            }
        }

        // 5. 最终评级
        let grade = if !violations.is_empty() {
            SpeedTestGrade::F
        } else if final_score < 1.5 {
            SpeedTestGrade::S
        } else if final_score < 2.8 {
            SpeedTestGrade::A
        } else if final_score < 4.5 {
            SpeedTestGrade::B
        } else {
            SpeedTestGrade::C
        };

        // 6. 诊断摘要
        let diagnosis_summary = if !violations.is_empty() {
            if recommendations.is_empty() {
                recommendations.push(
                    "优先更换更稳定的中转节点（或检查链式代理 dialer-proxy），消除大包上传超时与并发断连。"
                        .to_string(),
                );
            }
            format!(
                "触发 {} 项大模型核心红线，当前线路不建议直接用于长上下文或高并发 Agent 任务。",
                violations.len()
            )
        } else if let Some(latest) = rounds.last() {
            let summary = match grade {
                SpeedTestGrade::S => format!(
                    "线路极佳：长连接上传 1.5MB（~350K token）仅需 {:.2}s（{:.0} KB/s），4 路并发零丢包，可流畅支撑超长对话与多智能体并发。",
                    latest.upload_1500kb.warm_transfer_seconds,
                    latest.upload_1500kb.pure_throughput_kbps
                ),
                SpeedTestGrade::A => format!(
                    "线路良好可用：日常 500KB（~120K token）上行 {:.2}s，1.5MB 上行 {:.2}s，可稳定满足常规 Coding Agent 开发。",
                    latest.upload_500kb.warm_transfer_seconds,
                    latest.upload_1500kb.warm_transfer_seconds
                ),
                SpeedTestGrade::B => format!(
                    "整体可用但大上下文上行偏慢（1.5MB 耗时 {:.2}s），建议控制单会话在 150K token 内或对比备用中转节点。",
                    latest.upload_1500kb.warm_transfer_seconds
                ),
                SpeedTestGrade::C | SpeedTestGrade::F => format!(
                    "上行与并发尾延迟明显偏高（综合分 {:.2}s），长对话会带来显著首字等待，强烈建议更换更优线路。",
                    final_score
                ),
            };
            if recommendations.is_empty() {
                recommendations.push(
                    "当前线路表现稳健；如遇超长思考（>60s）偶发断流，可按需运行一次「长思考静默保活探测」。"
                        .to_string(),
                );
            }
            summary
        } else {
            "测速未采集到完整样本。".to_string()
        };

        GeminiSpeedTestReport {
            id: new_uuid(),
            created_at: now_unix_seconds(),
            duration_seconds,
            config,
            environment,
            rounds,
            red_line_violations: violations,
            warnings,
            final_score,
            stability_variance,
            grade,
            diagnosis_summary,
            recommendations,
        }
    }
}

/// 生成接近真实代码上下文熵值的合法 JSON Payload（避免全 `'a'` 触发底层压缩失真）。
pub struct GeminiSpeedTestPayloadBuilder;

impl GeminiSpeedTestPayloadBuilder {
    pub const DEFAULT_SEED: u64 = 0x5EED_CAFE_1234_5678;

    const ALPHABET: &'static [u8] =
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-./:=+()[]{};,";

    pub fn make_json_payload(target_bytes: usize, seed: u64) -> Vec<u8> {
        let prefix = br#"{"contents":[{"role":"user","parts":[{"text":""#;
        let suffix = br#""}]}],"generationConfig":{"maxOutputTokens":1}}"#;
        let min_size = prefix.len() + suffix.len();
        let clamped_target = target_bytes.max(min_size);
        let body_len = clamped_target - min_size;

        let mut data = Vec::with_capacity(clamped_target);
        data.extend_from_slice(prefix);

        // Xorshift64* 确定性高熵字符填充（无引号/反斜杠，确保 JSON 100% 合法）
        let mut state = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        let mut chunk = vec![0u8; body_len.min(4096)];
        let mut remaining = body_len;
        let count = Self::ALPHABET.len() as u64;

        while remaining > 0 {
            let n = remaining.min(chunk.len());
            for byte in &mut chunk[..n] {
                state ^= state >> 12;
                state ^= state << 25;
                state ^= state >> 27;
                let v = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
                // 偶尔插入空格模拟真实代码 token 分隔
                if (v & 0x0F) == 0 {
                    *byte = 0x20;
                } else {
                    *byte = Self::ALPHABET[(v % count) as usize];
                }
            }
            data.extend_from_slice(&chunk[..n]);
            remaining -= n;
        }

        data.extend_from_slice(suffix);
        data
    }

    pub fn make_default_json_payload(target_bytes: usize) -> Vec<u8> {
        Self::make_json_payload(target_bytes, Self::DEFAULT_SEED)
    }
}

fn now_unix_seconds() -> i64 {
    Utc::now().timestamp()
}

fn new_uuid() -> String {
    Uuid::new_v4().to_string().to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_builder_produces_valid_exact_length_json() {
        let payload = GeminiSpeedTestPayloadBuilder::make_default_json_payload(153_600);
        assert_eq!(payload.len(), 153_600);
        let parsed: serde_json::Value =
            serde_json::from_slice(&payload).expect("payload must be valid JSON");
        assert_eq!(parsed["generationConfig"]["maxOutputTokens"], 1);

        // Deterministic output for same seed
        let payload2 = GeminiSpeedTestPayloadBuilder::make_default_json_payload(153_600);
        assert_eq!(payload, payload2);

        // Seed 0 fallback still yields valid JSON
        let payload_zero = GeminiSpeedTestPayloadBuilder::make_json_payload(512, 0);
        assert_eq!(payload_zero.len(), 512);
        assert!(serde_json::from_slice::<serde_json::Value>(&payload_zero).is_ok());
    }

    #[test]
    fn scorer_computes_score_veto_and_markdown() {
        let score = GeminiSpeedTestScorer::compute_round_score(1.0, 1.0, 3.0, 2.0);
        assert!((score - 1.0).abs() < 1e-9);

        let ok_probe = SpeedProbeMetrics {
            label: "probe".into(),
            payload_bytes: 512_000,
            succeeded: true,
            reused_connection: true,
            warm_transfer_seconds: 0.8,
            total_seconds: 0.9,
            pure_throughput_kbps: 640.0,
            ..Default::default()
        };
        let round = SpeedTestRoundResult {
            round_index: 1,
            cold_handshake: ok_probe.clone(),
            upload_150kb: ok_probe.clone(),
            upload_500kb: ok_probe.clone(),
            upload_1500kb: ok_probe.clone(),
            concurrency_burst: ConcurrencyBurstResult {
                concurrency: 4,
                succeeded_count: 4,
                failed_count: 0,
                max_seconds: 1.4,
                aggregate_throughput_kbps: 900.0,
                ..Default::default()
            },
            downlink_check: Some(ok_probe),
            round_score: 0.95,
        };

        let env = EnvironmentGateResult {
            primary_exit_ip: Some("1.2.3.4".into()),
            ip_status: ExitIPStatus::Pass,
            ..Default::default()
        };
        let report = GeminiSpeedTestScorer::evaluate(
            GeminiSpeedTestConfig::default(),
            env,
            vec![round.clone()],
            4.2,
        );
        assert_eq!(report.grade, SpeedTestGrade::S);
        assert!(report.red_line_violations.is_empty());

        let md = report.to_markdown();
        assert!(md.contains("评级 S"));
        assert!(md.contains("daily-cloudcode-pa.googleapis.com"));

        // Verify exact Swift JSON key casing
        let json = serde_json::to_string(&report).expect("serialize report");
        assert!(json.contains("\"customProxyURL\""));
        assert!(json.contains("\"expectedExitIP\""));
        assert!(json.contains("\"primaryExitIP\""));
        assert!(json.contains("\"upload150KB\""));
        assert!(json.contains("\"upload500KB\""));
        assert!(json.contains("\"upload1500KB\""));
        assert!(json.contains("\"pureThroughputKBps\""));
        assert!(json.contains("\"aggregateThroughputKBps\""));
        assert!(json.contains("\"grade\":\"S\""));

        // Veto rule: IP drift forces Grade F
        let drift_env = EnvironmentGateResult {
            ip_status: ExitIPStatus::FailDrift,
            ip_detail: "1.1.1.1 -> 2.2.2.2".into(),
            ..Default::default()
        };
        let failed_report = GeminiSpeedTestScorer::evaluate(
            GeminiSpeedTestConfig::default(),
            drift_env,
            vec![round],
            4.2,
        );
        assert_eq!(failed_report.grade, SpeedTestGrade::F);
        assert!(!failed_report.red_line_violations.is_empty());
    }
}
