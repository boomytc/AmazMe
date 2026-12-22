//! Harness drivers, local discovery, git/workspace helpers, and desktop bridge server for AmazMe.

pub mod acp;
pub mod bridge;
pub mod discovery;
pub mod dsh;
pub mod git;
pub mod pi_rpc;

use std::collections::HashMap;
use std::sync::Arc;

use amazme_core::{DiscoveredHarness, HarnessDriver, HarnessKind, HarnessProtocol};

pub use acp::{AcpConfig, AcpDriver};
pub use bridge::{
    BridgeEnv, BridgeHttpResponse, BridgeOpenPayload, BridgeStatusPayload, DesktopBridgeServer,
    ENV_BRIDGE_TOKEN, ENV_BRIDGE_URL, ENV_SESSION_ID, bridge_http_request,
    format_explicit_desktop_context,
};
pub use discovery::{
    discover_harnesses, discover_harnesses_async, discover_harnesses_async_with_custom,
    discover_harnesses_with_custom,
};
pub use dsh::{DshConfig, DshDriver};
pub use git::{
    DEFAULT_MAX_FILE_BYTES, WorkspaceFileContent, WorkspaceTreeEntry, current_branch,
    git_dirty_count, read_workspace_file, scan_workspace_tree, workspace_git_diff,
};
pub use pi_rpc::{PiForkMessage, PiRpcConfig, PiRpcDriver, PiRpcState};

/// Central registry holding active harness drivers keyed by [`HarnessKind`].
#[derive(Default)]
pub struct HarnessRegistry {
    drivers: HashMap<HarnessKind, Arc<dyn HarnessDriver>>,
}

impl HarnessRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a registry pre-populated from local discovery results and an optional [`BridgeEnv`].
    pub fn from_discovered(
        discovered: &[DiscoveredHarness],
        bridge_env: Option<BridgeEnv>,
    ) -> Self {
        let mut registry = Self::new();
        for item in discovered {
            if !item.available || item.protocol == HarnessProtocol::Unknown {
                continue;
            }
            let Some(command) = item.command.clone() else {
                continue;
            };
            match item.protocol {
                HarnessProtocol::PiRpc => {
                    let driver = PiRpcDriver::new(PiRpcConfig {
                        binary_path: command,
                        bridge_env: bridge_env.clone(),
                        ..PiRpcConfig::default()
                    });
                    registry.register(Arc::new(driver));
                }
                HarnessProtocol::DshAcp => {
                    let driver = DshDriver::new(DshConfig {
                        binary_path: command,
                        args: item.args.clone(),
                        bridge_env: bridge_env.clone(),
                        ..DshConfig::default()
                    });
                    registry.register(Arc::new(driver));
                }
                HarnessProtocol::Acp => {
                    let mut cfg =
                        AcpConfig::new(item.display_name.clone(), command, item.args.clone());
                    cfg.kind = item.kind.clone();
                    cfg.capabilities = item.capabilities;
                    cfg.bridge_env = bridge_env.clone();
                    registry.register(Arc::new(AcpDriver::new(cfg)));
                }
                HarnessProtocol::Unknown => {}
            }
        }
        registry
    }

    pub fn register(&mut self, driver: Arc<dyn HarnessDriver>) {
        self.drivers.insert(driver.kind(), driver);
    }

    pub fn get(&self, kind: &HarnessKind) -> Option<Arc<dyn HarnessDriver>> {
        self.drivers.get(kind).cloned()
    }

    pub fn kinds(&self) -> Vec<HarnessKind> {
        self.drivers.keys().cloned().collect()
    }

    pub fn all(&self) -> impl Iterator<Item = &Arc<dyn HarnessDriver>> {
        self.drivers.values()
    }
}
