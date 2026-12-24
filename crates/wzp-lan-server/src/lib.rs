//! The WZP relay packaged as a small LAN server that an app can start and
//! stop, in the spirit of a Mumble server on a spare phone.
//!
//! It is the same relay as the `wzp-relay` binary ([`wzp_relay::server`]):
//! voice rooms, direct-call signaling and the file-transfer fallback. It is
//! always token-protected. The token is generated on first start and shared
//! through a [pairing link](LanServer::status) (`wzprelay://…`, also as a QR
//! code) that also carries the server's certificate fingerprint.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::Serialize;
use tokio::sync::oneshot;
use wzp_relay::config::RelayConfig;
use wzp_relay::server::{self, RunningServer, ServerOptions};

#[cfg(target_os = "android")]
mod android;

pub const DEFAULT_PORT: u16 = 4433;
const TOKEN_FILE: &str = "lan-token";

/// A running server. Owns its tokio runtime: dropping or stopping it ends
/// every connection and background task.
pub struct LanServer {
    runtime: Option<tokio::runtime::Runtime>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
    info: RunningServer,
    token: String,
    started: Instant,
}

/// Snapshot for the UI (JSON over JNI).
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub running: bool,
    /// Private IPv4 addresses of this device; the first is in `pairing_link`.
    pub addresses: Vec<String>,
    pub port: u16,
    pub token: String,
    pub fingerprint: String,
    /// Empty when the device has no LAN address.
    pub pairing_link: String,
    /// People signed in for direct calls.
    pub online: usize,
    pub rooms: Vec<Room>,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Room {
    pub name: String,
    pub people: usize,
}

impl LanServer {
    /// Start listening on all interfaces. `data_dir` keeps the server's
    /// identity and token, so clients stay paired across restarts.
    pub fn start(data_dir: &Path, port: u16) -> anyhow::Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let token = load_or_create_token(&data_dir.join(TOKEN_FILE))?;
        let config = RelayConfig {
            listen_addr: SocketAddr::from(([0, 0, 0, 0], port)),
            access_tokens: vec![token.clone()],
            ..RelayConfig::default()
        };
        let opts = ServerOptions {
            config,
            identity_path: data_dir.join("relay-identity"),
            create_config: None,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("wzp-lan-server")
            .build()?;
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let (ready_tx, ready_rx) = oneshot::channel();
        let mut task = runtime.spawn(server::run(
            opts,
            async {
                let _ = stop_rx.await;
            },
            move |info| {
                let _ = ready_tx.send(info);
            },
        ));
        let info = runtime.block_on(async {
            tokio::select! {
                Ok(info) = ready_rx => Ok(info),
                r = &mut task => match r {
                    Ok(Ok(())) => bail!("server stopped during startup"),
                    Ok(Err(e)) => Err(e).with_context(|| format!("could not start on port {port}")),
                    Err(e) => bail!("server crashed during startup: {e}"),
                },
            }
        })?;
        Ok(Self {
            runtime: Some(runtime),
            shutdown: Some(stop_tx),
            task: Some(task),
            info,
            token,
            started: Instant::now(),
        })
    }

    pub fn status(&self) -> Status {
        let addresses = lan_addresses();
        let port = self.info.listen_addr.port();
        let online = self
            .runtime
            .as_ref()
            .map(|rt| rt.block_on(async { self.info.signal_hub.lock().await.online_count() }))
            .unwrap_or(0);
        let mut rooms: Vec<Room> = self
            .info
            .rooms
            .list()
            .into_iter()
            .map(|(name, people)| Room { name, people })
            .collect();
        rooms.sort_by(|a, b| a.name.cmp(&b.name));
        Status {
            running: self.task.as_ref().is_some_and(|t| !t.is_finished()),
            pairing_link: addresses
                .first()
                .map(|ip| pairing_link(*ip, port, &self.token, &self.info.tls_fingerprint))
                .unwrap_or_default(),
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            port,
            token: self.token.clone(),
            fingerprint: self.info.tls_fingerprint.clone(),
            online,
            rooms,
            uptime_secs: self.started.elapsed().as_secs(),
        }
    }

    /// Close all connections and free the port.
    pub fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        let Some(rt) = self.runtime.take() else { return };
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.task.take() {
            let _ = rt.block_on(async { tokio::time::timeout(Duration::from_secs(4), t).await });
        }
        rt.shutdown_timeout(Duration::from_secs(1));
    }
}

impl Drop for LanServer {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Forget the token (takes effect on the next start); everyone must pair
/// again.
pub fn reset_token(data_dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(data_dir.join(TOKEN_FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `wzprelay://<ip>:<port>/?token=…&fp=…`, understood by the app's relay
/// address setting. `fp` is the certificate fingerprint without colons.
pub fn pairing_link(ip: IpAddr, port: u16, token: &str, tls_fingerprint: &str) -> String {
    format!(
        "wzprelay://{}/?token={token}&fp={}",
        SocketAddr::new(ip, port),
        tls_fingerprint.replace(':', "")
    )
}

/// QR code as `side` rows of `side` modules, `'1'` = dark, rows joined
/// without separators and prefixed by `"<side>:"`.
pub fn qr_modules(text: &str) -> Option<String> {
    let qr = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).ok()?;
    let n = qr.size();
    let mut out = format!("{n}:");
    for y in 0..n {
        for x in 0..n {
            out.push(if qr.get_module(x, y) { '1' } else { '0' });
        }
    }
    Some(out)
}

/// 16 characters from an alphabet without look-alikes (80 bits), so it can
/// also be typed by hand.
fn new_token() -> String {
    use rand::RngCore;
    const ALPHABET: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz023456789";
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| ALPHABET[(x & 31) as usize] as char).collect()
}

fn load_or_create_token(path: &PathBuf) -> anyhow::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(t) if t.trim().len() >= 12 => return Ok(t.trim().to_string()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("cannot read the access token"),
    }
    let t = new_token();
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(path)?, t.as_bytes())?;
    Ok(t)
}

/// Private IPv4 addresses other devices can reach, best guess first: Wi-Fi
/// and Ethernet, then hotspot/tethering. Mobile-data interfaces are left out.
fn lan_addresses() -> Vec<IpAddr> {
    let mut v: Vec<(u8, String, IpAddr)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| {
            let IpAddr::V4(ip) = i.ip() else { return None };
            let rank = interface_rank(&i.name)?;
            (ip.is_private() && !i.is_loopback()).then_some((rank, i.name, IpAddr::V4(ip)))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, _, ip)| ip).collect()
}

fn interface_rank(name: &str) -> Option<u8> {
    const MOBILE_OR_VIRTUAL: [&str; 9] = [
        "rmnet", "ccmni", "pdp", "v4-rmnet", "clat", "tun", "docker", "veth", "br-",
    ];
    if MOBILE_OR_VIRTUAL.iter().any(|p| name.starts_with(p)) {
        None
    } else if name.starts_with("wlan0") || name.starts_with("eth") || name.starts_with("en") {
        Some(0)
    } else {
        Some(1)
    }
}

#[cfg(test)]
mod tests;
