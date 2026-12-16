//! Network diagnostics and 3-layer Gemini / Antigravity model speed test service.

pub mod speed_test;

pub use speed_test::{
    GeminiSpeedTestService, ParsedProxyConfig, SystemProxySettings,
};
