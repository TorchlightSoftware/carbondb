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
use crate::nodes::{network_id, runtime};
use crate::testing::{CHAT, add, awaited, found, on, on_awaited, syncing, until_within};

// How long two devices may take to find each other and sync.
const NETWORK: Duration = Duration::from_secs(60);

// The texts of a channel's `[chat]` messages on a device, in the order they
// were sent, as an identity there reads them, once the device holds it.
fn chat(carbon: &Rc<crate::Carbon>, channel: &str, reader: &crate::Identity) -> Vec<String> {
  let messages = on(carbon, channel, reader, "GET [chat]/messages", Value::Null).unwrap_or_default();
  messages.as_array().into_iter().flatten().map(|message| message["text"].as_str().unwrap().to_string()).collect()
}

// Post a message to a channel's `[chat]`, as an identity on a device.
fn say(carbon: &Rc<crate::Carbon>, channel: &str, writer: &crate::Identity, text: &str) {
  on_awaited(carbon, channel, writer, "POST [chat]/messages", json!({"text": text})).unwrap();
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
  add(&one, "chat", CHAT).unwrap();
  add(&two, "chat", CHAT).unwrap();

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
  say(&one, &alice.personal, &alice, "from the phone");
  until_within(NETWORK, || chat(&two, &laptop.personal, &laptop) == ["from the phone"]);
  say(&two, &laptop.personal, &laptop, "from the laptop");
  until_within(NETWORK, || chat(&one, &alice.personal, &alice) == ["from the phone", "from the laptop"]);
}

// An iroh relay on localhost, serving plain HTTP, and its URL.
fn relay() -> (Server, String) {
  let mut config = ServerConfig::default();
  config.relay = Some(RelayConfig::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))));
  let server = runtime().block_on(Server::spawn(config)).unwrap();
  let url = format!("http://{}", server.http_addr().unwrap());
  (server, url)
}

