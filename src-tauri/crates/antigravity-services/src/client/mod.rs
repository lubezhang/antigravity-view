//! Client detection, macOS Keychain & `agy --hub` management, process control,
//! atomic `state.vscdb` injection, verified `agy` CLI installation, multi-instance management,
//! and global single-flight account switching.

pub mod agy_installer_and_instances;
pub mod detector;
pub mod keychain_and_hub;
pub mod process_controller;
pub mod switch_coordinator;
pub mod vscdb_injector;

pub use agy_installer_and_instances::{
    AgyCliInstaller, AgyCliLauncher, AgyInstallProgress, InstanceManagerService,
    OrphanCleanupResult, OrphanDirectoryCandidate,
};
pub use detector::{
    ClientAuthMode, ClientAuthStorageMode, ClientDetector, InstalledClientInfo, SemVer,
};
pub use keychain_and_hub::{
    AgyCliTokenSyncPolicy, AgyHubController, AgyHubProcessSnapshot, MacOSCredentialService,
    SharedCredentialPayload, SharedCredentialToken,
};
pub use process_controller::{MacOSProcessController, RunningClientProcess};
pub use switch_coordinator::{
    AccountSwitchCoordinator, AutoSwitchMeta, CdpAllocatorHook, OnAccountSwitchedHook,
    ProxyResolverHook, SeamlessDispatcherHook, SwitchErrorCode, SwitchExecutionResult, SwitchHooks,
    SwitchRequest,
};
pub use vscdb_injector::StateVscdbInjector;
