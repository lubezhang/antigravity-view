// Auto-aligned TypeScript IPC DTOs matching `antigravity-core`, `antigravity-services`, and `src-tauri/src/*`.
// Pay close attention to `snake_case` vs `camelCase`: Account/TokenData/QuotaData preserve exact on-disk `snake_case`,
// while AppConfig, Analytics, SpeedTest, MFA, Events, and Host payloads use `camelCase`.

// ============================================================================
// Account, Token, Quota & Recycle Bin (`snake_case` on Account/Token/Quota)
// ============================================================================

export type AntigravityLaunchClient = 'antigravity' | 'antigravity_ide' | 'cli';

export interface TokenData {
  access_token: string;
  refresh_token: string;
  expires_in: number;
  expiry_timestamp: number;
  token_type: string;
  id_token?: string;
  email?: string;
  session_id?: string;
  project_id?: string;
  is_gcp_tos: boolean;
  oauth_client_key?: string;
  granted_scopes?: string;
}

export interface ModelQuota {
  name: string;
  display_name?: string;
  percentage: number;
  reset_time: string;
  summary_exhausted?: boolean;
}

export interface QuotaSummaryWindow {
  id: string;
  /** "5h" | "weekly" | other */
  period: string;
  percentage: number;
  reset_time: string;
  summary_exhausted?: boolean;
}

export interface QuotaSummaryGroup {
  id: string;
  name: string;
  models: string[];
  windows: QuotaSummaryWindow[];
}

export interface CreditInfo {
  credit_type: string;
  credit_amount?: string;
  minimum_credit_amount_for_usage?: string;
}

export interface QuotaData {
  models: ModelQuota[];
  quota_summary_groups?: QuotaSummaryGroup[];
  credits: CreditInfo[];
  subscription_tier?: string;
  tier_id?: string;
  is_gcp_tos: boolean;
  project_id?: string;
  is_forbidden: boolean;
  queried_with_agy?: boolean;
  quota_data_stale: boolean;
  quota_summary_stale: boolean;
  quota_summary_updated_at?: number;
  last_updated: number;
}

export interface QuotaErrorInfo {
  code?: number;
  message: string;
  reason?: string;
  validation_url?: string;
  appeal_url?: string;
  trajectory_id?: string;
  timestamp: number;
}

export interface AgyQuotaCheckError {
  reason: string;
  detail: string;
  exit_code?: number;
  cli?: string;
}

export interface AgyQuotaCheck {
  started_at: number;
  error?: AgyQuotaCheckError;
  fallback_succeeded: boolean;
}

export interface Account {
  id: string;
  email: string;
  name?: string;
  created_at: number;
  last_used: number;
  last_switched_at?: number;

  tags: string[];
  notes?: string;

  two_factor_secret?: string;
  account_password?: string;
  phone_number?: string;
  mail_url?: string;
  aux_email?: string;

  pending_oauth: boolean;
  disabled: boolean;
  disabled_reason?: string;
  disabled_at?: number;
  protected_models: string[];
  quota_error?: QuotaErrorInfo;
  agy_quota_check?: AgyQuotaCheck;

  token: TokenData;
  quota?: QuotaData;
  usage_updated_at?: number;

  storage_generation?: string;
  egress_proxy_url?: string;
}

export interface AccountGroup {
  id: string;
  name: string;
  sortOrder: number;
  accountIds: string[];
  createdAt: number;
}

export interface RecycleBinItemMeta {
  recycleId: string;
  accountId: string;
  email: string;
  name?: string;
  subscriptionTier?: string;
  deletedAt: number;
  originalStorageGeneration?: string;
}

export interface RecycleBinSnapshot {
  meta: RecycleBinItemMeta;
  account: Account;
}

export type BatchDeleteJobStatus = 'running' | 'paused' | 'completed' | 'cancelled';

export interface BatchDeleteJob {
  id: string;
  status: BatchDeleteJobStatus;
  accountIds: string[];
  completedIds: string[];
  failed: Record<string, string>;
  createdAt: number;
  updatedAt: number;
}

// ============================================================================
// AppConfig & ModelGroupSettings (`camelCase`)
// ============================================================================

export type AppThemeMode = 'system' | 'light' | 'dark';
export type WindowCloseBehavior = 'ask' | 'minimizeToTray' | 'quit';
export type MenuBarQuotaLayout = 'horizontal' | 'stacked';
export type DesktopLayoutPreset = 'software_engineering' | 'knowledge_work';
export type DesktopPermissionPreset = 'request_review' | 'default' | 'auto' | 'turbo';
export type AutoSwitchScopeMode = 'any_group' | 'selected_groups';
export type AutoSwitchAccountScopeMode = 'all_accounts' | 'selected_accounts';
export type AccountViewMode = 'grid' | 'list' | 'compact';

