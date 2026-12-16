//! Authentication, OAuth 2.0, local callback server, multi-source account import,
//! local watcher, mail pickup OTP, and refresh token extraction.

pub mod account_import;
pub mod google_oauth;
pub mod local_watcher_and_otp;
pub mod oauth_callback;
pub mod rt_extractor;

pub use account_import::{AccountImportService, BatchImportReport};
pub use google_oauth::{GoogleOAuthService, GoogleUserInfo, OAuthTokenExchangeResponse};
pub use local_watcher_and_otp::{
    LocalAutoImportWatcher, MailPickupOtpResult, MailPickupOtpService, OtpChangeStatus,
};
pub use oauth_callback::{
    InstalledBrowser, OAuthCallbackResult, OAuthCallbackServer, OAuthCallbackStartInfo,
};
pub use rt_extractor::{
    ExtractedRefreshToken, RefreshTokenExportFormat, RefreshTokenExtractor, RefreshTokenSource,
};
