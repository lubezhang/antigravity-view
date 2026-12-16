//! Three-channel quota fetch & refresh scheduling:
//! - Primary: isolated `agy` CLI (`AgyCliQuotaFetcher`)
//! - Fallback: Cloud Code HTTP API (`CloudCodeHttpClient`)
//! - Live sync exemption: Desktop CDP Composer Capsule 90s TTL (`QuotaRefreshScheduler`)

pub mod agy_cli_fetcher;
pub mod cloud_code_client;
pub mod refresh_scheduler;

pub use agy_cli_fetcher::{
    AgyCliQuotaError, AgyCliQuotaFetcher, AgyCliQuotaResult, MergedSubscriptionMetadata,
    SharedCredentialInnerToken, SharedCredentialPayload,
};
pub use cloud_code_client::{
    CloudCodeHttpClient, CloudCodeQuotaFetchResult, LoadCodeAssistResult,
};
pub use refresh_scheduler::{
    AutoSwitchExecutionResult, AutoSwitchHandler, AutoSwitchRequest, AutoSwitchTriggerMetadata,
    NotificationHandler, OnChangedHandler, ProxyEnvResolver, QuotaRefreshBatchResult,
    QuotaRefreshScheduler,
};