export interface WebDavConfig {
  enabled: boolean;
  serverUrl: string;
  remoteDir: string;
  username: string;
  password: string;
  retentionDays: number;
  allowedDomains: string[];
}

export interface ScheduledBackupConfig {
  enabled: boolean;
  includeAccounts: boolean;
  includeConfig: boolean;
  intervalHours: number;
  retentionDays: number;
  customBackupDir?: string;
  lastBackupAt?: number;
}

export interface AutoSwitchConfig {
  enabled: boolean;
  threshold: number;
  claudeEnabled: boolean;
  claudeThreshold?: number;
  antigravityEnabled: boolean;
  antigravityThreshold?: number;
  windowThresholdsEnabled: boolean;
  fiveHourThreshold: number;
  weeklyThreshold: number;
  creditsEnabled: boolean;
  creditsThreshold: number;
  scopeMode: AutoSwitchScopeMode;
  selectedGroupIds: string[];
  accountScopeMode: AutoSwitchAccountScopeMode;
  selectedAccountIds: string[];
  selectedTags: string[];
  selectedAccountGroupIds: string[];
}

export interface AppConfig {
  antigravityLegacyAppPath: string;
  antigravityAppPath: string;
  antigravityCliPath: string;
  lastLaunchClient: AntigravityLaunchClient;
  lastCliWorkingDir: string;
  defaultTerminalApp: string;
  customBrowserPath: string;
  preferredBrowser: string;

  globalOutboundEnabled: boolean;
  globalProxyEnabled: boolean;
  globalProxyUrl: string;
  platformProxyUrl: string;
  wsEnabled: boolean;
  wsPort: number;
  reportEnabled: boolean;
  reportPort: number;
  reportToken: string;

  autoRefreshMinutes: number;
  currentAccountRefreshMinutes: number;
  currentAccountRefreshOverrides: Record<string, number>;
  launchOnSwitch: boolean;
  dualSwitchNoRestartEnabled: boolean;
  quotaAlertEnabled: boolean;
  quotaAlertThreshold: number;
  autoSwitch: AutoSwitchConfig;

  desktopChineseEnabled: boolean;
  desktopQuotaCapsuleEnabled: boolean;
  desktopLayout: DesktopLayoutPreset;
  desktopPermission: DesktopPermissionPreset;
  showDesktopQuickBar: boolean;

  wakeupOnStartupEnabled: boolean;
  wakeupOnStartupDelaySeconds: number;
  wakeupOverridePlugin: boolean;
  wakeupTransportMode: string;

  menuBarQuotaEnabled: boolean;
  menuBarQuotaLayout: MenuBarQuotaLayout;
  menuBarShowAccountPrefix: boolean;
  menuBarAntigravityMetric: string;
  floatingCardShowOnStartup: boolean;
  floatingCardAlwaysOnTop: boolean;
  floatingCardMinimal: boolean;
  floatingCardBackgroundOpacity: number;
  floatingCardConfirmOnClose: boolean;
  floatingCardPositionX?: number;
  floatingCardPositionY?: number;

  autoImportFromLocalEnabled: boolean;
  scheduledBackup: ScheduledBackupConfig;
  webdav: WebDavConfig;
  customAntigravityDataDir: string;

  updater: UpdaterConfig;

  language: string;
  themeMode: AppThemeMode;
  accentColorHex: string;
  uiScale: number;
  reduceMotion: boolean;
  privacyMode: boolean;
  launchAtLogin: boolean;
  startMinimized: boolean;
  defaultPage: string;
  closeBehavior: WindowCloseBehavior;
  accountsViewMode: AccountViewMode;
  mainWindowFrame?: number[];
}

export interface ModelGroupSettings {
  groupMappings: Record<string, string>;
  groupNames: Record<string, string>;
  groupOrder: string[];
  updatedAt: number;
  updatedBy: string;
}

// ============================================================================
// Client Detection, Switching & Quota Refresh
// ============================================================================

export interface SemVer {
  major: number;
  minor: number;
  patch: number;
}

export type ClientAuthMode = 'systemCredential' | 'legacyStateDb';

export interface InstalledClientInfo {
  client: AntigravityLaunchClient;
  installed: boolean;
  path?: string;
  version?: string;
  semVer?: SemVer;
  authMode: ClientAuthMode;
  source: string;
}

export interface DetectedClientsPayload {
  desktop?: InstalledClientInfo;
  ide?: InstalledClientInfo;
  cli?: InstalledClientInfo;
}

