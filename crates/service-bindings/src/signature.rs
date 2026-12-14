//! Writes a service accepts only on `[@carbon]`'s word, such as `[channel]`
//! naming a space the core created. Such a write carries a
//! signature by its op's device key over what it records: only the core holds
//! device keys, so only `[@carbon]` can make one, and the service checks it
//! against the op's device, which every replica does alike. It is an agreement
//! between `[@carbon]` and the service, not a rule of the core's.

use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Value, json};

use crate::error::{Result, ServiceError, forbidden};
use crate::hash::{canonical, from_hex};
use crate::op::Op;

// What is signed for a write: its key and what it records, canonically encoded.
pub fn claim(key: &str, recorded: &Value) -> Vec<u8> {
  canonical(&json!({"key": key, "recorded": recorded})).into_bytes()
}

// Check that what a write records was signed by its op's device.
pub fn check(op: Option<&Op>, key: &str, recorded: &Value, signature: &str) -> Result<()> {
  let device = op.and_then(|op| op.device.as_deref()).ok_or_else(|| unsigned(key))?;
  let signature_bytes: [u8; 64] = from_hex(signature).and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| unsigned(key))?;
  let verifying = verifying_key(device).ok_or_else(|| unsigned(key))?;
  verifying.verify_strict(&claim(key, recorded), &Signature::from_bytes(&signature_bytes)).map_err(|_| unsigned(key))
}

// Signatures checked as one batch: each a device's key and a signature, in hex, and the bytes it signs.
pub type Batch<'a> = [(&'a str, &'a str, Vec<u8>)];

// How a batch is checked: `all_verify`, or a test's stand-in.
pub type CheckBatch = dyn Fn(&Batch) -> bool;

// Whether every signature in a batch is by its device, over its message.
pub fn all_verify(signed: &Batch) -> bool {
  let parsed: Option<Vec<(VerifyingKey, Signature)>> = signed.iter().map(|(device, signature, _)| Some((verifying_key(device)?, Signature::from_bytes(&from_hex(signature)?.try_into().ok()?)))).collect();
  let Some(parsed) = parsed else { return false };
  let (keys, signatures): (Vec<VerifyingKey>, Vec<Signature>) = parsed.into_iter().unzip();
  let messages: Vec<&[u8]> = signed.iter().map(|(_, _, message)| message.as_slice()).collect();
  ed25519_dalek::verify_batch(&messages, &signatures, &keys).is_ok()
}

// A device's key, from its hex id.
fn verifying_key(device: &str) -> Option<VerifyingKey> {
  VerifyingKey::from_bytes(&from_hex(device)?.try_into().ok()?).ok()
}

fn unsigned(key: &str) -> ServiceError {
  forbidden(format!("{key} records only what [@carbon] signed with the op's device key"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use ed25519_dalek::{Signer, SigningKey};

  fn op(device: &str) -> Op {
    serde_json::from_value(json!({"key": "POST [channel]/services", "input": {}, "author": "a", "device": device, "version": "v1", "time": 1, "hash": "h"})).unwrap()
  }

  #[test]
  fn accepts_only_what_the_ops_device_signed() {
    let (device, other) = (SigningKey::from_bytes(&[7; 32]), SigningKey::from_bytes(&[8; 32]));
    let recorded = json!({"name": "chat", "space": "s1"});
    let signed = crate::hash::to_hex(&device.sign(&claim("POST [channel]/services", &recorded)).to_bytes());
    let device_hex = crate::hash::to_hex(device.verifying_key().as_bytes());
    let cases = [
      ("signed by the op's device", op(&device_hex), recorded.clone(), signed.clone(), Ok(())),
      ("signed by another device", op(&crate::hash::to_hex(other.verifying_key().as_bytes())), recorded.clone(), signed.clone(), Err(403)),
      ("something else recorded", op(&device_hex), json!({"name": "chat", "space": "s2"}), signed.clone(), Err(403)),
      ("no signature", op(&device_hex), recorded.clone(), String::new(), Err(403)),
    ];
    for (why, op, recorded, signature, expected) in cases {
      assert_eq!(check(Some(&op), "POST [channel]/services", &recorded, &signature).map_err(|error| error.status), expected, "{why}");
    }
  }

  #[test]
  fn a_batch_verifies_only_when_every_signature_is_its_devices_over_its_message() {
    let keys = [SigningKey::from_bytes(&[7; 32]), SigningKey::from_bytes(&[8; 32])];
    let id = |key: &SigningKey| crate::hash::to_hex(key.verifying_key().as_bytes());
    let signed = |key: &SigningKey, message: &[u8]| (id(key), crate::hash::to_hex(&key.sign(message).to_bytes()), message.to_vec());
    let (first, second) = (signed(&keys[0], b"one"), signed(&keys[1], b"two"));
    let batch = |items: &[&(String, String, Vec<u8>)]| all_verify(&items.iter().map(|(device, signature, message)| (device.as_str(), signature.as_str(), message.clone())).collect::<Vec<_>>());
    let swapped = (first.0.clone(), first.1.clone(), b"two".to_vec());
    let unparsable = (first.0.clone(), "not hex".to_string(), b"one".to_vec());
    type Case<'a> = (&'a str, Vec<&'a (String, String, Vec<u8>)>, bool);
    let cases: [Case; 4] = [
      ("each by its device over its message", vec![&first, &second], true),
      ("none", vec![], true),
      ("one over another message", vec![&swapped, &second], false),
      ("one not a signature", vec![&first, &unparsable], false),
    ];
    for (why, items, verifies) in cases {
      assert_eq!(batch(&items), verifies, "{why}");
    }
  }
}
