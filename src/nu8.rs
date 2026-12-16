//! NU8 consensus branch for spends.
//!
//! The branch id `0x42E13092` is fixed. Mainnet does not pin an activation
//! height. Testnet spends follow the public testnet lightwalletd at
//! [`NU8_TESTNET_FORK_LWD`], with [`NU8_TESTNET_LWD_FALLBACK`] when that host
//! is missing from the list. The activation height is not pinned. Before a
//! spend, Nozy reads `GetLightdInfo` and uses the height that server reports.
//! The height is kept in memory for this process only. JSON-RPC is a Zakura
//! node the operator runs.

use std::sync::Mutex;
#[cfg(feature = "native")]
use std::time::Duration;
use std::time::Instant;

use zcash_protocol::consensus::{
    BlockHeight, NetworkType, NetworkUpgrade, Parameters, TEST_NETWORK,
};

/// Consensus branch id assigned to NU8.
pub const NU8_BRANCH_ID: u32 = 0x42E1_3092;

/// Last pinned upgrade on mainnet (NU7). An NU8 height must be strictly above this.
const MAINNET_PREVIOUS_ACTIVATION: u32 = 3_543_405;
/// Last pinned upgrade on the public testnet (NU6.3). An NU8 height must be
/// strictly above this.
const TESTNET_PREVIOUS_ACTIVATION: u32 = 4_134_000;

/// Public testnet lightwalletd. `chainName` is `test`. The height comes back
/// from `GetLightdInfo`. Testnet compact sync uses this host when
/// `LIGHTWALLETD_GRPC` is unset.
pub const NU8_TESTNET_FORK_LWD: &str = "https://testnet.fastz.cash:443";

/// Second public testnet lightwalletd, used when the primary is not already
/// in the query list.
pub const NU8_TESTNET_LWD_FALLBACK: &str = "https://use.testnet.fastz.cash:443";

/// Testnet JSON-RPC. Public testnet does not publish one. This is a Zakura
/// node on the same machine. Zakura 1.9.3 or later.
pub const NU8_TESTNET_FORK_RPC: &str = "http://127.0.0.1:18232";

/// Public mainnet lightwalletd. Port 443 is required. This host reports the
/// pending NU8 upgrade. It is not a JSON-RPC node.
pub const NU8_MAINNET_LWD: &str = "https://rpc.fastz.cash:443";