export interface SwitchExecutionResult {
  account: Account;
  client: AntigravityLaunchClient;
  localWriteSucceeded: boolean;
  seamlessSwitchUsed: boolean;
  launchedPid?: number;
  launchOnlyRetryAvailable: boolean;
  warnings: string[];
}

export interface SwitchHistoryEntry {
  id: string;
  timestamp: number;
  targetAccountId: string;
  targetEmail: string;
  client: AntigravityLaunchClient;
  triggerType: string;
  triggerSource: string;
  localWriteSucceeded: boolean;
  localWriteDurationMs: number;
  seamlessSwitchAttempted: boolean;
  seamlessSwitchSucceeded?: boolean;
  totalDurationMs: number;
  errorStage?: string;
  errorCode?: string;
  errorMessage?: string;
  autoSwitchReason?: string;
  autoSwitchThreshold?: number;
  autoSwitchHitGroup?: string;
  autoSwitchCredits?: number;
  autoSwitchCandidateCount?: number;
}

export interface QuotaRefreshBatchResult {
  refreshedCount: number;
  failedCount: number;
  skippedCount: number;
}

export interface RefreshStatePayload {
  isRefreshingAll: boolean;
  refreshingAccountIds: string[];
  recentlyRefreshedAccountIds: string[];
  switchingAccountId?: string;
}

// ============================================================================
// Auth, OAuth, Import & Refresh Token Extraction
// ============================================================================

export interface InstalledBrowser {
  id: string;
  name: string;
  appPath: string;
}

export interface OAuthStartResult {
  authUrl: string;
  redirectUri: string;
  state: string;
}

export interface BatchImportReport {
  importedCount: number;
  updatedCount: number;
  pendingDraftCount: number;
  skippedCount: number;
  errors: string[];
}

export type TierClass = 'FREE' | 'PRO' | 'ULTRA' | 'UNKNOWN';

export interface NormalizedTier {
  tierClass: TierClass;
  label: string;
}

export type RefreshTokenSource =
  | 'account_store'
  | 'local_standalone_fallback'
  | 'local_cli_fallback'
  | 'local_ide_state_db'
  | 'local_keychain'
  | 'missing';

export type RefreshTokenExportFormat = 'email_and_token' | 'token_only' | 'json';

export interface ExtractedRefreshToken {
  accountId: string;
  email: string;
  name?: string;
  tier: NormalizedTier;
  isCurrent: boolean;
  isDisabled: boolean;
  pendingOauth: boolean;
  refreshToken: string;
  source: RefreshTokenSource;
  tags: string[];
}

export interface ExternalImportDeepLink {
  provider: string;
  payload?: string;
  importUrl?: string;
  autoSubmit: boolean;
  autoActivate: boolean;
}

// ============================================================================
// Token Usage, Analytics, Calibration, Forecast & Paid Runway
// ============================================================================

export interface TokenTotals {
  inputTokens: number;
  outputTokens: number;
  thinkingTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
}

export type ConversationSessionType = 'main' | 'subagent' | 'other';

export interface TokenCallRecord {
  id: string;
  conversationId: string;
  conversationTitle: string;
  sessionType: ConversationSessionType;
  sourceKind: string;
  workspaceName: string;
  workspacePath: string;
  stepIndex: number;
  timestampMs: number;
  modelId: string;
  exact: TokenTotals;
  estimatedOutputTokens: number;
  costUsd: number;
  cacheSavingsUsd: number;
  ttftSeconds?: number;
}

export interface TurnUsageRecord {
  stepIndex: number;
  timestampMs: number;
  modelId: string;
  exact?: TokenTotals;
  estimatedOutputTokens: number;
  ttftSeconds?: number;
  streamingDurationSeconds?: number;
  costUsd: number;
  cacheSavingsUsd: number;
  messageId?: string;
}

export interface ToolUsageCount {
  name: string;
  count: number;
}

export interface ConversationAuditDetail {
  conversationId: string;
  turns: TurnUsageRecord[];
  peakContextTokens: number;
  contextWindowLimit: number;
  compactionStepIndices: number[];
  topTools: ToolUsageCount[];
  activeFiles: string[];
  childConversationIds: string[];
}

export interface TokenSnapshotSummary {
  scannedAtMs: number;
  scanDurationMs: number;
  scannedRoots: string[];
  conversationCount: number;
  callCount: number;
  exactTotals: TokenTotals;
  estimatedOutputTokens: number;
  totalCostUsd: number;
  totalCacheSavingsUsd: number;
}

