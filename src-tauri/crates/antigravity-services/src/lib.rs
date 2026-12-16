//! Antigravity Services: OAuth, account switch coordinator, quota scheduler, CDP, token scanner, speedtest, proxy, wakeup, integrations.

pub mod auth;
pub mod backup;
pub mod cdp;
pub mod client;
pub mod error;
pub mod integrations;
pub mod network;
pub mod proxy;
pub mod quota;
pub mod token_usage;
pub mod wakeup;

pub use error::{ServiceError, ServiceResult};
