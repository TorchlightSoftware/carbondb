//! The first milestone: the flow a person takes, two devices in one process,
//! in each network configuration: mDNS alone, as on one LAN, skipped where
//! the host offers no multicast, as some CI containers do; an iroh relay
//! the test runs on localhost, with mDNS off, the pairing code standing in
//! for bootstrap; and a configured bootstrap, a third p2panda node behind the
//! same relay. The relay serves plain HTTP in dev mode, since p2panda's node
//! builder offers no way to trust a self-signed certificate.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use iroh_relay::server::{RelayConfig, Server, ServerConfig};

use super::*;
use crate::nodes::runtime;
use crate::testing::{awaited, found, on, on_awaited, register_script, syncing, texts, until_within};

// How long two devices may take to find each other and sync.
const NETWORK: Duration = Duration::from_secs(60);

// The texts of a channel's `[chat]` on a device, once it holds it.
fn chat(carbon: &Rc<crate::Carbon>, channel: &str) -> Vec<String> {
  let read = || -> crate::Result<Value> { carbon.read_tables(&carbon.named(channel, "chat")?, texts) };
  read().map(|texts| texts.as_array().unwrap().iter().map(|text| text.as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

// The identities a device lists.
fn identities(carbon: &Rc<crate::Carbon>) -> Value {
  call_now(carbon, carbon.system(), &Actor::default(), "GET [@carbon]/identities", Value::Null).unwrap().value
}

// Create an identity on device 1, have device 2 ask to join it and device 1
// welcome it, add [chat] to the personal channel, and chat between the two,
// both syncing as `sync` says.
fn flow(sync: &str) {
  let (_first, one) = syncing(sync);
  let (_second, two) = syncing(sync);
  register_script(&one, "chat", &[]);
  register_script(&two, "chat", &[]);

  // Device 1 founds alice; device 2 asks to join, showing a code, which device 1 scans.
  let alice = found(&one, "alice", &[]);
  let shown = awaited(|answer| two.call(None, None, "POST [@carbon]/request", Value::Null, answer)).unwrap();
  let welcomed = on_awaited(&one, &alice.channel, &alice, "POST [identity]/welcome", json!({"code": shown["code"], "name": "Laptop", "tags": []})).unwrap();
  assert_eq!(welcomed["pubkey"], shown["device"]);

  // Device 2 joins alice, under its own device key, which alice's list names.
  until_within(NETWORK, || identities(&two)[0]["id"] == json!(alice.id));
  assert_eq!(on(&one, &alice.channel, &alice, "GET [list]/authors", Value::Null).unwrap().as_array().unwrap().len(), 2);
  assert_eq!(identities(&two)[0]["device"], shown["device"]);
  let laptop = crate::Identity { device: shown["device"].as_str().unwrap().to_string(), ..alice.clone() };

  // Alice adds [chat] to her personal channel, and each device's message reaches the other.
  on_awaited(&one, &alice.personal, &alice, "POST [@carbon]/services", json!({"name": "chat"})).unwrap();
  on_awaited(&one, &alice.personal, &alice, "POST [chat]/run", json!({"do": [{"insert": "from the phone"}]})).unwrap();
  until_within(NETWORK, || chat(&two, &laptop.personal) == ["from the phone"]);
  on_awaited(&two, &laptop.personal, &laptop, "POST [chat]/run", json!({"do": [{"insert": "from the laptop"}]})).unwrap();
  until_within(NETWORK, || chat(&one, &alice.personal) == ["from the laptop", "from the phone"]);
}

// An iroh relay on localhost, serving plain HTTP, and its URL.
fn relay() -> (Server, String) {
  let mut config = ServerConfig::default();
  config.relay = Some(RelayConfig::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))));
  let server = runtime().block_on(Server::spawn(config)).unwrap();
  let url = format!("http://{}", server.http_addr().unwrap());
  (server, url)
}

// A p2panda node behind a relay, as a bootstrap for others: its id.
fn bootstrap(relay: &str) -> (p2panda::Node, String) {
  let builder = p2panda::builder().mdns_mode(p2panda::network::MdnsDiscoveryMode::Disabled).relay_url(relay.parse().unwrap());
  let node = runtime().block_on(builder.spawn()).unwrap();
  let id = node.id().to_hex();
  (node, id)
}

// mDNS's multicast group.
const MDNS: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

// Why this host cannot run mDNS, if it cannot: it lets no socket join a multicast group.
fn no_multicast() -> Option<String> {
  let joined = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|socket| socket.join_multicast_v4(&MDNS, &Ipv4Addr::UNSPECIFIED));
  joined.err().map(|error| error.to_string())
}

#[test]
fn one_identity_welcomes_a_second_device_and_chats_between_them_over_mdns() {
  if let Some(why) = no_multicast() {
    return eprintln!("skipped: mDNS needs multicast, which this host does not offer ({why})");
  }
  flow("mode = \"ref\"\nmdns = \"active\"");
}