export type TokenTimeRange = 'all' | 'today' | '7d' | '30d' | '90d' | '365d';
export type TokenSessionTypeFilter = 'all' | 'main' | 'subagent' | 'other';
export type TokenTrendMetric =
  | 'total'
  | 'input'
  | 'thinking'
  | 'output'
  | 'cache'
  | 'calls'
  | 'cache_hit_rate';

export interface TokenUsageFilterState {
  timeRange: TokenTimeRange;
  sessionType: TokenSessionTypeFilter;
  modelId?: string;
  workspaceName?: string;
  includeCache: boolean;
  searchText: string;
}

export interface TokenUsageQuery {
  filter: TokenUsageFilterState;
  callsPage?: number;
  callsPageSize?: number;
  modelsPage?: number;
  modelsPageSize?: number;
  workspacesPage?: number;
  workspacesPageSize?: number;
  conversationsPage?: number;
  conversationsPageSize?: number;
}

export interface PageSlice<T> {
  items: T[];
  page: number;
  pageSize: number;
  totalItems: number;
  totalPages: number;
}

export interface DailyTrendPoint {
  id: string;
  dateMs: number;
  shortDateLabel: string;
  totalTokens: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheTokens: number;
  cacheReadTokens: number;
  callCount: number;
  cacheHitRate: number;
}

export interface HeatmapDayCell {
  id: string;
  dateMs: number;
  weekIndex: number;
  weekdayIndex: number;
  totalTokens: number;
  callCount: number;
  level: number;
  isToday: boolean;
}

export interface ModelDistributionRow {
  modelId: string;
  displayName: string;
  providerName: string;
  callCount: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheTokens: number;
  totalTokens: number;
  costUsd: number;
  share: number;
}

export interface WorkspaceDistributionRow {
  workspaceName: string;
  workspacePath: string;
  conversationCount: number;
  callCount: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheTokens: number;
  totalTokens: number;
}

export interface SessionTypeDistributionRow {
  sessionType: ConversationSessionType;
  conversationCount: number;
  callCount: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheTokens: number;
  totalTokens: number;
  share: number;
}

export interface ConversationDetailRow {
  id: string;
  title: string;
  sessionType: ConversationSessionType;
  sourceKind: string;
  workspaceName: string;
  workspacePath: string;
  primaryModelId: string;
  primaryModelDisplayName: string;
  lastModifiedMs: number;
  callCount: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheTokens: number;
  totalTokens: number;
  costUsd: number;
  isEmptyCalls: boolean;
}

export interface PaginatedTokenUsageReport {
  revision: number;
  totalTokens: number;
  allExactTotalTokens: number;
  inputTokens: number;
  thinkingTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  cacheTokens: number;
  nonCacheTokens: number;
  estimatedOutputTokens: number;
  conversationCount: number;
  callCount: number;
  avgTokensPerCall: number;
  cacheHitRate: number;
  totalCostUsd: number;
  cacheSavingsUsd: number;

  dailyTrend: DailyTrendPoint[];
  heatmap365: HeatmapDayCell[];
  heatmapStartDate: string;
  heatmapEndDate: string;
  sessionTypeRows: SessionTypeDistributionRow[];

  callsPage: PageSlice<TokenCallRecord>;
  modelsPage: PageSlice<ModelDistributionRow>;
  workspacesPage: PageSlice<WorkspaceDistributionRow>;
  conversationsPage: PageSlice<ConversationDetailRow>;

  availableModels: string[];
  availableWorkspaces: string[];
}

export interface TokenMix {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
}

export interface BenchmarkModelCapacity {
  modelId: string;
  displayName: string;
  blendedUsdPerMillion: number;
  fullWeeklyTokens?: number;
  fullFiveHourTokens?: number;
  remainingTokens?: number;
}

export interface QuotaCalibrationResult {
  attributionMode: string;
  crossAccountContaminated: boolean;
  confidence: string;
  weeklyDrop: number;
  fiveHourDrop: number;
  geminiCostUsd: number;
  thirdPartyCostUsd: number;
  bestWeeklyUsd?: number;
  bestFiveHourUsd?: number;
  mixIsObserved: boolean;
  tokenMix: TokenMix;
  benchmarks: BenchmarkModelCapacity[];
  calibrationSpanHours: number;
  thirdPartyWeeklyDrop: number;
  thirdPartyFiveHourDrop: number;
  bestThirdPartyWeeklyUsd?: number;
  bestThirdPartyFiveHourUsd?: number;
}

export type ForecastCoverageStatus = 'covered' | 'gap' | 'unknown';

export interface ForecastAccountContribution {
  accountId: string;
  email: string;
  tokensProvided: number;
  resetEventsMs: number[];
}

