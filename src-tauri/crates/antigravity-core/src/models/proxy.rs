use std::collections::BTreeMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRouteReference {
    pub source_id: String,
    pub source_name: String,
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selections: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountProxyRouteEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<ProxyRouteReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct: Option<String>,
    pub disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub revision: i64,
}

impl Default for AccountProxyRouteEntry {
    fn default() -> Self {
        Self {
            snapshot: None,
            reference: None,
            direct: None,
            disabled: false,
            error: None,
            revision: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProxyRoutesDocument {
    pub version: i32,
    pub targets: BTreeMap<String, AccountProxyRouteEntry>,
}

impl Default for ProxyRoutesDocument {
    fn default() -> Self {
        Self {
            version: 2,
            targets: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum LaunchProxy {
    Follow,
    Direct,
    Entry { port: u16 },
    Legacy { url: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AccountProxyRouteMode {
    #[default]
    Follow,
    Direct,
    CatalogNode,
    DirectUpstream,
    Legacy,
}

/// Safe UI projection of an account's proxy route (never leaks credentials or raw URL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProxyRouteView {
    pub account_id: String,
    pub mode: AccountProxyRouteMode,
    pub display_label: String,
    #[serde(default)]
    pub has_authentication: bool,
    #[serde(default)]
    pub is_stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loopback_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_host_port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ProxyRouteReference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyCatalogNode {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    pub name: String,
    /// `ss`, `vmess`, `vless`, `trojan`, `hysteria2`, `http`, `socks5`
    pub protocol_type: String,
    pub server: String,
    pub port: i32,
    #[serde(rename = "rawConfigJSON")]
    pub raw_config_json: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tested_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySubscriptionSource {
    #[serde(default = "new_uuid_lowercase")]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub nodes: Vec<ProxyCatalogNode>,
    #[serde(default = "now_unix_seconds")]
    pub updated_at: i64,
    #[serde(default = "default_auto_update_hours")]
    pub auto_update_hours: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProxyCatalogDocument {
    pub version: i32,
    pub sources: Vec<ProxySubscriptionSource>,
    pub direct_host_bypass_rules: Vec<String>,
}

impl Default for ProxyCatalogDocument {
    fn default() -> Self {
        Self {
            version: 1,
            sources: Vec::new(),
            direct_host_bypass_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UnifiedProxyDocument {
    /// `"off"` | `"all_accounts"`
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<AccountProxyRouteEntry>,
}

impl Default for UnifiedProxyDocument {
    fn default() -> Self {
        Self {
            mode: "off".to_string(),
            route: None,
        }
    }
}

fn default_auto_update_hours() -> i32 {
    24
}

fn now_unix_seconds() -> i64 {
    Utc::now().timestamp()
}

fn new_uuid_lowercase() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_catalog_node_uses_exact_raw_config_json_key() {
        let node = ProxyCatalogNode {
            id: "n1".into(),
            name: "HK-1".into(),
            protocol_type: "ss".into(),
            server: "1.2.3.4".into(),
            port: 443,
            raw_config_json: "{}".into(),
            latency_ms: Some(42),
            last_tested_at: None,
        };
        let json = serde_json::to_string(&node).expect("serialize node");
        assert!(json.contains("\"rawConfigJSON\":\"{}\""));
        assert!(json.contains("\"protocolType\":\"ss\""));
        let decoded: ProxyCatalogNode = serde_json::from_str(&json).expect("decode node");
        assert_eq!(decoded, node);
    }
}
