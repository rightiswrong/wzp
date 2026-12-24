//! WarzonePhone relay daemon entry point.
//!
//! Supports two modes:
//! - **Room mode** (default): clients join named rooms, packets forwarded to all others (SFU)
//! - **Forward mode** (--remote): all traffic forwarded to a remote relay
//!
//! Room names are passed via the QUIC SNI (server_name) field.
//! The web bridge connects with room name as SNI.

use std::net::SocketAddr;

use clap::Parser;

use wzp_relay::config::RelayConfig;
use wzp_relay::metrics::RelayMetrics;
use wzp_relay::server::{self, ServerOptions};

/// WarzonePhone relay daemon — SFU, federation, direct-call signaling
#[derive(Parser, Debug)]
#[command(name = "wzp-relay", version = env!("WZP_BUILD_HASH"))]
struct Args {
    /// Load config from TOML file (creates example if missing)
    #[arg(short = 'c', long = "config")]
    config_file: Option<String>,

    /// Identity file path (creates if missing, uses OsRng)
    #[arg(short = 'i', long)]
    identity: Option<String>,

    /// Listen address for QUIC connections
    #[arg(long)]
    listen: Option<SocketAddr>,

    /// Remote relay address for forwarding (disables room mode)
    #[arg(long)]
    remote: Option<SocketAddr>,

    /// External token-validation endpoint (e.g., https://chat.example.com/v1/auth/validate).
    /// When set, clients must send a bearer token as first signal message.
    #[arg(long)]
    auth_url: Option<String>,

    /// Relay access token (repeatable). When any token is configured every
    /// client must authenticate before joining rooms.
    #[arg(long = "access-token")]
    access_token: Vec<String>,

    /// File with relay access tokens (one per line, `#` comments),
    /// reloaded on SIGHUP and when the file changes.
    #[arg(long = "access-tokens")]
    access_tokens: Option<String>,

    /// Room-ticket lifetime in seconds (time allowed to join). Default 600.
    #[arg(long)]
    ticket_ttl: Option<u64>,

    /// Prometheus metrics HTTP port (e.g., 9090). Disabled if not set.
    #[arg(long)]
    metrics_port: Option<u16>,

    /// Peer relay to probe for health monitoring (repeatable)
    #[arg(long = "probe")]
    probe: Vec<SocketAddr>,

    /// Enable mesh mode (probes all --probe targets concurrently)
    #[arg(long)]
    probe_mesh: bool,

    /// Enable trunk batching for outgoing media in room mode
    #[arg(long)]
    trunking: bool,

    /// WebSocket listener port for browser clients (e.g., 8080)
    #[arg(long)]
    ws_port: Option<u16>,

    /// Directory to serve static files from (HTML/JS/WASM)
    #[arg(long)]
    static_dir: Option<String>,

    /// Declare a room as global (bridged across federation). Repeatable.
    #[arg(long = "global-room")]
    global_room: Vec<String>,

    /// Log packet headers for a room ('*' for all rooms)
    #[arg(long)]
    debug_tap: Option<String>,

    /// JSONL event log file path for protocol analysis
    #[arg(long)]
    event_log: Option<String>,

    /// Print mesh health table and exit (diagnostic)
    #[arg(long)]
    mesh_status: bool,
}

/// Parsed CLI result — config + identity path.
struct CliResult {
    config: RelayConfig,
    identity_path: Option<String>,
    config_file: Option<String>,
    config_needs_create: bool,
}

fn parse_args() -> CliResult {
    let args = Args::parse();

    // Handle --mesh-status: print and exit
    if args.mesh_status {
        let m = RelayMetrics::new();
        print!("{}", wzp_relay::probe::mesh_summary(m.registry()));
        std::process::exit(0);
    }

    // Track if we need to create the config after identity is known
    let config_needs_create = args
        .config_file
        .as_ref()
        .map(|p| !std::path::Path::new(p).exists())
        .unwrap_or(false);

    let mut config = if let Some(ref path) = args.config_file {
        if config_needs_create {
            // Will be re-created with personalized info after identity is loaded
            RelayConfig::default()
        } else {
            wzp_relay::config::load_config(path).unwrap_or_else(|e| {
                eprintln!("failed to load config from {path}: {e}");
                std::process::exit(1);
            })
        }
    } else {
        RelayConfig::default()
    };

    // CLI flags override config file values
    if let Some(addr) = args.listen {
        config.listen_addr = addr;
    }
    if let Some(addr) = args.remote {
        config.remote_relay = Some(addr);
    }
    if let Some(url) = args.auth_url {
        config.auth_url = Some(url);
    }
    config.access_tokens.extend(args.access_token);
    if let Some(f) = args.access_tokens {
        config.access_tokens_file = Some(f);
    }
    if let Some(t) = args.ticket_ttl {
        config.ticket_ttl_secs = t;
    }
    if let Some(port) = args.metrics_port {
        config.metrics_port = Some(port);
    }
    if !args.probe.is_empty() {
        config.probe_targets.extend(args.probe);
    }
    if args.probe_mesh {
        config.probe_mesh = true;
    }
    if args.trunking {
        config.trunking_enabled = true;
    }
    if let Some(port) = args.ws_port {
        config.ws_port = Some(port);
    }
    if let Some(dir) = args.static_dir {
        config.static_dir = Some(dir);
    }
    for name in args.global_room {
        config
            .global_rooms
            .push(wzp_relay::config::GlobalRoomConfig { name });
    }
    if let Some(tap) = args.debug_tap {
        config.debug_tap = Some(tap);
    }
    if let Some(log) = args.event_log {
        config.event_log = Some(log);
    }

    CliResult {
        config,
        identity_path: args.identity,
        config_file: args.config_file,
        config_needs_create,
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let CliResult {
        config,
        identity_path,
        config_file,
        config_needs_create,
    } = parse_args();
    tracing_subscriber::fmt().init();
    let opts = ServerOptions {
        config,
        identity_path: identity_path
            .map(Into::into)
            .unwrap_or_else(server::default_identity_path),
        create_config: config_file.filter(|_| config_needs_create),
    };
    server::run(opts, std::future::pending(), |_| {}).await
}
