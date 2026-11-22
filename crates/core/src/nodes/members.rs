//! Who holds a channel, in p2panda: the devices each of its members' lists
//! names, at the member's access. A channel records its members as
//! identities (`[channel]`), never their devices, which are each identity's
//! list's to say (`lists`). p2panda adds devices to a space one by one, and
//! only a member at `manage` adds any, so a device of a manager of the
//! channel, whenever it is online, follows each member's list and adds the
//! devices it names that the channel's space lacks: as the channel is
//! followed, as its members change, and as a member's list changes. Their key
//! bundles come from the list too. Adding a device already added changes
//! nothing, so this also repairs what a crash cut short. It is best effort
//! until p2panda lets an identity act as a group of its devices
//! (stories/backlog/upstream-group-write.md).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use p2panda::spaces::Space;
use p2panda::{AccessLevel, VerifyingKey};
use serde_json::Value;

use super::{codes, on_network};
use crate::carbon::Carbon;
use crate::error::{Result, bad_request, internal};
use crate::ops::oplog::LogRow;

// A device to add to a space: its key, its key bundle when its list has it, and its member's access.
struct Admitted {
  device: String,
  bundle: Option<String>,
  access: AccessLevel,
}

impl Carbon {
  // Add to a channel's space the devices its members' lists name that it
  // lacks, when the identity whose node follows it manages the channel.
  pub(crate) fn admit_members(self: &Rc<Self>, space: &str) {
    let Some(followed) = self.followed(space) else { return };
    let members = match self.managed_members(space, &followed.identity) {
      Ok(Some(members)) => members,
      Ok(None) => return,
      Err(error) => return eprintln!("[carbondb] {space}: {}", error.message),
    };
    members.keys().for_each(|identity| self.follow_list(&followed.identity, identity));
    let admitted: Vec<Admitted> = members.iter().flat_map(|(identity, access)| self.authors(identity).into_iter().map(move |(device, bundle)| Admitted { device, bundle, access: *access })).filter(|admitted| admitted.device != followed.device && !followed.adding.borrow().contains(&admitted.device)).collect();
    if admitted.is_empty() {
      return;
    }
    followed.adding.borrow_mut().extend(admitted.iter().map(|admitted| admitted.device.clone()));
    let (carbon, space, target) = (Rc::clone(self), space.to_string(), Arc::clone(&followed.space));
    self.with_node(&followed.identity.clone(), Box::new(move |node| {
      let devices: Vec<String> = admitted.iter().map(|admitted| admitted.device.clone()).collect();
      let added = async move {
        let node = node?;
        for admitted in &admitted {
          if let Some(member) = admitted.bundle.as_deref().and_then(|bundle| codes::member(bundle).ok()) {
            let _ = node.register_member(member).await;
          }
        }
        let keys = admitted.iter().map(|admitted| Ok((key(&admitted.device)?, admitted.access))).collect::<Result<Vec<_>>>()?;
        add_members(&target, &keys).await
      };
      let finished = Rc::clone(&carbon);
      on_network(&carbon, added, move |added: Result<()>| {
        if let Some(followed) = finished.followed(&space) {
          devices.iter().for_each(|device| {
            followed.adding.borrow_mut().remove(device);
          });
        }
        if let Err(error) = added {
          eprintln!("[carbondb] {space}: {}", error.message);
        }
      });
    }));
  }

  // A channel's members and their access, when an identity manages it; none when it does not.
  fn managed_members(self: &Rc<Self>, channel: &str, identity: &str) -> Result<Option<BTreeMap<String, AccessLevel>>> {
    let (origin, members) = self.read_tables(channel, |db| Ok((db.get("SELECT manage FROM origin", &[])?, db.all("SELECT identity, access FROM member", &[])?)))?;
    let managers: Vec<String> = serde_json::from_str(origin["manage"].as_str().unwrap_or("[]"))?;
    if !managers.iter().any(|manager| manager == identity) {
      return Ok(None);
    }
    members.iter().map(|row: &Value| Ok((row["identity"].as_str().unwrap_or_default().to_string(), access(row["access"].as_str().unwrap_or_default())?))).collect::<Result<_>>().map(Some)
  }
}

// A member's access, as p2panda grants it to each of their devices.
fn access(access: &str) -> Result<AccessLevel> {
  match access {
    "pull" => Ok(AccessLevel::Pull),
    "read" => Ok(AccessLevel::Read),
    "write" => Ok(AccessLevel::Write),
    "manage" => Ok(AccessLevel::Manage),
    other => Err(bad_request(format!("'{other}' is not an access level"))),
  }
}

fn key(device: &str) -> Result<VerifyingKey> {
  device.parse::<VerifyingKey>().map_err(|error| internal(format!("{device} is not a device key: {error}")))
}

// Add devices to a space at their access, those that are not yet its members.
pub(crate) async fn add_members(space: &Space<LogRow>, devices: &[(VerifyingKey, AccessLevel)]) -> Result<()> {
  let members: Vec<String> = space.members().await.map_err(|error| internal(format!("Cannot read a space's members: {error}")))?.into_iter().map(|(member, _)| member.to_hex()).collect();
  for (device, access) in devices.iter().filter(|(device, _)| !members.contains(&device.to_hex())) {
    space.add(*device, *access).await.map_err(|error| internal(format!("Cannot add device {device}: {error}")))?;
  }
  Ok(())
}
