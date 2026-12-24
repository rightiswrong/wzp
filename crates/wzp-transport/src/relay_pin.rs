//! Relay identity pinning (trust on first use).
//!
//! WZP relays use self-signed certificates derived from their identity seed,
//! so there is no CA to vouch for them. Before a client hands a relay its
//! access token it checks the certificate fingerprint against the one
//! registered for that address. An address registered without a fingerprint
//! is *learned* on the first connection and reported through [`on_learn`] so
//! the app can persist it. Addresses that were never registered are not
//! checked (CLI tools, invites pointing at somebody else's relay).
//!
//! This only means something because [`crate::client_config`] verifies the
//! TLS handshake signature: the peer must hold the private key of the
//! certificate it shows.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{OnceLock, RwLock};

use wzp_proto::TransportError;

type Hook = Box<dyn Fn(SocketAddr, &str) + Send + Sync>;

fn pins() -> &'static RwLock<HashMap<SocketAddr, Option<String>>> {
    static PINS: OnceLock<RwLock<HashMap<SocketAddr, Option<String>>>> = OnceLock::new();
    PINS.get_or_init(Default::default)
}

static HOOK: OnceLock<Hook> = OnceLock::new();

/// Replace all registered relays with `addrs`. `fingerprint` is the expected
/// certificate fingerprint ([`crate::tls_fingerprint`] format); `None` means
/// learn it on first use.
pub fn set_pins(addrs: &[SocketAddr], fingerprint: Option<&str>) {
    let mut p = pins().write().unwrap_or_else(|e| e.into_inner());
    p.clear();
    for a in addrs {
        p.insert(*a, fingerprint.map(|f| f.to_ascii_lowercase()));
    }
}

/// Called (once per learned address) with a newly learned fingerprint. Only
/// the first registration in a process takes effect.
pub fn on_learn(f: impl Fn(SocketAddr, &str) + Send + Sync + 'static) {
    let _ = HOOK.set(Box::new(f));
}

/// Certificate fingerprint of the server `conn` is connected to.
pub fn peer_fingerprint(conn: &quinn::Connection) -> Option<String> {
    let certs = conn
        .peer_identity()?
        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
        .ok()?;
    certs.first().map(|c| crate::tls_fingerprint(c.as_ref()))
}

/// Check `conn`, dialled as `relay`, against the registered fingerprint.
/// Call this before sending anything secret. Closes the connection and
/// returns an error on a mismatch.
pub fn check(conn: &quinn::Connection, relay: SocketAddr) -> Result<(), TransportError> {
    let learned = {
        let mut p = pins().write().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = p.get_mut(&relay) else {
            return Ok(());
        };
        let got = peer_fingerprint(conn)
            .ok_or_else(|| TransportError::Internal("relay sent no certificate".into()))?;
        match entry {
            Some(want) if *want == got => return Ok(()),
            Some(want) => {
                let msg = format!(
                    "the relay at {relay} has a different identity than before \
                     (expected {}…, got {}…). If you reinstalled the relay, enter its \
                     access token again in Settings to trust the new one",
                    &want[..want.len().min(11)],
                    &got[..11]
                );
                conn.close(quinn::VarInt::from_u32(0), b"relay identity mismatch");
                return Err(TransportError::Internal(msg));
            }
            None => {
                *entry = Some(got.clone());
                got
            }
        }
    };
    tracing::info!(%relay, fingerprint = %learned, "relay identity learned");
    if let Some(h) = HOOK.get() {
        h(relay, &learned);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn server(seed: u8) -> (quinn::Endpoint, SocketAddr, String) {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (cfg, der) = crate::server_config_from_seed(&[seed; 32]);
        let ep = crate::create_endpoint("127.0.0.1:0".parse().unwrap(), Some(cfg)).unwrap();
        let addr = ep.local_addr().unwrap();
        let ep2 = ep.clone();
        tokio::spawn(async move {
            while let Some(i) = ep2.accept().await {
                tokio::spawn(async move {
                    if let Ok(c) = i.await {
                        c.closed().await;
                    }
                });
            }
        });
        (ep, addr, crate::tls_fingerprint(&der))
    }

    #[tokio::test]
    async fn learns_then_enforces() {
        let (_e, addr, fp) = server(7).await;
        let client = crate::create_endpoint("127.0.0.1:0".parse().unwrap(), None).unwrap();
        let conn = crate::connect(&client, addr, "x", crate::client_config())
            .await
            .unwrap();
        assert_eq!(peer_fingerprint(&conn).as_deref(), Some(fp.as_str()));

        // Never registered: not checked.
        set_pins(&[], None);
        check(&conn, addr).unwrap();
        // Learned on first use, then enforced for a different relay key.
        set_pins(&[addr], None);
        check(&conn, addr).unwrap();
        check(&conn, addr).unwrap();
        // Correct pin, any case.
        set_pins(&[addr], Some(&fp.to_uppercase()));
        check(&conn, addr).unwrap();
        // Wrong pin: refused and closed.
        let (_e2, _, other) = server(8).await;
        set_pins(&[addr], Some(&other));
        let err = check(&conn, addr).unwrap_err().to_string();
        assert!(err.contains("different identity"), "{err}");
        assert!(conn.close_reason().is_some());
        set_pins(&[], None);
    }
}