#[cfg(feature = "native")]
const SESSION_TTL: Duration = Duration::from_secs(10 * 60);
#[cfg(feature = "native")]
const MISS_TTL: Duration = Duration::from_secs(60);
#[cfg(feature = "native")]
const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LwdNu8Report {
    pub chain_name: String,
    pub upgrade_name: String,
    pub upgrade_height: u64,
    pub consensus_branch_id: String,
    pub block_height: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nu8Height {
    /// No server on this chain reported an NU8 height or an NU8 tip.
    Unknown,
    /// Servers disagreed about the NU8 height.
    Conflict,
    /// Height at which spends must use [`zcash_protocol::consensus::BranchId::Nu8`].
    Active(u32),
}

struct Session {
    main_height: Option<u32>,
    test_height: Option<u32>,
    main_fetched: Option<Instant>,
    test_fetched: Option<Instant>,
}

static SESSION: Mutex<Session> = Mutex::new(Session {
    main_height: None,
    test_height: None,
    main_fetched: None,
    test_fetched: None,
});

/// Testnet parameters that follow public testnet upgrades and the NU8 height
/// learned from lightwalletd.
#[derive(Clone, Copy, Debug)]
pub struct Nu8AwareTestNetwork;

impl Parameters for Nu8AwareTestNetwork {
    fn network_type(&self) -> NetworkType {
        NetworkType::Test
    }

    fn activation_height(&self, nu: NetworkUpgrade) -> Option<BlockHeight> {
        match nu {
            NetworkUpgrade::Nu8 => session_activation_height(true),
            other => TEST_NETWORK.activation_height(other),
        }
    }
}

pub fn session_activation_height(testnet: bool) -> Option<BlockHeight> {
    let session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let height = if testnet {
        session.test_height
    } else {
        session.main_height
    };
    height.map(BlockHeight::from_u32)
}

/// Remember an activation height the connected node already reported.
///
/// Heights at or below the previous upgrade are ignored. The wallet then
/// stamps spends at or after this height with the NU8 branch id.
pub fn note_reported_activation(testnet: bool, height: u32) -> bool {
    let floor = if testnet {
        TESTNET_PREVIOUS_ACTIVATION
    } else {
        MAINNET_PREVIOUS_ACTIVATION
    };
    if height <= floor {
        return false;
    }
    store_height(testnet, Some(height));
    true
}

/// NU8 activation height listed in `getblockchaininfo.upgrades`.
///
/// `None` means this node did not list one. The caller keeps whatever
/// lightwalletd already reported. The chain tip is not an activation height.
pub fn nu8_height_from_chain_info(
    info: &std::collections::HashMap<String, serde_json::Value>,
    testnet: bool,
) -> Option<u32> {
    let chain = info
        .get("chain")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if chain == "regtest" {
        return None;
    }
    if matches!(chain.as_str(), "test" | "testnet") && !testnet {
        return None;
    }
    if matches!(chain.as_str(), "main" | "mainnet") && testnet {
        return None;
    }
    let floor = if testnet {
        TESTNET_PREVIOUS_ACTIVATION
    } else {
        MAINNET_PREVIOUS_ACTIVATION
    };
    let upgrades = info.get("upgrades")?.as_object()?;
    let mut found: Option<u32> = None;
    for upgrade in upgrades.values() {
        let name = upgrade
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if !name.trim().eq_ignore_ascii_case("nu8") {
            continue;
        }
        let raw = upgrade
            .get("activationheight")
            .or_else(|| upgrade.get("activation_height"));
        let Some(height) = json_height(raw).and_then(|height| height_after_previous(height, floor))
        else {
            continue;
        };
        found = Some(found.map_or(height, |current| current.min(height)));
    }
    found
}

/// Learn NU8 from lightwalletd, then let the node this spend will broadcast to
/// replace that height when it lists an activation height.
#[cfg(feature = "native")]
pub async fn prepare_spend_branch(
    network: zcash_protocol::consensus::NetworkType,
    zebra: &crate::zebra_integration::ZebraClient,
) {
    prepare_nu8_for(network).await;
    let testnet = match network {
        zcash_protocol::consensus::NetworkType::Main => false,
        zcash_protocol::consensus::NetworkType::Test => true,
        zcash_protocol::consensus::NetworkType::Regtest => return,
    };
    let url = zebra.rpc_url().trim().trim_end_matches('/');
    // Lightwalletd spends pass a placeholder client. It has no chain info.
    if url.is_empty() || url.ends_with(":1") {
        return;
    }
    let Ok(info) = zebra.get_blockchain_info().await else {
        return;
    };
    if let Some(height) = nu8_height_from_chain_info(&info, testnet) {
        note_reported_activation(testnet, height);
    }
}

/// Read NU8 from the lightwalletd servers this wallet already uses, then remember
/// the height until the next spend.
#[cfg(feature = "native")]
pub async fn prepare_nu8_for(network: NetworkType) {
    let testnet = match network {
        NetworkType::Main => false,
        NetworkType::Test => true,
        NetworkType::Regtest => return,
    };
    if session_is_fresh(testnet) {
        return;
    }
    let reports = fetch_reports(testnet).await;
    if reports.is_empty() {
        // Leave the previous height in place when every server is unreachable.
        mark_fetched(testnet);
        return;
    }
    match activation_from_reports(&reports, testnet) {
        Nu8Height::Active(height) => store_height(testnet, Some(height)),
        Nu8Height::Conflict => {
            tracing::warn!(
                "lightwalletd servers disagree on the NU8 activation height; spends stay on the previous branch"
            );
            store_height(testnet, None);
        }
        Nu8Height::Unknown => store_height(testnet, None),
    }
}

pub fn activation_from_reports(reports: &[LwdNu8Report], testnet: bool) -> Nu8Height {
    let floor = if testnet {
        TESTNET_PREVIOUS_ACTIVATION
    } else {
        MAINNET_PREVIOUS_ACTIVATION
    };
    let relevant: Vec<&LwdNu8Report> = reports
        .iter()
        .filter(|report| report_matches_chain(report, testnet))
        .collect();
    if relevant.is_empty() {
        return Nu8Height::Unknown;
    }

    let mut pending: Vec<u32> = Vec::new();
    let mut active_tips: Vec<u32> = Vec::new();
    for report in relevant {
        if report.upgrade_name.trim().eq_ignore_ascii_case("nu8") {
            if let Some(height) = height_after_previous(report.upgrade_height, floor) {
                pending.push(height);
            }
        }
        if parse_branch_id(&report.consensus_branch_id) == Some(NU8_BRANCH_ID) {
            if let Some(height) = height_after_previous(report.block_height, floor) {
                active_tips.push(height);
            }
        }
    }

    if !pending.is_empty() {
        let height = pending[0];
        if pending.iter().all(|candidate| *candidate == height) {
            return Nu8Height::Active(height);
        }
        return Nu8Height::Conflict;
    }
    match active_tips.iter().min().copied() {
        Some(height) => Nu8Height::Active(height),
        None => Nu8Height::Unknown,
    }
}

fn report_matches_chain(report: &LwdNu8Report, testnet: bool) -> bool {
    let name = report.chain_name.trim().to_ascii_lowercase();
    if testnet {
        matches!(name.as_str(), "test" | "testnet")
    } else {
        matches!(name.as_str(), "main" | "mainnet")
    }
}

fn json_height(value: Option<&serde_json::Value>) -> Option<u64> {
    let value = value?;
    if let Some(height) = value.as_u64() {
        return Some(height).filter(|height| *height > 0);
    }
    value
        .as_str()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|height| *height > 0)
}

