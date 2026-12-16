//! Local Antigravity token usage scanning, analytics aggregation, account attribution sampling,
//! and post-compact context rehydration hook management.

pub mod analytics;
pub mod attribution_and_rehydrate;
pub mod scanner;

pub use analytics::{
    ConversationDetailRow, DailyTrendPoint, HeatmapDayCell, ModelDistributionRow, PageSlice,
    PaginatedTokenUsageReport, SessionTypeDistributionRow, TokenSessionTypeFilter, TokenTimeRange,
    TokenTrendMetric, TokenUsageAnalytics, TokenUsageFilterState, TokenUsageQuery,
    TokenUsageReport, WorkspaceDistributionRow,
};
pub use attribution_and_rehydrate::{
    AccountAttributionSampler, RehydrateHookService, RehydrateHookStatus,
};
pub use scanner::{ScanRoot, TokenUsageScanner};