#[test]
fn one_identity_welcomes_a_second_device_and_chats_between_them_through_a_relay_and_a_bootstrap() {
  let (_relay, url) = relay();
  let (_node, node) = bootstrap(&url);
  let configurations = [
    format!("mode = \"ref\"\nmdns = \"off\"\nrelays = [\"{url}\"]"),
    format!("mode = \"ref\"\nmdns = \"off\"\nrelays = [\"{url}\"]\nbootstrap = [{{node = \"{node}\", relay = \"{url}\"}}]"),
  ];
  configurations.iter().for_each(|sync| flow(sync));
}

// The identities a channel names as members, on a device.
fn members(carbon: &Rc<crate::Carbon>, channel: &str) -> Vec<String> {
  let read = || carbon.read_tables(channel, |db| db.all("SELECT identity FROM member ORDER BY identity", &[]));
  read().map(|rows| rows.iter().map(|row| row["identity"].as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

// Whether a device holds a channel and the service it names `[name]`.
fn holds(carbon: &Rc<crate::Carbon>, channel: &str, name: &str) -> bool {
  carbon.named(channel, name).is_ok()
}

// A channel alice creates in her personal channel, running [chat]: its id.
fn chat_channel(carbon: &Rc<crate::Carbon>, alice: &crate::Identity, name: &str) -> String {
  let created = on_awaited(carbon, &alice.personal, alice, "POST [@carbon]/channel", json!({"name": name})).unwrap();
  let channel = created["channel"].as_str().unwrap().to_string();
  on_awaited(carbon, &channel, alice, "POST [@carbon]/services", json!({"name": "chat"})).unwrap();
  channel
}

#[test]
fn identities_join_channels_both_ways_and_a_members_new_device_follows_its_list() {
  let (_relay, url) = relay();
  let sync = format!("mode = \"ref\"\nmdns = \"off\"\nrelays = [\"{url}\"]");
  let ((_phone, phone), (_sallys, sallys), (_laptop, laptop)) = (syncing(&sync), syncing(&sync), syncing(&sync));
  [&phone, &sallys, &laptop].iter().for_each(|carbon| register_script(carbon, "chat", &[]));
  let alice = found(&phone, "alice", &[]);
  let sally = found(&sallys, "sally", &[]);
  let room = chat_channel(&phone, &alice, "Room");

  // Alice invites sally into the room; sally accepts from her personal channel.
  let invited = on_awaited(&phone, &room, &alice, "POST [channel]/invite", json!({"contact": "sally"})).unwrap();
  on_awaited(&sallys, &sally.personal, &sally, "POST [channel]/accept", json!({"code": invited["code"]})).unwrap();
  until_within(NETWORK, || members(&phone, &room).contains(&sally.id) && holds(&sallys, &room, "chat"));
  assert_eq!(on(&phone, &room, &alice, "GET [channel]/invitations", Value::Null).unwrap(), json!([]), "an accepted invitation is spent");
  on_awaited(&sallys, &room, &sally, "POST [chat]/run", json!({"do": [{"insert": "from sally"}]})).unwrap();
  until_within(NETWORK, || chat(&phone, &room) == ["from sally"]);

  // Sally invites her laptop, which joins the room as her list comes to name it.
  let invitation = on_awaited(&sallys, &sally.channel, &sally, "POST [identity]/invite", json!({"name": "Laptop"})).unwrap();
  let accepted = awaited(|answer| laptop.call(None, None, "POST [@carbon]/accept", json!({"code": invitation["code"]}), answer)).unwrap();
  until_within(NETWORK, || identities(&laptop)[0]["id"] == json!(sally.id));
  let sallys_laptop = crate::Identity { device: accepted["device"].as_str().unwrap().to_string(), ..sally.clone() };
  until_within(NETWORK, || holds(&laptop, &room, "chat"));
  on_awaited(&laptop, &room, &sallys_laptop, "POST [chat]/run", json!({"do": [{"insert": "from sally's laptop"}]})).unwrap();
  until_within(NETWORK, || chat(&phone, &room) == ["from sally", "from sally's laptop"]);

  // Sally asks to join alice's desk, showing a code, which alice scans to welcome her.
  let desk = chat_channel(&phone, &alice, "Desk");
  let asked = on_awaited(&sallys, &sally.personal, &sally, "POST [channel]/request", json!({})).unwrap();
  let welcomed = on_awaited(&phone, &desk, &alice, "POST [channel]/welcome", json!({"code": asked["code"]})).unwrap();
  assert_eq!(welcomed, json!({"identity": sally.id, "access": "write"}));
  until_within(NETWORK, || holds(&sallys, &desk, "chat") && holds(&laptop, &desk, "chat"));
}
