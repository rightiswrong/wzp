use super::*;
use std::sync::Arc;
use wzp_client::handshake::perform_handshake;
use wzp_transport::QuinnTransport;

fn local(s: &LanServer) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], s.info.listen_addr.port()))
}

fn client_rt() -> tokio::runtime::Runtime {
    tokio::runtime::Runtime::new().unwrap()
}

/// Join a voice room the way the app does. `None` = refused.
async fn join(addr: SocketAddr, room: &str, seed: u8, token: Option<&str>) -> Option<Arc<QuinnTransport>> {
    use wzp_transport::MediaTransport;
    let _ep = wzp_transport::create_endpoint("127.0.0.1:0".parse().unwrap(), None).unwrap();
    let conn = wzp_transport::connect(&_ep, addr, room, wzp_transport::client_config()).await.ok()?;
    let t = Arc::new(QuinnTransport::new(conn));
    if let Some(tok) = token {
        t.send_signal(&wzp_proto_auth(tok)).await.ok()?;
    }
    perform_handshake(&*t, &[seed; 32], Some("tester")).await.ok()?;
    // Endpoint must outlive the connection.
    std::mem::forget(_ep);
    Some(t)
}

fn wzp_proto_auth(token: &str) -> wzp_proto::SignalMessage {
    wzp_proto::SignalMessage::AuthToken {
        version: wzp_proto::default_signal_version(),
        token: token.into(),
    }
}

#[test]
fn voice_room_forwards_audio_and_needs_the_token() {
    use wzp_proto::{CodecId, MediaHeader, MediaPacket, MediaType};
    use wzp_transport::MediaTransport;
    let dir = tempfile::tempdir().unwrap();
    let s = LanServer::start(dir.path(), 0).unwrap();
    let addr = local(&s);
    let rt = client_rt();
    let token = s.token.clone();
    // Keep both callers connected until the room has been counted.
    let _callers = rt.block_on(async {
        assert!(join(addr, "general", 1, None).await.is_none(), "no token");
        assert!(join(addr, "general", 1, Some("wrong")).await.is_none());
        let a = join(addr, "general", 1, Some(&token)).await.expect("a joins");
        let b = join(addr, "general", 2, Some(&token)).await.expect("b joins");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let got = async {
            let mut seq = 0;
            loop {
                seq += 1;
                let pkt = MediaPacket {
                    header: MediaHeader {
                        version: 2, flags: 0, media_type: MediaType::Audio,
                        codec_id: CodecId::Opus24k, stream_id: 0, fec_ratio: 0,
                        seq, timestamp: seq * 20, fec_block: 0,
                    },
                    payload: vec![0x5a; 60].into(),
                    quality_report: None,
                };
                a.send_media(&pkt).await.unwrap();
                if let Ok(Ok(Some(p))) =
                    tokio::time::timeout(Duration::from_millis(50), b.recv_media()).await
                {
                    break p;
                }
            }
        };
        let p = tokio::time::timeout_at(deadline, got).await.expect("audio reaches b");
        assert_eq!(&p.payload[..], &[0x5a; 60][..]);
        (a, b)
    });
    let st = s.status();
    assert!(st.running);
    assert_eq!((st.rooms.len(), st.rooms[0].people), (1, 2), "{st:?}");
    s.stop();
}

#[test]
fn files_relay_through_the_lan_server_with_only_a_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let s = LanServer::start(dir.path(), 0).unwrap();
    let addr = local(&s);
    let token = s.token.clone();
    let data: Vec<u8> = (0..700_000u32).map(|i| (i * 31 % 251) as u8).collect();
    let src = dir.path().join("a.bin");
    std::fs::write(&src, &data).unwrap();
    let dl = tempfile::tempdir().unwrap();
    client_rt().block_on(async {
        use wzp_files::{ConnectOptions, FileConfig, FileEndpoint, connect_via_relay_with, create_invite, join_invite};
        let inv = create_invite(Some(addr), Some(&token), vec![], &[1; 32]).await.unwrap();
        assert!(!inv.to_json().contains(&token), "token must not leave the host");
        let room = inv.relay.as_ref().unwrap().room.clone();
        let host = ConnectOptions { auth_token: Some(token.clone()), ..Default::default() };
        let guest = ConnectOptions::default();
        let (a, b) = tokio::join!(
            connect_via_relay_with(addr, &room, &[1; 32], &host),
            join_invite(&inv, &[2; 32], &guest),
        );
        let a = FileEndpoint::new(a.unwrap(), FileConfig::default());
        let b = FileEndpoint::new(b.unwrap(), FileConfig { download_dir: dl.path().into(), ..Default::default() });
        let id = a.send(&src).await.unwrap();
        let offer = b.next_offer().await.unwrap();
        let bid = offer.transfer_id;
        offer.accept();
        let path = b.wait(bid).await.unwrap();
        a.wait(id).await.unwrap();
        assert_eq!(std::fs::read(path).unwrap(), data);
    });
    s.stop();
}

#[test]
fn restart_keeps_identity_and_token_and_frees_the_port() {
    let dir = tempfile::tempdir().unwrap();
    let a = LanServer::start(dir.path(), 0).unwrap();
    let port = a.info.listen_addr.port();
    let (fp, token) = (a.info.tls_fingerprint.clone(), a.token.clone());
    // The port is taken while running.
    let other = tempfile::tempdir().unwrap();
    let e = LanServer::start(other.path(), port).err().expect("port in use");
    assert!(format!("{e:#}").contains(&port.to_string()));
    a.stop();
    let b = LanServer::start(dir.path(), port).expect("port free after stop");
    assert_eq!((b.info.tls_fingerprint.as_str(), b.token.as_str()), (fp.as_str(), token.as_str()));
    b.stop();
    reset_token(dir.path()).unwrap();
    let c = LanServer::start(dir.path(), 0).unwrap();
    assert_ne!(c.token, token);
    assert_eq!(c.info.tls_fingerprint, fp);
}

#[test]
fn link_qr_and_interfaces() {
    let l = pairing_link("192.168.1.20".parse().unwrap(), 4433, "abc", "AA:bb:01");
    assert_eq!(l, "wzprelay://192.168.1.20:4433/?token=abc&fp=AAbb01");
    let qr = qr_modules(&l).unwrap();
    let (n, m) = qr.split_once(':').unwrap();
    let n: usize = n.parse().unwrap();
    assert_eq!(m.len(), n * n);
    assert!(m.starts_with("1111111"), "finder pattern");
    assert!(interface_rank("wlan0") < interface_rank("ap0"));
    assert_eq!(interface_rank("rmnet_data0"), None);
    let t = new_token();
    assert_eq!(t.len(), 16);
    assert_ne!(t, new_token());
}