// A p2panda node on CarbonDB's network behind a relay, as a bootstrap for others: its id.
fn bootstrap(relay: &str) -> (p2panda::Node, String) {
  let builder = p2panda::builder().network_id(network_id()).mdns_mode(p2panda::network::MdnsDiscoveryMode::Disabled).relay_url(relay.parse().unwrap());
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

// Alice's phone, sally's phone and a fresh laptop, syncing through a relay
// on localhost, with sally invited into alice's room, which she accepted.
struct Room {
  _relay: Server,
  _directories: [tempfile::TempDir; 3],
  phone: Rc<crate::Carbon>,
  sallys: Rc<crate::Carbon>,
  laptop: Rc<crate::Carbon>,
  alice: crate::Identity,
  sally: crate::Identity,
  room: String,
}

fn sally_in_alices_room() -> Room {
  let (relay, url) = relay();
  let sync = format!("mode = \"ref\"\nmdns = \"off\"\nrelays = [\"{url}\"]");
  let ((phone_directory, phone), (sallys_directory, sallys), (laptop_directory, laptop)) = (syncing(&sync), syncing(&sync), syncing(&sync));
  [&phone, &sallys, &laptop].iter().for_each(|carbon| add(carbon, "chat", CHAT).unwrap());
  let alice = found(&phone, "alice", &[]);
  let sally = found(&sallys, "sally", &[]);
  let room = chat_channel(&phone, &alice, "Room");
  let invited = on_awaited(&phone, &room, &alice, "POST [channel]/invite", json!({"contact": "sally"})).unwrap();
  on_awaited(&sallys, &sally.personal, &sally, "POST [channel]/accept", json!({"code": invited["code"]})).unwrap();
  until_within(NETWORK, || members(&phone, &room).contains(&sally.id) && holds(&sallys, &room, "chat"));
  Room { _relay: relay, _directories: [phone_directory, sallys_directory, laptop_directory], phone, sallys, laptop, alice, sally, room }
}

// Sally invites the laptop as a device of hers, which joins the room as her list comes to name it: the laptop as sally.
fn sallys_laptop(at: &Room) -> crate::Identity {
  let invitation = on_awaited(&at.sallys, &at.sally.channel, &at.sally, "POST [identity]/invite", json!({"name": "Laptop"})).unwrap();
  let accepted = awaited(|answer| at.laptop.call(None, None, "POST [@carbon]/accept", json!({"code": invitation["code"]}), answer)).unwrap();
  until_within(NETWORK, || identities(&at.laptop)[0]["id"] == json!(at.sally.id));
  until_within(NETWORK, || holds(&at.laptop, &at.room, "chat"));
  crate::Identity { device: accepted["device"].as_str().unwrap().to_string(), ..at.sally.clone() }
}

#[test]
fn identities_join_channels_both_ways_and_a_members_new_device_follows_its_list() {
  let at = sally_in_alices_room();
  let Room { phone, sallys, laptop, alice, sally, room, .. } = &at;
  assert_eq!(on(phone, room, alice, "GET [channel]/invitations", Value::Null).unwrap(), json!([]), "an accepted invitation is spent");
  say(sallys, room, sally, "from sally");
  until_within(NETWORK, || chat(phone, room, alice) == ["from sally"]);

  // Sally's laptop joins the room as her list comes to name it.
  let sallys_laptop = sallys_laptop(&at);
  say(laptop, room, &sallys_laptop, "from sally's laptop");
  until_within(NETWORK, || chat(phone, room, alice) == ["from sally", "from sally's laptop"]);

  // Sally asks to join alice's desk, showing a code, which alice scans to welcome her.
  let desk = chat_channel(phone, alice, "Desk");
  let asked = on_awaited(sallys, &sally.personal, sally, "POST [channel]/request", json!({})).unwrap();
  let welcomed = on_awaited(phone, &desk, alice, "POST [channel]/welcome", json!({"code": asked["code"]})).unwrap();
  assert_eq!(welcomed, json!({"identity": sally.id, "access": "write"}));
  until_within(NETWORK, || holds(sallys, &desk, "chat") && holds(laptop, &desk, "chat"));
}

// The devices a channel cuts off, on a device.
fn cut_devices(carbon: &Rc<crate::Carbon>, channel: &str) -> Vec<String> {
  carbon.opened(channel).and_then(|store| store.channel.cutoffs().ok()).map(|cutoffs| cutoffs.cut_devices().into_iter().collect()).unwrap_or_default()
}

#[test]
fn a_revoked_device_is_cut_off_in_each_channel_of_its_identity_and_a_member_who_leaves_drops_the_channel() {
  let at = sally_in_alices_room();
  let Room { phone, sallys, sally, room, .. } = &at;
  let sallys_laptop = sallys_laptop(&at);

  // Sally revokes her laptop: her list marks it revoked, and alice's room cuts it off.
  let revoked = on_awaited(sallys, &sally.channel, sally, &format!("DELETE [identity]/devices/{}", sallys_laptop.device), Value::Null).unwrap();
  assert_eq!(revoked, json!({"pubkey": sallys_laptop.device, "revoked": true}));
  until_within(NETWORK, || cut_devices(phone, room) == [sallys_laptop.device.clone()]);
  let authors = on(sallys, &sally.channel, sally, "GET [list]/authors", Value::Null).unwrap();
  let laptops = authors.as_array().unwrap().iter().find(|author| author["device"] == json!(sallys_laptop.device)).unwrap();
  assert_eq!(laptops["revoked_by"], json!(sally.device));

  // Sally leaves the room: alice's room no longer names her, and sally's phone no longer holds it.
  on_awaited(sallys, room, sally, "POST [channel]/leave", Value::Null).unwrap();
  until_within(NETWORK, || !members(phone, room).contains(&sally.id));
  until_within(NETWORK, || !holds(sallys, room, "chat"));
  assert!(cut_devices(phone, room).contains(&sally.device), "sally's phone is cut off");
}
