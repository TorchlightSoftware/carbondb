//! What a channel's services call: each service, by the name the channel
//! gives it, and the names it declares it calls in its service.toml. Through
//! `call` or `callsync`, a read or a write, a call can wait on the service it
//! calls, so a cycle among them could wait forever; the services a channel
//! names and what they call form a graph with no cycle. A name the channel
//! does not name, or the service's own, adds no edge.

use std::collections::{BTreeMap, BTreeSet};

// Each service a channel names, and the names it calls.
pub type Calls = BTreeMap<String, Vec<String>>;

// The cycle naming `name` with `calls` would close among the services already
// named, as the names along it from `name` back to `name`; none when it closes none.
pub fn cycle(named: &Calls, name: &str, calls: &[String]) -> Option<Vec<String>> {
  let mut graph = named.clone();
  graph.insert(name.to_string(), calls.to_vec());
  path(&graph, name, name, &mut BTreeSet::new()).map(|path| [vec![name.to_string()], path].concat())
}

// A path of calls from `from` to `to`, without passing a service twice.
fn path(graph: &Calls, from: &str, to: &str, passed: &mut BTreeSet<String>) -> Option<Vec<String>> {
  let callees = graph.get(from)?.iter().filter(|callee| *callee != from && graph.contains_key(*callee));
  for callee in callees {
    if callee == to {
      return Some(vec![to.to_string()]);
    }
    if passed.insert(callee.clone())
      && let Some(rest) = path(graph, callee, to, passed)
    {
      return Some([vec![callee.clone()], rest].concat());
    }
  }
  None
}

#[cfg(test)]
mod tests {
  use super::*;

  fn named(edges: &[(&str, &[&str])]) -> Calls {
    edges.iter().map(|(name, calls)| (name.to_string(), calls.iter().map(|call| call.to_string()).collect())).collect()
  }

  // A case: why, the service named, what it calls, and the cycle it closes.
  type Case = (&'static str, &'static str, Vec<String>, Option<&'static [&'static str]>);

  #[test]
  fn finds_the_cycle_a_new_service_would_close() {
    let channel = named(&[("books", &["roles", "ledger"]), ("ledger", &["identity", "audit"]), ("identity", &[]), ("roles", &[]), ("tasks", &["chat"])]);
    let calls = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let cases: [Case; 7] = [
      ("a service calling one that calls nothing", "chat", calls(&["roles"]), None),
      ("a service that calls nothing", "chat", calls(&[]), None),
      ("a service calling a name the channel does not name", "chat", calls(&["nowhere"]), None),
      ("a service calling itself, inside its own op", "chat", calls(&["chat"]), None),
      ("a service calling one that calls others", "report", calls(&["books"]), None),
      ("two services calling each other", "chat", calls(&["tasks"]), Some(&["chat", "tasks", "chat"])),
      ("a cycle through three, closed by a name one already called", "audit", calls(&["books"]), Some(&["audit", "books", "ledger", "audit"])),
    ];
    for (why, name, calls, expected) in cases {
      let expected = expected.map(|path| path.iter().map(|name| name.to_string()).collect::<Vec<_>>());
      assert_eq!(cycle(&channel, name, &calls), expected, "{why}");
    }
  }
}