export interface ForecastSlot {
  label: string;
  startMs: number;
  endMs: number;
  demandTokens: number;
  coveredTokens: number;
  status: ForecastCoverageStatus;
}

export interface ForecastDay {
  dayOffset: number;
  dayStartMs: number;
  dayEndMs: number;
  status: ForecastCoverageStatus;
  demandTokens: number;
  coveredTokens: number;
  resetTimestampsMs: number[];
  contributions: ForecastAccountContribution[];
  todaySlots: ForecastSlot[];
}

export interface ProQuotaForecastResult {
  generatedAtMs: number;
  nextRefreshAtMs: number;
  dailyDemandTokens: number;
  estimatedWeeklyPoolTokens: number;
  estimatedShortPoolTokens: number;
  eligibleAccountCount: number;
  days: ForecastDay[];
  unavailableReason?: string;
}

export type RunwayBurnRateWindow = 'auto' | '15m' | '1h' | 'today' | '24h' | '7d';
export type RunwayQuotaPool = 'gemini' | 'claude';
export type RunwayCapacitySource = 'calibrated' | 'priorEstimate';
export type RunwayBottleneck = 'none' | 'fiveHourRateLimited' | 'weeklyExhausted' | 'mixed';
export type RunwayHealthLevel =
  | 'sustainable'
  | 'healthy'
  | 'warning'
  | 'critical'
  | 'unavailable';

export interface RunwayBurnRateSnapshot {
  window: RunwayBurnRateWindow;
  windowStartMs: number;
  windowEndMs: number;
  effectiveHours: number;
  callCount: number;
  totalTokens: number;
  nonCacheTokens: number;
  totalCostUsd: number;
  tokensPerHour: number;
  nonCacheTokensPerHour: number;
  usdPerHour: number;
  callsPerHour: number;
  geminiUsdPerHour: number;
  claudeUsdPerHour: number;
}

export interface PaidAccountRunwayContribution {
  accountId: string;
  email: string;
  tierLabel: string;
  tierClass: TierClass;
  capacityMultiplier: number;
  shortFraction: number;
  weeklyFraction: number;
  hasWeeklyWindow: boolean;
  shortResetAtMs?: number;
  weeklyResetAtMs?: number;
  shortCapacityUsd: number;
  weeklyCapacityUsd: number;
  immediateAvailableUsd: number;
  pendingLocalDeductionUsd: number;
  stockRunwayHours?: number;
  isExhaustedNow: boolean;
  isWeeklyBlockedNow: boolean;
}

export interface PaidAccountTierSummary {
  label: string;
  count: number;
  multiplier: number;
}

export interface PaidAccountRunwayEstimate {
  generatedAtMs: number;
  requestedWindow: RunwayBurnRateWindow;
  activeBurnRate: RunwayBurnRateSnapshot;
  instant15mBurnRate: RunwayBurnRateSnapshot;
  bindingPool: RunwayQuotaPool;
  bindingPoolUsdPerHour: number;
  capacitySource: RunwayCapacitySource;
  proFiveHourCapacityUsd: number;
  proWeeklyCapacityUsd: number;
  calibrationSpanHours?: number;
  calibrationWeeklyDrop: number;
  calibrationFiveHourDrop: number;
  calibrationConfidence?: string;
  pendingLocalDeductionUsd: number;

  totalManagedAccounts: number;
  eligiblePaidCount: number;
  ignoredFreeCount: number;
  ignoredUnknownCount: number;
  unavailablePaidCount: number;
  tierBreakdown: PaidAccountTierSummary[];

  totalImmediateAvailableUsd: number;
  totalShortPoolCapacityUsd: number;
  totalWeeklyPoolCapacityUsd: number;
  weeklyRegenUsdPerHour: number;
  steadyStateLoadRatio?: number;

  stockRunwayHours?: number;
  continuousRunwayHours?: number;
  isSustainable: boolean;
  horizonHours: number;
  estimatedExhaustedAtMs?: number;
  nextRecoveryAtMs?: number;
  bottleneck: RunwayBottleneck;
  healthLevel: RunwayHealthLevel;
  unavailableReason?: string;

  accountContributions: PaidAccountRunwayContribution[];
}

export interface RehydrateHookStatus {
  enabled: boolean;
  pythonPath?: string;
  pythonVersion?: string;
  scriptInstalled: boolean;
  hooksJsonPath: string;
}

// ============================================================================
// Gemini Speed Test & Idle Keep-Alive
// ============================================================================

export type GeminiSpeedTestEndpoint =
  | 'daily_cloudcode'
  | 'prod_cloudcode'
  | 'generativelanguage';

