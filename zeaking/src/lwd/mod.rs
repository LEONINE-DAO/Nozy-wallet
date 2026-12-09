//! [lightwalletd](https://github.com/zcash/lightwalletd) gRPC client, compact-block SQLite cache, and
//! [`crate::BlockSource`](crate::traits::BlockSource) for Zebrad-backed setups.

#[allow(clippy::all)]
pub mod proto {
    tonic::include_proto!("cash.z.wallet.sdk.rpc");
}

mod block_source;
mod client;
mod compact_orchard;
mod compact_sapling;
mod store;
mod submit;
mod sync;

pub use block_source::LightwalletdBlockSource;
pub use client::{
    connect_lightwalletd, connect_lightwalletd_with_connector, normalize_lwd_uri, LwdClient,
};
pub use compact_orchard::{
    orchard_cmx_bytes_from_compact_block, orchard_slice_from_compact_block,
    orchard_slice_to_scan_block_json, OrchardCompactActionBytes, OrchardCompactBlockSlice,
    OrchardCompactTxSlice,
};
pub use compact_sapling::{
    sapling_slice_from_compact_block, SaplingCompactBlockSlice, SaplingCompactOutputBytes,
    SaplingCompactTxSlice,
};
pub use store::LwdCompactStore;
pub use submit::{
    get_latest_tree_state, get_transaction, get_tree_state, send_transaction, LwdTreeState,
};
pub use sync::{
    chain_tip_height, compact_sync_progress_height, fetch_compact_scan_blocks,
    prune_stale_compact_cache, publish_sync_progress, requested_start_height_for_tip_sync,
    sync_compact_range, sync_compact_range_with_options, sync_compact_to_tip,
    sync_compact_to_tip_with_options, SyncCompactOptions, SyncCompactStats,
    SyncCompactToTipOptions, SyncCompactToTipStats,
};
