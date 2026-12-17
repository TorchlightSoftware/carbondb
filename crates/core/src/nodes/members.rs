//! Who holds a channel, in p2panda: the devices each of its members' lists
//! names, at the member's access, but those revoked, and none whose access the
//! channel revoked (`crate::ops::access`). A channel records its members as identities
//! (`[channel]`), never their devices, which are each identity's list's to
//! say (`lists`). p2panda adds and removes devices one by one, and only a
//! member at `manage` does, so a device of a manager of the channel, whenever
//! it is online, follows each member's list, adds the devices it names that
//! the channel's space lacks, and removes those the channel revoked: as the
//! channel is followed, as its members change, as a member's list changes,
//! and as its access changes. Their key bundles come from the list too.
//! Adding a device already added, or removing one already gone, changes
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
  // Match a channel's space to its members, when the identity whose node
  // follows it manages the channel: add the devices their lists name that it
  // lacks, and remove those the channel revoked.
  pub(crate) fn converge_members(self: &Rc<Self>, space: &str) {
    let Some(followed) = self.followed(space) else { return };
    let planned = self.managed_members(space, &followed.identity).and_then(|members| Ok((members, self.access(self.channel(space)?.as_ref())?.revoked_devices())));
    let (members, revoked) = match planned {
      Ok((Some(members), revoked)) => (members, revoked),
      Ok((None, _)) => return,
      Err(error) => return eprintln!("[carbondb] {space}: {}", error.message),
    };
    members.keys().for_each(|identity| self.follow_list(&followed.identity, identity));
    let changing = |device: &String| *device == followed.device || followed.changing.borrow().contains(device);
    let listed = members.iter().flat_map(|(identity, access)| self.authors(identity).into_iter().filter(|(_, author)| author.acting()).map(move |(device, author)| Admitted { device, bundle: author.bundle, access: *access }));
    let admitted: Vec<Admitted> = listed.filter(|admitted| !revoked.contains(&admitted.device) && !changing(&admitted.device)).collect();
    let removed: Vec<String> = revoked.into_iter().filter(|device| !changing(device)).collect();
    if admitted.is_empty() && removed.is_empty() {
      return;
    }
    followed.changing.borrow_mut().extend(admitted.iter().map(|admitted| admitted.device.clone()).chain(removed.iter().cloned()));
    let (carbon, space, target) = (Rc::clone(self), space.to_string(), Arc::clone(&followed.space));
    self.with_node(&followed.identity.clone(), Box::new(move |node| {
      let devices: Vec<String> = admitted.iter().map(|admitted| admitted.device.clone()).chain(removed.iter().cloned()).collect();
      let added = async move {
        let node = node?;
        for admitted in &admitted {
          if let Some(member) = admitted.bundle.as_deref().and_then(|bundle| codes::member(bundle).ok()) {
            let _ = node.register_member(member).await;
          }
        }
        let keys = admitted.iter().map(|admitted| Ok((key(&admitted.device)?, admitted.access))).collect::<Result<Vec<_>>>()?;
        add_members(&target, &keys).await?;
        remove_members(&target, &removed.iter().map(|device| key(device)).collect::<Result<Vec<_>>>()?).await
      };
      let finished = Rc::clone(&carbon);
      on_network(&carbon, added, move |added: Result<()>| {
        if let Some(followed) = finished.followed(&space) {
          devices.iter().for_each(|device| {
            followed.changing.borrow_mut().remove(device);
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
  let members = members_of(space).await?;
  for (device, access) in devices.iter().filter(|(device, _)| !members.contains(&device.to_hex())) {
    space.add(*device, *access).await.map_err(|error| internal(format!("Cannot add device {device}: {error}")))?;
  }
  Ok(())
}

// Remove devices from a space, those that are still its members.
async fn remove_members(space: &Space<LogRow>, devices: &[VerifyingKey]) -> Result<()> {
  let members = members_of(space).await?;
  for device in devices.iter().filter(|device| members.contains(&device.to_hex())) {
    space.remove(*device).await.map_err(|error| internal(format!("Cannot remove device {device}: {error}")))?;
  }
  Ok(())
}

// The devices a space holds now.
pub(crate) async fn members_of(space: &Space<LogRow>) -> Result<Vec<String>> {
  Ok(space.members().await.map_err(|error| internal(format!("Cannot read a space's members: {error}")))?.into_iter().map(|(member, _)| member.to_hex()).collect())
}