export type SpeedTestNetworkMode = 'system_proxy' | 'custom_proxy' | 'direct';

export interface GeminiSpeedTestConfig {
  endpoint: GeminiSpeedTestEndpoint;
  networkMode: SpeedTestNetworkMode;
  customProxyURL: string;
  expectedExitIP: string;
  routeLabel: string;
  stabilityDoubleRound: boolean;
  includeDownlinkCheck: boolean;
  requestTimeoutSeconds: number;
}

export interface ProxyProcessHealth {
  processName: string;
  pid: number;
  cpuPercent: number;
  memoryPercent: number;
}

export type ExitIPStatus =
  | 'pass'
  | 'warningDualStack'
  | 'failDrift'
  | 'failDualStackLeak'
  | 'failUnreachable';

export interface EnvironmentGateResult {
  detectedSystemProxy?: string;
  effectiveNetworkSummary: string;
  proxyProcesses: ProxyProcessHealth[];
  highCpuWarning: boolean;
  ipv4Samples: string[];
  dualStackSamples: string[];
  primaryExitIP?: string;
  expectedExitIP?: string;
  ipStatus: ExitIPStatus;
  ipDetail: string;
}

export interface SpeedProbeMetrics {
  label: string;
  payloadBytes: number;
  estimatedTokensLabel?: string;
  succeeded: boolean;
  timedOut: boolean;
  httpStatus?: number;
  protocolName?: string;
  reusedConnection: boolean;
  dnsSeconds: number;
  tcpSeconds: number;
  tlsSeconds: number;
  handshakeSeconds: number;
  warmTransferSeconds: number;
  totalSeconds: number;
  pureThroughputKBps: number;
  errorMessage?: string;
}

export interface ConcurrencyBurstResult {
  concurrency: number;
  payloadBytesEach: number;
  succeededCount: number;
  failedCount: number;
  minSeconds: number;
  medianSeconds: number;
  maxSeconds: number;
  wallSeconds: number;
  aggregateThroughputKBps: number;
  probes: SpeedProbeMetrics[];
}

export interface SpeedTestRoundResult {
  roundIndex: number;
  coldHandshake: SpeedProbeMetrics;
  upload150KB: SpeedProbeMetrics;
  upload500KB: SpeedProbeMetrics;
  upload1500KB: SpeedProbeMetrics;
  concurrencyBurst: ConcurrencyBurstResult;
  downlinkCheck?: SpeedProbeMetrics;
  roundScore: number;
}

export type IdleKeepAliveMode = 'h2_pool_reuse' | 'custom_delayed_endpoint';

export interface IdleKeepAliveResult {
  mode: IdleKeepAliveMode;
  targetDescription: string;
  idleDurationSeconds: number;
  survived: boolean;
  reusedConnection: boolean;
  probeLatencySeconds: number;
  httpStatus?: number;
  detail: string;
  testedAt: number;
}

export type SpeedTestGrade = 'S' | 'A' | 'B' | 'C' | 'F';

export interface GeminiSpeedTestReport {
  id: string;
  createdAt: number;
  durationSeconds: number;
  config: GeminiSpeedTestConfig;
  environment: EnvironmentGateResult;
  rounds: SpeedTestRoundResult[];
  redLineViolations: string[];
  warnings: string[];
  finalScore: number;
  stabilityVariance?: number;
  grade: SpeedTestGrade;
  diagnosisSummary: string;
  recommendations: string[];
}

export type SpeedTestStage =
  | 'environmentGate'
  | 'coldHandshake'
  | 'warmUpload150KB'
  | 'warmUpload500KB'
  | 'warmUpload1500KB'
  | 'concurrencyBurst'
  | 'downlinkCheck'
  | 'scoring';

export interface SpeedTestProgressSnapshot {
  stage: SpeedTestStage;
  roundIndex: number;
  totalRounds: number;
  fractionCompleted: number;
  statusMessage: string;
  partialEnvironment?: EnvironmentGateResult;
  partialCold?: SpeedProbeMetrics;
  partialUpload150KB?: SpeedProbeMetrics;
  partialUpload500KB?: SpeedProbeMetrics;
  partialUpload1500KB?: SpeedProbeMetrics;
  partialConcurrency?: ConcurrencyBurstResult;
  partialDownlink?: SpeedProbeMetrics;
}

