//! Wakeup error classifier, 3-channel wakeup transports (ACP / Gateway / Clientless SSE),
//! 5-field Crontab matcher, 30s background wakeup scheduler, and concurrency-3 batch verification.

pub mod error_classifier;
pub mod scheduler;
pub mod transports;

pub use error_classifier::{ClassifiedWakeupError, WakeupErrorClassifier};
pub use scheduler::{
    SimpleCronMatcher, VerificationProgressHandler, WakeupSchedulerAndVerificationService,
};
pub use transports::{WakeupPromptResult, WakeupTransportCoordinator};
