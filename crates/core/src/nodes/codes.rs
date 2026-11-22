//! What two devices pairing say: the code one hands the other out of band,
//! as a QR code or a JSON token, and the messages they then exchange on the
//! ephemeral topic its secret names. CarbonDB carries no code itself.
//!
//! A code says where to reach the device that made it and carries a pairing
//! secret; a request code also says who asks. Each message is sealed with
//! the secret, so only the code's holders read it, and p2panda signs it with
//! its sender's device key. The side that joins asks, again and again, since
//! ephemeral messages are not stored; the side already in answers, once with
//! the identity or the channel joined.

use std::str::FromStr;

use p2panda::spaces::Member;
use p2panda::{NodeId, RelayUrl, Topic};
use p2panda_encryption::crypto::aead::{aead_decrypt, aead_encrypt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{Result, bad_request, internal};
use crate::hash::to_hex;
use carbondb_service_bindings::hash::from_hex;

// Where a device can be reached: its node, through a relay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
  pub node: String,
  pub relay: String,
}

impl Reach {
  pub fn parsed(&self) -> Result<(NodeId, RelayUrl)> {
    let node = NodeId::from_str(&self.node).map_err(|error| bad_request(format!("A code names no node: {error}")))?;
    let relay = RelayUrl::from_str(&self.relay).map_err(|error| bad_request(format!("A code names no relay: {error}")))?;
    Ok((node, relay))
  }
}

// What an invitation admits: a device to an identity, or an identity to a channel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Admits {
  Device,
  Identity,
}

// A code, as its JSON text carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "lowercase", deny_unknown_fields)]
pub enum Code {
  // A device asking to join an identity: its p2panda member, its key and key
  // bundle as p2panda encodes them, in hex.
  Device { member: String, secret: String, reach: Vec<Reach> },
  // An identity asking to join a channel.
  Identity { identity: String, secret: String, reach: Vec<Reach> },
  // An invitation, answered only by the device that made it.
  Invitation { admits: Admits, secret: String, reach: Vec<Reach> },
}

impl Code {
  pub fn encode(&self) -> String {
    serde_json::to_string(self).expect("a code encodes")
  }

  // A code from its text, its member verified and its secret whole.
  pub fn decode(text: &str) -> Result<Code> {
    let code: Code = serde_json::from_str(text).map_err(|_| bad_request("Not a code a device showed"))?;
    secret(code.secret())?;
    if let Code::Device { member, .. } = &code {
      self::member(member)?;
    }
    code.reach().iter().map(Reach::parsed).collect::<Result<Vec<_>>>()?;
    Ok(code)
  }

  pub fn secret(&self) -> &str {
    match self {
      Code::Device { secret, .. } | Code::Identity { secret, .. } | Code::Invitation { secret, .. } => secret,
    }
  }

  pub fn reach(&self) -> &[Reach] {
    match self {
      Code::Device { reach, .. } | Code::Identity { reach, .. } | Code::Invitation { reach, .. } => reach,
    }
  }
}

// A p2panda member from its hex, its key bundle checked against its key.
pub fn member(text: &str) -> Result<Member> {
  let malformed = || bad_request("Not a device's p2panda member");
  let member = Member::from_bytes(&from_hex(text).ok_or_else(malformed)?).map_err(|_| malformed())?;
  member.verify().map_err(|error| bad_request(format!("The device key and key bundle do not match: {error}")))?;
  Ok(member)
}

// A pairing secret from its hex.
pub fn secret(text: &str) -> Result<[u8; 32]> {
  from_hex(text).and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| bad_request("A code's secret is malformed"))
}

// A new pairing secret, in hex.
pub fn new_secret() -> Result<String> {
  let mut secret = [0u8; 32];
  getrandom::fill(&mut secret).map_err(|error| internal(format!("No randomness for a pairing secret: {error}")))?;
  Ok(to_hex(&secret))
}

// The ephemeral topic a pairing secret names.
pub fn topic(secret: &[u8; 32]) -> Topic {
  Topic::from(p2panda::Hash::digest(secret))
}

// Who asks to join, as the joining side says on the topic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Asked {
  Device { member: String },
  Identity { identity: String },
}

// What the side already in answers: the identity a device joined, or the channel an identity joined.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answered {
  Identity { slug: String, id: String, channel: String, personal: String },
  Channel { channel: String, kind: String, name: String },
}

// What travels on a pairing topic, each sealed with the pairing secret.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Pairing {
  Ask { nonce: String, sealed: String },
  Answer { nonce: String, sealed: String },
}

// Seal what one side says with the pairing secret.
pub fn seal(secret: &[u8; 32], said: &impl Serialize) -> Result<(String, String)> {
  let mut nonce = [0u8; 12];
  getrandom::fill(&mut nonce).map_err(|error| internal(format!("No randomness for a nonce: {error}")))?;
  let sealed = aead_encrypt(secret, &serde_json::to_vec(said)?, nonce, None).map_err(|error| internal(format!("Cannot seal a pairing: {error}")))?;
  Ok((to_hex(&nonce), to_hex(&sealed)))
}

// What a sealed message says, when it opens with the pairing secret.
pub fn open<T: DeserializeOwned>(secret: &[u8; 32], nonce: &str, sealed: &str) -> Option<T> {
  let nonce: [u8; 12] = from_hex(nonce)?.try_into().ok()?;
  let plain = aead_decrypt(secret, &from_hex(sealed)?, nonce, None).ok()?;
  serde_json::from_slice(&plain).ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn what_one_side_says_opens_only_with_its_pairing_secret() {
    let answered = Answered::Channel { channel: "c".into(), kind: "team".into(), name: "Sales".into() };
    let (nonce, sealed) = seal(&[7; 32], &answered).unwrap();
    assert_eq!(open::<Answered>(&[7; 32], &nonce, &sealed), Some(answered));
    assert_eq!(open::<Answered>(&[8; 32], &nonce, &sealed), None);
  }

  #[test]
  fn a_code_reads_back_from_its_text() {
    let reach = vec![Reach { node: "a1".repeat(32), relay: "http://127.0.0.1:3340/".into() }];
    let codes = [
      Code::Identity { identity: "i".into(), secret: "07".repeat(32), reach: reach.clone() },
      Code::Invitation { admits: Admits::Device, secret: "07".repeat(32), reach: vec![] },
    ];
    for code in codes {
      assert_eq!(Code::decode(&code.encode()).unwrap(), code);
    }
  }

  #[test]
  fn refuses_text_that_is_not_a_code() {
    let texts = [
      "".to_string(),
      "zz".to_string(),
      r#"{"code":"identity","identity":"i","secret":"07","reach":[]}"#.to_string(),
      format!(r#"{{"code":"device","member":"00","secret":"{}","reach":[]}}"#, "07".repeat(32)),
      format!(r#"{{"code":"invitation","admits":"device","secret":"{}","reach":[{{"node":"x","relay":"y"}}]}}"#, "07".repeat(32)),
    ];
    for text in texts {
      assert_eq!(Code::decode(&text).err().map(|error| error.status), Some(400), "{text}");
    }
  }
}