export interface SpeedTestStatePayload {
  config: GeminiSpeedTestConfig;
  history: GeminiSpeedTestReport[];
  currentReport?: GeminiSpeedTestReport;
  progress?: SpeedTestProgressSnapshot;
  isRunning: boolean;
  detectedSystemProxy?: string;
  idleKeepAliveResult?: IdleKeepAliveResult;
  isRunningIdleKeepAlive: boolean;
  idleKeepAliveElapsed: number;
  idleKeepAliveTotal: number;
  idleKeepAliveStatusText: string;
}

// ============================================================================
// 2FA/MFA Vault & Backup / WebDAV
// ============================================================================

export interface MfaVaultEntry {
  id: string;
  label: string;
  issuer?: string;
  accountEmail?: string;
  secret: string;
  digits: number;
  period: number;
  notes?: string;
  createdAt: number;
  updatedAt: number;
}

export interface WebDavRemoteBackupItem {
  filename: string;
  sizeBytes?: number;
  modifiedAt?: string;
}

export type BackupMigrationStage =
  | 'scanning'
  | 'copying'
  | 'verifying'
  | 'switching'
  | 'cleaning'
  | 'completed'
  | 'cancelled';

export interface BackupMigrationProgress {
  stage: BackupMigrationStage;
  processedFiles: number;
  totalFiles: number;
  totalBytes: number;
}

// ============================================================================
// Proxy Routes, Multi-Instance & Wakeup / Verification
// ============================================================================

export type AccountProxyRouteMode =
  | 'follow'
  | 'direct'
  | 'catalogNode'
  | 'directUpstream'
  | 'legacy';

export interface ProxyRouteReference {
  sourceId: string;
  sourceName: string;
  itemId: string;
  groupId?: string;
  name: string;
  selections?: Record<string, string>;
}

export interface AccountProxyRouteView {
  accountId: string;
  mode: AccountProxyRouteMode;
  displayLabel: string;
  hasAuthentication: boolean;
  isStale: boolean;
  errorCode?: string;
  loopbackPort?: number;
  directHostPort?: string;
  directScheme?: string;
  reference?: ProxyRouteReference;
}

export type InstanceRegistryKind = 'antigravity_legacy_instances.json' | 'instances.json';
export type InstanceLaunchMode = 'app' | 'cli';

export interface InstanceViewItem {
  id: string;
  kind: InstanceRegistryKind;
  isDefault: boolean;
  name: string;
  userDataDir: string;
  workingDir?: string;
  extraArgs: string;
  bindAccountId?: string;
  launchMode: InstanceLaunchMode;
  managedDirectory: boolean;
  running: boolean;
  initialized: boolean;
  activePid?: number;
}

export type WakeupTriggerKind =
  | 'fixed_time'
  | 'interval'
  | 'crontab'
  | 'wake_on_reset'
  | 'startup';

export type WakeupTransportMode = 'acp' | 'client_gateway' | 'clientless';

export interface WakeupTaskRule {
  id: string;
  name: string;
  enabled: boolean;
  triggerKind: WakeupTriggerKind;
  accountIds: string[];
  models: string[];
  prompt: string;
  maxOutputTokens: number;
  fixedHour: number;
  fixedMinute: number;
  weekdays: number[];
  intervalHours: number;
  windowStartHour?: number;
  windowEndHour?: number;
  cronExpression?: string;
  weeklyResetOnly: boolean;
  resetCooldownMinutes: number;
  fallbackHour?: number;
  fallbackMinute?: number;
  startupDelayMinutes: number;
  requireConfirmation: boolean;
  confirmationTimeoutMinutes: number;
  createdAt: number;
  updatedAt: number;
}

export type VerificationStatus =
  | 'idle'
  | 'success'
  | 'verification_required'
  | 'tos_violation'
  | 'auth_expired'
  | 'failed';

export interface AccountVerificationResult {
  accountId: string;
  email: string;
  status: VerificationStatus;
  message?: string;
  validationUrl?: string;
  appealUrl?: string;
  trajectoryId?: string;
  durationMs: number;
  checkedAt: number;
}

export interface VerificationBatchRecord {
  id: string;
  startedAt: number;
  finishedAt: number;
  model: string;
  results: AccountVerificationResult[];
}

// ============================================================================
// Bootstrap & Tauri Event Payloads
// ============================================================================

