pub mod bundle;
pub mod config;
pub mod discovery;
pub mod enrollment;
pub mod error;
pub mod identity;
pub mod reachability;
pub mod staging;
pub mod supervisor;

pub use bundle::{LinkBundle, LINK_PROTOCOL_VERSION, MAX_BUNDLE_FILE_LEN};
pub use config::{
    NodeConfig, DEFAULT_GAME_SLOTS, DEFAULT_LISTEN_PORT, DEFAULT_MAX_SEATS, MAX_GAME_SLOTS,
    MAX_SEATS, MIN_GAME_SLOTS, MIN_SEATS,
};
pub use discovery::{discover, DiscoveredPaths, DiscoveryOverrides};
pub use enrollment::{
    BundleFileEnrollmentProvider, CommunityEnrollmentStubProvider, EnrollmentProvider,
    EnrollmentRequest, EnrollmentResult, EnrollmentSource,
};
pub use error::{Error, Result};
pub use identity::{
    ensure_node_identity, identity_base_path, parse_fingerprint_output, NodeIdentity,
};
pub use reachability::{
    detect_global_ipv6_addrs, is_global_unicast_ipv6, probe_reachability, ReachabilityReport,
    ReachabilityStatus,
};
pub use staging::{file_sha256_hex, sync_staged_server, StagedServer, STAGED_SERVER_FILENAME};
pub use supervisor::{
    build_serve_realm_args, parse_server_log_line, LinkState, LogEntry, LogStream, NodeState,
    NodeStatus, NodeSupervisor, ServeRealmArgsInput, StartParams, DEFAULT_DRAIN_TIMEOUT,
    LOG_RING_CAPACITY,
};