fn height_after_previous(height: u64, previous: u32) -> Option<u32> {
    let height = u32::try_from(height).ok()?;
    if height > previous {
        Some(height)
    } else {
        None
    }
}

fn parse_branch_id(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches("0x").trim_start_matches("0X");
    if hex.is_empty() {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

#[cfg(feature = "native")]
fn session_is_fresh(testnet: bool) -> bool {
    let session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let (fetched, height) = if testnet {
        (session.test_fetched, session.test_height)
    } else {
        (session.main_fetched, session.main_height)
    };
    let ttl = if height.is_some() {
        SESSION_TTL
    } else {
        MISS_TTL
    };
    fetched.is_some_and(|at| at.elapsed() < ttl)
}

#[cfg(feature = "native")]
fn mark_fetched(testnet: bool) {
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let now = Some(Instant::now());
    if testnet {
        session.test_fetched = now;
    } else {
        session.main_fetched = now;
    }
}

fn store_height(testnet: bool, height: Option<u32>) {
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let now = Some(Instant::now());
    if testnet {
        session.test_height = height;
        session.test_fetched = now;
    } else {
        session.main_height = height;
        session.main_fetched = now;
    }
}

#[cfg(feature = "native")]
fn candidate_urls(testnet: bool) -> Vec<String> {
    let mut urls = Vec::new();
    if let Ok(extra) = std::env::var("NOZY_NU8_LWD") {
        for part in extra.split(',') {
            push_unique(&mut urls, part);
        }
    }
    let configured = if testnet {
        crate::sync_status::resolve_lightwalletd_url_for_network("testnet")
    } else {
        crate::sync_status::resolve_lightwalletd_url()
    };
    push_unique(&mut urls, &configured);
    if testnet {
        push_unique(&mut urls, NU8_TESTNET_FORK_LWD);
        push_unique(&mut urls, NU8_TESTNET_LWD_FALLBACK);
    } else {
        push_unique(&mut urls, "https://lwd.nozywallet.org:443");
        push_unique(&mut urls, NU8_MAINNET_LWD);
        push_unique(&mut urls, "https://zec.rocks:443");
    }
    urls.truncate(3);
    if testnet
        && !urls
            .iter()
            .any(|url| url.eq_ignore_ascii_case(NU8_TESTNET_FORK_LWD))
    {
        urls.pop();
        urls.push(NU8_TESTNET_FORK_LWD.to_string());
    }
    if testnet
        && urls
            .iter()
            .any(|url| url.eq_ignore_ascii_case(NU8_TESTNET_FORK_LWD))
        && !urls
            .iter()
            .any(|url| url.eq_ignore_ascii_case(NU8_TESTNET_LWD_FALLBACK))
        && urls.len() < 3
    {
        urls.push(NU8_TESTNET_LWD_FALLBACK.to_string());
    }
    if !testnet
        && !urls
            .iter()
            .any(|url| url.eq_ignore_ascii_case(NU8_MAINNET_LWD))
    {
        urls.pop();
        urls.push(NU8_MAINNET_LWD.to_string());
    }
    urls
}

#[cfg(feature = "native")]
fn push_unique(urls: &mut Vec<String>, raw: &str) {
    let url = raw.trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        return;
    }
    if urls
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&url))
    {
        return;
    }
    urls.push(url);
}