export interface BootstrapPayload {
  config: AppConfig;
  accounts: Account[];
  currentAccountId?: string;
  accountGroups: AccountGroup[];
  modelGroupSettings: ModelGroupSettings;
  clients: DetectedClientsPayload;
  mfaEntries: MfaVaultEntry[];
  switchHistory: SwitchHistoryEntry[];
  rehydrateStatus: RehydrateHookStatus;
  activeWsPort?: number;
  activeReportPort?: number;
  tokenSnapshotSummary: TokenSnapshotSummary;
  defaultTokenReport: PaginatedTokenUsageReport;
  calibrationResult?: QuotaCalibrationResult;
  forecastResult?: ProQuotaForecastResult;
  runwayWindow: RunwayBurnRateWindow;
  paidRunwayEstimate: PaidAccountRunwayEstimate;
  speedTestState: SpeedTestStatePayload;
  refreshState: RefreshStatePayload;
  cockpitToolsDetected: boolean;
  installedBrowsers: InstalledBrowser[];
  dataDir: string;
  updaterSnapshot: UpdaterSnapshotPayload;
}

export interface AccountsChangedEvent {
  accounts: Account[];
  currentAccountId?: string;
  accountGroups: AccountGroup[];
  modelGroupSettings: ModelGroupSettings;
  switchHistory: SwitchHistoryEntry[];
}

export interface TokenUsageUpdatedEvent {
  summary: TokenSnapshotSummary;
  defaultReport: PaginatedTokenUsageReport;
  calibrationResult?: QuotaCalibrationResult;
  forecastResult?: ProQuotaForecastResult;
  runwayWindow: RunwayBurnRateWindow;
  paidRunwayEstimate: PaidAccountRunwayEstimate;
}

export interface SpeedTestFinishedEvent {
  report?: GeminiSpeedTestReport;
  history: GeminiSpeedTestReport[];
  error?: string;
  cancelled: boolean;
}

export interface IdleKeepAliveTickEvent {
  elapsed: number;
  total: number;
  statusText: string;
  running: boolean;
}

export interface IdleKeepAliveFinishedEvent {
  result?: IdleKeepAliveResult;
  error?: string;
  cancelled: boolean;
}

export interface OAuthStatusEvent {
  stage: 'started' | 'succeeded' | 'cancelled' | 'failed';
  authUrl?: string;
  redirectUri?: string;
  account?: Account;
  error?: string;
}

export interface MfaChangedEvent {
  entries: MfaVaultEntry[];
}

export interface RecycleBinChangedEvent {
  items: RecycleBinSnapshot[];
  activeJob?: BatchDeleteJob;
}

export interface ToastEvent {
  message: string;
  kind: 'info' | 'success' | 'warning' | 'error';
}

export interface VerificationProgressEvent {
  result: AccountVerificationResult;
  completed: number;
  total: number;
}

// ============================================================================
// Auto Updater
// ============================================================================

export type UpdateChannel = 'stable' | 'beta';

export interface UpdaterConfig {
  autoCheckEnabled: boolean;
  autoDownloadEnabled: boolean;
  checkIntervalHours: number;
  channel: UpdateChannel;
  customMirrorPrefix: string;
  customProxyUrl: string;
  skippedVersion?: string;
  remindLaterUntilMs?: number;
  lastCheckedAtMs?: number;
  lastNotifiedVersion?: string;
}

export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  releaseDate?: string;
  releaseNotes: string;
  downloadUrl: string;
  releasePageUrl: string;
  targetPlatform: string;
}

export interface DownloadProgress {
  downloadedBytes: number;
  totalBytes?: number;
  percent?: number;
  speedBytesPerSec: number;
}

export type UpdateErrorCode =
  | 'outbound_disabled'
  | 'network_unreachable'
  | 'proxy_error'
  | 'timeout'
  | 'manifest_not_found'
  | 'manifest_invalid'
  | 'signature_mismatch'
  | 'disk_space_insufficient'
  | 'read_only_install_location'
  | 'sidecar_file_locked'
  | 'install_failed'
  | 'cancelled'
  | 'not_configured';

export interface UpdateError {
  code: UpdateErrorCode;
  message: string;
  detail?: string;
  recoverable: boolean;
  fallbackAction?: string;
}

export type UpdateState =
  | { status: 'idle' }
  | { status: 'checking'; manual: boolean }
  | { status: 'upToDate'; checkedAtMs: number }
  | { status: 'updateAvailable'; info: UpdateInfo }
  | { status: 'downloading'; info: UpdateInfo; progress: DownloadProgress }
  | { status: 'readyToInstall'; info: UpdateInfo; sha256: string }
  | { status: 'installing'; info: UpdateInfo }
  | { status: 'error'; error: UpdateError; info?: UpdateInfo };

export interface UpdaterSnapshotPayload {
  currentVersion: string;
  buildNumber: string;
  targetPlatform: string;
  state: UpdateState;
  config: UpdaterConfig;
  effectiveProxySummary: string;
  releasePageUrl: string;
  justUpgradedVersion?: string;
}

export interface UpdaterOpenDialogEvent {
  source: string;
}
