pub mod bundle;
pub mod config;
pub mod cookie_proof;
pub mod discovery;
pub mod enrollment;
pub mod error;
pub mod identity;
pub mod mod_manifest;
pub mod quic_enroll;
pub mod reachability;
pub mod staging;
pub mod supervisor;

pub use bundle::{LinkBundle, LINK_PROTOCOL_VERSION, MAX_BUNDLE_FILE_LEN};
pub use config::{
    NodeConfig, DEFAULT_GAME_SLOTS, DEFAULT_LISTEN_PORT, DEFAULT_MAX_SEATS, MAX_GAME_SLOTS,
    MAX_SEATS, MIN_GAME_SLOTS, MIN_SEATS,
};
pub use cookie_proof::{BnetCryptVmProver, IdentityProofPayload, IdentityProver};
pub use discovery::{discover, DiscoveredPaths, DiscoveryOverrides};
pub use enrollment::{
    community_bundle_path, community_meta_path, load_community_meta, save_community_meta,
    BundleFileEnrollmentProvider, CommunityEnrollmentMeta, CookieProofInputs,
    EnrollmentCredentials, EnrollmentMode, EnrollmentProvider, EnrollmentRequest, EnrollmentResult,
    EnrollmentSource, QuicCommunityEnrollmentProvider, COMMUNITY_BUNDLE_FILENAME,
    COMMUNITY_META_FILENAME, DEFAULT_RENEWAL_MARGIN_SECS, NEVER_EXPIRES_UNIX,
};
pub use error::{Error, Result};
pub use identity::{
    ensure_node_identity, identity_base_path, parse_fingerprint_output, NodeIdentity,
};
pub use mod_manifest::{compute_mod_manifest_sha256, compute_mod_manifest_sha256_hex};
pub use quic_enroll::{enroll_community_node, friendly_enroll_error};
pub use reachability::{
    detect_global_ipv6_addrs, is_global_unicast_ipv6, probe_reachability, ReachabilityReport,
    ReachabilityStatus,
};
pub use staging::{file_sha256_hex, sync_staged_server, StagedServer, STAGED_SERVER_FILENAME};
pub use supervisor::{
    build_serve_realm_args, compute_next_renewal_unix, format_lease_countdown,
    parse_server_log_line, LinkState, LogEntry, LogStream, NodeState, NodeStatus, NodeSupervisor,
    ServeRealmArgsInput, StartParams, DEFAULT_DRAIN_TIMEOUT, EXIT_CODE_SUPERSEDED,
    EXIT_CODE_VERSION_REFUSED, EXIT_CODE_WELCOME_TIMEOUT, LOG_RING_CAPACITY,
};
pub use zeroize::Zeroizing;
