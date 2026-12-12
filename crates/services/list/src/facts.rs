//! What a list publishes, and how anyone holding its entries reads its
//! authors back. Each entry is one fact, at the place in its channel's shared
//! order of the op that wrote it, published by that op's device. The list's
//! origin names its first author, whose key its id is the hash of; every
//! other author is listed by an author already listed, and an author is
//! revoked by one listed and not revoked. A reader keeps only the entries that
//! chain back to the origin this way, in the channel's order, so an entry
//! anyone else publishes on the list's topic counts for nothing. A revoked
//! author stays named: the ops it made before it was revoked still count, as
//! far as each channel's revocation of it says.

use std::collections::BTreeMap;

use carbondb_service_bindings::hash::hash;
use serde::{Deserialize, Serialize};
use serde_json::json;

// Where the op that wrote an entry sits in its channel's shared order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Place {
  pub time: u64,
  pub device: String,
  pub hash: String,
}

// One fact a list publishes. `bundle` is the device's p2panda key bundle, as
// p2panda encodes it with its key, which a manager of a channel needs to add
// the device to the channel's space; a device that does not sync has none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fact {
  // The list's first author.
  Origin { device: String, bundle: Option<String> },
  // An author listed by one already listed.
  Author { device: String, bundle: Option<String> },
  // An author no longer acting for the list, revoked by one listed.
  Revoked { device: String },
}

// An author as a list names it: its key bundle, and the author that revoked
// it, if one did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Author {
  pub bundle: Option<String>,
  pub revoked_by: Option<String>,
}

impl Author {
  // Whether it still acts for the list.
  pub fn acting(&self) -> bool {
    self.revoked_by.is_none()
  }
}

// An entry of a list, as its stream carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
  pub list: String,
  pub place: Place,
  pub fact: Fact,
}

// An entry as it arrived, with the device whose signature p2panda verified on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Signed {
  pub signer: String,
  pub entry: Entry,
}

// A list's id: the hash of its origin, which names its first author. An
// identity's id is its list's.
pub fn id_of(device: &str) -> String {
  hash(&json!({"key": "POST [list]/origin", "input": {"device": device}}))
}

// A list's authors, from the entries that arrived: those of this list, each
// published by the device whose op wrote it, in the channel's order, the
// origin first, every later author listed, or revoked, by one listed and not
// revoked before it.
pub fn authors(list: &str, arrived: &[Signed]) -> BTreeMap<String, Author> {
  let mut ordered: Vec<&Signed> = arrived.iter().filter(|signed| signed.entry.list == list && signed.entry.place.device == signed.signer).collect();
  ordered.sort_by(|one, other| one.entry.place.cmp(&other.entry.place));
  ordered.into_iter().fold(BTreeMap::new(), |listed, signed| admit(list, listed, signed))
}

// Whether a list names a device as an author, revoked or not: its origin
// device, whose key its id is the hash of, before any entry arrives, or an
// author its entries list.
pub fn names(list: &str, arrived: &[Signed], device: &str) -> bool {
  id_of(device) == list || authors(list, arrived).contains_key(device)
}

// The authors after an entry, when the authors before it admit it: its
// origin, the first; an author listed, or revoked, by one acting for the list.
fn admit(list: &str, mut listed: BTreeMap<String, Author>, signed: &Signed) -> BTreeMap<String, Author> {
  let acting = listed.get(&signed.signer).is_some_and(Author::acting);
  match &signed.entry.fact {
    Fact::Origin { device, bundle } if listed.is_empty() && *device == signed.signer && id_of(device) == list => {
      listed.insert(device.clone(), Author { bundle: bundle.clone(), revoked_by: None });
    }
    Fact::Author { device, bundle } if acting => {
      listed.entry(device.clone()).or_insert(Author { bundle: bundle.clone(), revoked_by: None });
    }
    Fact::Revoked { device } if acting => {
      listed.entry(device.clone()).and_modify(|author| author.revoked_by = Some(signed.signer.clone()));
    }
    _ => {}
  }
  listed
}

#[cfg(test)]
mod tests {
  use super::*;

  fn signed(signer: &str, list: &str, time: u64, fact: Fact) -> Signed {
    Signed { signer: signer.into(), entry: Entry { list: list.into(), place: Place { time, device: signer.into(), hash: format!("{signer}{time}") }, fact } }
  }

  fn origin(device: &str) -> Fact {
    Fact::Origin { device: device.into(), bundle: None }
  }

  fn author(device: &str) -> Fact {
    Fact::Author { device: device.into(), bundle: Some(format!("{device}-bundle")) }
  }

