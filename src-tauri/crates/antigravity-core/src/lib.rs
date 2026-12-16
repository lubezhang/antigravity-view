//! Antigravity Core domain models, crypto, storage, protobuf, and pure engines.

pub mod crypto;
pub mod domain;
pub mod error;
pub mod models;
pub mod paths;
pub mod protobuf;
pub mod storage;

pub use error::{CoreError, CoreResult};
pub use paths::{DataPaths, DataRootPreference};
