//! A network of the test's own on localhost: an iroh relay, and bare p2panda
//! nodes on CarbonDB's network behind it, for tests that drive p2panda
//! directly. The relay serves plain HTTP in dev mode, since p2panda's node
//! builder offers no way to trust a self-signed certificate.

use std::net::{Ipv4Addr, SocketAddr};

use iroh_relay::server::{RelayConfig, Server, ServerConfig};

use crate::nodes::{network_id, runtime};

// An iroh relay on localhost, serving plain HTTP, and its URL.
pub fn relay() -> (Server, String) {
  let mut config = ServerConfig::default();
  config.relay = Some(RelayConfig::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))));
  let server = runtime().block_on(Server::spawn(config)).unwrap();
  let url = format!("http://{}", server.http_addr().unwrap());
  (server, url)
}

// A p2panda node on CarbonDB's network behind a relay, with no mDNS, finding
// its peers through the bootstrap given, if any.
pub fn relayed(relay: &str, bootstrap: Option<&p2panda::Node>) -> p2panda::Node {
  relayed_with(relay, bootstrap, |builder| builder)
}

// The same node, its builder configured further.
pub fn relayed_with(relay: &str, bootstrap: Option<&p2panda::Node>, configure: impl FnOnce(p2panda::NodeBuilder) -> p2panda::NodeBuilder) -> p2panda::Node {
  let builder = configure(p2panda::builder().network_id(network_id()).mdns_mode(p2panda::network::MdnsDiscoveryMode::Disabled).relay_url(relay.parse().unwrap()));
  let builder = match bootstrap {
    Some(peer) => builder.bootstrap(peer.id(), relay.parse().unwrap()),
    None => builder,
  };
  runtime().block_on(builder.spawn()).unwrap()
}