  #[test]
  fn reads_the_authors_that_chain_back_to_the_origin() {
    let list = id_of("a1");
    let other = id_of("z9");
    let cases: [(&str, Vec<Signed>, &[&str]); 8] = [
      ("the origin alone", vec![signed("a1", &list, 1, origin("a1"))], &["a1"]),
      ("an author listed by the origin", vec![signed("a1", &list, 1, origin("a1")), signed("a1", &list, 2, author("b2"))], &["a1", "b2"]),
      ("a chain through a listed author", vec![signed("a1", &list, 1, origin("a1")), signed("a1", &list, 2, author("b2")), signed("b2", &list, 3, author("c3"))], &["a1", "b2", "c3"]),
      ("entries that arrived out of order", vec![signed("b2", &list, 3, author("c3")), signed("a1", &list, 2, author("b2")), signed("a1", &list, 1, origin("a1"))], &["a1", "b2", "c3"]),
      ("an author listed by a device not listed", vec![signed("a1", &list, 1, origin("a1")), signed("x7", &list, 2, author("x8"))], &["a1"]),
      ("an author listed before its lister was", vec![signed("a1", &list, 1, origin("a1")), signed("b2", &list, 2, author("c3")), signed("a1", &list, 3, author("b2"))], &["a1", "b2"]),
      ("an origin whose device the id is not the hash of", vec![signed("z9", &list, 1, origin("z9"))], &[]),
      ("another list's entries", vec![signed("z9", &other, 1, origin("z9")), signed("a1", &list, 1, origin("a1"))], &["a1"]),
    ];
    for (why, arrived, expected) in cases {
      assert_eq!(authors(&list, &arrived).into_keys().collect::<Vec<_>>(), expected, "{why}");
    }
  }

  #[test]
  fn counts_an_entry_only_from_the_device_whose_op_wrote_it() {
    let list = id_of("a1");
    let mut relayed = signed("a1", &list, 2, author("b2"));
    relayed.signer = "x7".into();
    assert_eq!(authors(&list, &[signed("a1", &list, 1, origin("a1")), relayed]).into_keys().collect::<Vec<_>>(), ["a1"]);
  }

  #[test]
  fn names_its_origin_device_before_any_entry_arrives() {
    let list = id_of("a1");
    let arrived = [signed("a1", &list, 1, origin("a1")), signed("a1", &list, 2, author("b2"))];
    let cases = [("the origin, with nothing arrived", &[][..], "a1", true), ("an author listed", &arrived[..], "b2", true), ("a device not listed", &arrived[..], "c3", false)];
    for (why, arrived, device, named) in cases {
      assert_eq!(names(&list, arrived, device), named, "{why}");
    }
  }

  #[test]
  fn keeps_each_author_key_bundle() {
    let list = id_of("a1");
    let listed = authors(&list, &[signed("a1", &list, 1, origin("a1")), signed("a1", &list, 2, author("b2"))]);
    assert_eq!(listed.get("b2").map(|author| author.bundle.clone()), Some(Some("b2-bundle".to_string())));
  }

  #[test]
  fn an_author_revoked_by_one_acting_for_the_list_stays_named_and_acts_no_more() {
    let list = id_of("a1");
    let revoke = |device: &str| Fact::Revoked { device: device.into() };
    let listed = [signed("a1", &list, 1, origin("a1")), signed("a1", &list, 2, author("b2"))];
    // Each case: why, the entries after the listing, and each device revoked with who revoked it.
    type Case<'a> = (&'a str, Vec<Signed>, &'a [(&'a str, &'a str)]);
    let cases: [Case; 5] = [
      ("revoked by the origin", vec![signed("a1", &list, 3, revoke("b2"))], &[("b2", "a1")]),
      ("revoked by another author", vec![signed("a1", &list, 3, author("c3")), signed("c3", &list, 4, revoke("b2"))], &[("b2", "c3")]),
      ("revoked by a device not listed", vec![signed("x7", &list, 3, revoke("b2"))], &[]),
      ("a revoked author revokes no one", vec![signed("a1", &list, 3, revoke("b2")), signed("b2", &list, 4, revoke("a1"))], &[("b2", "a1")]),
      ("nor lists anyone", vec![signed("b2", &list, 3, revoke("b2")), signed("b2", &list, 4, author("d4"))], &[("b2", "b2")]),
    ];
    for (why, later, revoked) in cases {
      let read = authors(&list, &[listed.to_vec(), later].concat());
      let by: Vec<(&str, &str)> = read.iter().filter_map(|(device, author)| author.revoked_by.as_deref().map(|by| (device.as_str(), by))).collect();
      assert_eq!(by, revoked, "{why}");
      assert!(!read.contains_key("d4"), "{why}");
      assert!(names(&list, &[listed.to_vec(), vec![signed("a1", &list, 3, revoke("b2"))]].concat(), "b2"), "{why}: still named");
    }
  }
}
