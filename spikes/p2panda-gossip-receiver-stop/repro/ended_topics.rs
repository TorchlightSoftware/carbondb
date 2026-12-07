// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a node's process does once a gossip topic ends: when a node closes a space it shares with
//! a peer, and when a node is dropped. Each test measures the process's CPU time over the two
//! seconds after, against the two seconds before, while both nodes are otherwise idle. A gossip
//! receiver actor left polling its ended event stream keeps a core busy for as long as it lives.
//!
//! The nodes find each other only through a relay on localhost, with mDNS off. Linux only: CPU time
//! is read from /proc/self/stat. Needs `iroh-relay = { version = "1.5.0", features = ["server"] }`
//! as a dev-dependency of the `p2panda` crate. Run with
//! `cargo test -p p2panda --test ended_topics -- --nocapture --test-threads 1`.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use iroh_relay::server::{RelayConfig, Server, ServerConfig};
use p2panda::network::MdnsDiscoveryMode;
use p2panda::spaces::{AccessLevel, SpaceSubscription};
use p2panda::streams::StreamEvent;
use p2panda::{NetworkId, Node, NodeBuilder, NodeId, RelayUrl, Topic};
use p2panda_core::test_utils::setup_logging;
use tokio_stream::StreamExt;

/// How long each measurement runs.
const WINDOW: Duration = Duration::from_secs(2);

/// A relay on localhost serving plain HTTP, and its URL.
async fn relay() -> (Server, RelayUrl) {
    let mut config = ServerConfig::default();
    config.relay = Some(RelayConfig::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))));
    let server = Server::spawn(config).await.unwrap();
    let url = format!("http://{}", server.http_addr().unwrap())
        .parse()
        .unwrap();
    (server, url)
}

/// A node behind the relay, with mDNS off.
fn node(network_id: NetworkId, relay: &RelayUrl) -> NodeBuilder {
    p2panda::builder()
        .network_id(network_id)
        .mdns_mode(MdnsDiscoveryMode::Disabled)
        .relay_url(relay.clone())
}

/// Wait for a message the given node wrote.
async fn message_from(subscription: &mut SpaceSubscription<String>, author: NodeId) {
    while let Some(event) = subscription.next().await {
        if let StreamEvent::Processed { operation, .. } = event
            && operation.author() == author
        {
            return;
        }
    }
}

/// The CPU time this process has used, user and system, in clock ticks.
fn cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    // Fields after the command name, which ends with ')': utime and stime are the 12th and 13th.
    let fields: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].split(' ').collect();
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}

/// The share of one core this process used over the window, as a percentage.
async fn cpu_over_window() -> u64 {
    let ticks_per_second = 100; // USER_HZ, 100 on Linux
    let before = cpu_ticks();
    tokio::time::sleep(WINDOW).await;
    (cpu_ticks() - before) * 100 / (ticks_per_second * WINDOW.as_secs())
}

/// Panda and penguin share a space, and penguin has synced panda's message in it.
async fn shared_space(relay_url: &RelayUrl) -> (Node, Node, p2panda::spaces::Space<String>) {
    setup_logging();
    let network_id: NetworkId = Topic::random().into();
    let panda = node(network_id, relay_url).spawn().await.unwrap();
    let penguin = node(network_id, relay_url).spawn().await.unwrap();
    panda
        .register_member(penguin.me().await.unwrap())
        .await
        .unwrap();
    panda
        .insert_bootstrap(penguin.id(), relay_url.clone())
        .await
        .unwrap();

    let (space, _space_rx) = panda.create_space::<String>().await.unwrap();
    space.add(penguin.id(), AccessLevel::Write).await.unwrap();
    space
        .publish("hello".to_string())
        .await
        .unwrap()
        .await
        .unwrap();

    let (pending, mut penguin_rx) = penguin.space::<String>(space.id()).await.unwrap();
    message_from(&mut penguin_rx, panda.id()).await;
    let penguins_space = pending.joined().await.unwrap();
    (panda, penguin, penguins_space)
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_a_shared_space_leaves_the_process_idle() {
    let (_relay, relay_url) = relay().await;
    let (_panda, _penguin, penguins_space) = shared_space(&relay_url).await;

    let idle = cpu_over_window().await;
    penguins_space.close().await.unwrap();
    let after = cpu_over_window().await;
    println!("CPU: {idle}% of a core before penguin closes the space, {after}% after");
    assert!(after < 50, "{after}% of a core after closing the space");
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_a_node_leaves_the_process_idle() {
    let (_relay, relay_url) = relay().await;
    let (_panda, penguin, penguins_space) = shared_space(&relay_url).await;

    let idle = cpu_over_window().await;
    drop(penguins_space);
    drop(penguin);
    let after = cpu_over_window().await;
    println!("CPU: {idle}% of a core before penguin is dropped, {after}% after");
    assert!(after < 50, "{after}% of a core after dropping penguin");
}