#[cfg(feature = "native")]
async fn fetch_reports(testnet: bool) -> Vec<LwdNu8Report> {
    let urls = candidate_urls(testnet);
    let fetched = futures::future::join_all(urls.iter().map(|url| fetch_one(url))).await;
    fetched.into_iter().flatten().collect()
}

#[cfg(feature = "native")]
async fn fetch_one(url: &str) -> Option<LwdNu8Report> {
    use zeaking::lwd::proto::Empty;

    let connect = tokio::time::timeout(QUERY_TIMEOUT, zeaking::lwd::connect_lightwalletd(url));
    let mut client = connect.await.ok()?.ok()?;
    let info = tokio::time::timeout(QUERY_TIMEOUT, client.get_lightd_info(Empty {}))
        .await
        .ok()?
        .ok()?
        .into_inner();
    Some(LwdNu8Report {
        chain_name: info.chain_name,
        upgrade_name: info.upgrade_name,
        upgrade_height: info.upgrade_height,
        consensus_branch_id: info.consensus_branch_id,
        block_height: info.block_height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(
        chain: &str,
        upgrade: &str,
        upgrade_height: u64,
        branch: &str,
        tip: u64,
    ) -> LwdNu8Report {
        LwdNu8Report {
            chain_name: chain.to_string(),
            upgrade_name: upgrade.to_string(),
            upgrade_height,
            consensus_branch_id: branch.to_string(),
            block_height: tip,
        }
    }

    #[test]
    fn a_reported_height_at_the_previous_upgrade_is_ignored() {
        assert!(!note_reported_activation(
            false,
            MAINNET_PREVIOUS_ACTIVATION
        ));
        assert!(note_reported_activation(
            true,
            TESTNET_PREVIOUS_ACTIVATION + 1
        ));
        assert_eq!(
            session_activation_height(true),
            Some(BlockHeight::from_u32(TESTNET_PREVIOUS_ACTIVATION + 1))
        );
        store_height(true, None);
    }

    #[test]
    fn learned_height_stamps_spends_with_the_nu8_branch() {
        store_height(false, Some(3_600_000));
        let at = zcash_protocol::consensus::BlockHeight::from_u32(3_600_000);
        let before = zcash_protocol::consensus::BlockHeight::from_u32(3_599_999);
        assert_eq!(
            zcash_protocol::consensus::BranchId::for_height(
                &crate::ironwood::IronwoodAwareMainNetwork,
                at
            ),
            zcash_protocol::consensus::BranchId::Nu8
        );
        assert_eq!(
            zcash_protocol::consensus::BranchId::for_height(
                &crate::ironwood::IronwoodAwareMainNetwork,
                before
            ),
            zcash_protocol::consensus::BranchId::Nu7
        );
        store_height(false, None);
    }

    #[test]
    fn pending_nu8_height_is_used_for_sends() {
        let reports = [report("main", "NU8", 3_600_000, "77190ad9", 3_590_000)];
        assert_eq!(
            activation_from_reports(&reports, false),
            Nu8Height::Active(3_600_000)
        );
    }

    #[test]
    fn height_at_or_before_nu7_is_ignored() {
        let reports = [report(
            "main",
            "NU8",
            MAINNET_PREVIOUS_ACTIVATION as u64,
            "",
            1,
        )];
        assert_eq!(activation_from_reports(&reports, false), Nu8Height::Unknown);
    }

    #[test]
    fn disagreeing_heights_do_not_pick_a_branch() {
        let reports = [
            report("main", "NU8", 3_600_000, "", 1),
            report("main", "nu8", 3_700_000, "", 1),
        ];
        assert_eq!(
            activation_from_reports(&reports, false),
            Nu8Height::Conflict
        );
    }

    #[test]
    fn active_tip_branch_stamps_nu8_for_new_spends() {
        let reports = [report("main", "", 0, "0x42E13092", 3_800_000)];
        assert_eq!(
            activation_from_reports(&reports, false),
            Nu8Height::Active(3_800_000)
        );
    }

    #[test]
    fn nu8_testnet_fork_height_is_used_for_sends() {
        let pending = [report("test", "NU8", 4_714_777, "77190ad9", 4_714_775)];
        assert_eq!(
            activation_from_reports(&pending, true),
            Nu8Height::Active(4_714_777)
        );
        // After activation the server clears the upgrade fields and reports the tip branch.
        let active = [report("test", "", 0, "42e13092", 4_715_500)];
        assert_eq!(
            activation_from_reports(&active, true),
            Nu8Height::Active(4_715_500)
        );
    }

    #[test]
    fn testnet_queries_the_nu8_fork() {
        let urls = candidate_urls(true);
        assert!(
            urls.iter().any(|url| url == NU8_TESTNET_FORK_LWD),
            "testnet NU8 servers were {urls:?}"
        );
        assert!(
            urls.iter().any(|url| url == NU8_TESTNET_LWD_FALLBACK),
            "testnet NU8 fallback was missing from {urls:?}"
        );
    }

    #[test]
    fn mainnet_queries_fastz_on_port_443() {
        let urls = candidate_urls(false);
        assert!(
            urls.iter().any(|url| url == NU8_MAINNET_LWD),
            "mainnet NU8 servers were {urls:?}"
        );
    }

    #[test]
    fn connected_node_lists_the_activation_height_not_the_tip() {
        let info = serde_json::from_value(serde_json::json!({
            "chain": "test",
            "blocks": 4_800_000,
            "upgrades": {
                "NU8": { "name": "NU8", "activationheight": 4_720_144 }
            }
        }))
        .unwrap();
        assert_eq!(nu8_height_from_chain_info(&info, true), Some(4_720_144));
    }

    #[test]
    fn a_node_that_omits_nu8_does_not_replace_lightwalletd() {
        let info = serde_json::from_value(serde_json::json!({
            "chain": "main",
            "blocks": 3_800_000,
            "upgrades": {}
        }))
        .unwrap();
        assert_eq!(nu8_height_from_chain_info(&info, false), None);
        let other_chain = serde_json::from_value(serde_json::json!({
            "chain": "main",
            "upgrades": { "NU8": { "name": "NU8", "activationheight": 3_600_000 } }
        }))
        .unwrap();
        assert_eq!(nu8_height_from_chain_info(&other_chain, true), None);
    }

    #[test]
    fn testnet_report_does_not_move_mainnet() {
        let reports = [report("test", "NU8", 4_200_000, "", 4_190_000)];
        assert_eq!(activation_from_reports(&reports, false), Nu8Height::Unknown);
        assert_eq!(
            activation_from_reports(&reports, true),
            Nu8Height::Active(4_200_000)
        );
    }
}
