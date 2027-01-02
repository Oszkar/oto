//! LAN-only. Feature-gated AND `#[ignore]`d so CI cannot accidentally
//! run it (needs real Sonos hardware). Run:
//!   cargo nextest run -p oto-wire --features live-tests --test live_discovery --run-ignored ignored-only --nocapture

#![cfg(feature = "live-tests")]

use oto_core::Wire;
use oto_wire::SonosWire;
use sonos_api::SonosClient;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires a real Sonos LAN"]
fn fresh_scan_recovers_before_unreachable_memo_expires() {
    let wire = SonosWire::new();
    let snapshot = wire.discover().expect("initial discovery");
    let ips: Vec<_> = snapshot.speakers.iter().map(|speaker| speaker.ip).collect();
    assert!(!ips.is_empty());

    let client = SonosClient::new();
    let start = Instant::now();
    for &ip in &ips {
        client.mark_unreachable(ip);
    }
    assert!(SonosWire::new_seeded(ips.clone()).discover().is_err());
    assert!(ips.iter().all(|&ip| client.is_skipping(ip)));

    let recovered = wire.discover().expect("fresh scan after simulated timeout");
    assert!(start.elapsed() < Duration::from_secs(30));
    assert!(ips.iter().any(|&ip| !client.is_skipping(ip)));
    assert!(!recovered.groups.is_empty());
}

#[test]
#[ignore = "requires a real Sonos LAN"]
fn live_discovery_finds_speakers() {
    let snap = SonosWire::new().discover().expect("discovery");
    println!(
        "speakers={} groups={}",
        snap.speakers.len(),
        snap.groups.len()
    );
    for s in &snap.speakers {
        println!("  {} [{}] {:?} {}", s.room_name, s.id, s.model, s.ip);
    }
    assert!(!snap.speakers.is_empty(), "expected ≥1 speaker on the LAN");
}
