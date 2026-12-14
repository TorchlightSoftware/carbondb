//! What a call fails with, shared with every service through ServiceBindings.

pub use carbondb_service_bindings::error::*;

use rusqlite::ErrorCode;

// A failing SQLite statement is unexpected, so it surfaces as a 500 with
// SQLite's message, unless the authorizer refused it: then a service reached
// outside its own tables. A system failure is a 503: the space's file or disk
// failed, not the call.
pub(crate) fn sqlite(error: rusqlite::Error) -> ServiceError {
  let message = error.to_string();
  if is_system_failure(&error) {
    return system_failure(message);
  }
  if message.contains("not authorized") || message.contains("prohibited") {
    return forbidden(format!("A service reaches only its own tables, and SQLite refused this: {message}"));
  }
  internal(message)
}

// Whether SQLite failed in itself, whatever the statement: I/O, a full disk, a
// file busy or locked by another process, corruption, or memory. A space that
// meets one stops until it is fixed by hand and resumed.
pub(crate) fn is_system_failure(error: &rusqlite::Error) -> bool {
  matches!(
    error.sqlite_error_code(),
    Some(
      ErrorCode::SystemIoFailure
        | ErrorCode::DiskFull
        | ErrorCode::DatabaseBusy
        | ErrorCode::DatabaseLocked
        | ErrorCode::DatabaseCorrupt
        | ErrorCode::NotADatabase
        | ErrorCode::CannotOpen
        | ErrorCode::OutOfMemory
        | ErrorCode::FileLockingProtocolFailed
        | ErrorCode::NoLargeFileSupport
    )
  )
}

pub(crate) fn system_failure(message: impl Into<String>) -> ServiceError {
  ServiceError::new(503, "SYSTEM_FAILURE", message)
}

// What a call to a stopped service fails with: a 503 carrying the failure
// that stopped it, the service named as calls name it.
pub(crate) fn stopped(service: &str, failure: &ServiceError) -> ServiceError {
  ServiceError::new(503, "SERVICE_STOPPED", format!("{service} stopped, and applies nothing until it is resumed: {}", failure.message))
    .with_details(serde_json::json!({"failure": failure}))
}

// The codes only the core gives: an op denied because the channel took its
// device's access away before it, an op a horizon refuses because it was
// written past the channel's window (`crate::ops::horizons`), and a message
// that failed the check every received op passes. The core acts on them and
// an app trusts them as the core's, so no service may fail with one.
pub const DENIED: &str = "DENIED";
pub const BEHIND_HORIZON: &str = "BEHIND_HORIZON";
pub const PROTOCOL_ERROR: &str = "PROTOCOL_ERROR";
pub const RESERVED: [&str; 3] = [DENIED, BEHIND_HORIZON, PROTOCOL_ERROR];

// A service's failure as the core takes it: one with a code only the core
// gives becomes an internal error saying so.
pub(crate) fn from_service(error: ServiceError) -> ServiceError {
  match RESERVED.contains(&error.code.as_str()) {
    true => internal(format!("A service failed with {}, a code only the core gives: {}", error.code, error.message)),
    false => error,
  }
}

// What a call fails with when its handler has not settled it within its service's timeout.
pub(crate) fn timed_out(key: &str, timeout: std::time::Duration) -> ServiceError {
  ServiceError::new(504, "TIMED_OUT", format!("{key} did not settle within {}ms", timeout.as_millis()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use rusqlite::ffi;

  fn failing(code: i32) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
  }

  #[test]
  fn takes_a_service_failure_as_it_is_unless_its_code_is_the_cores() {
    let cases = [(conflict("taken"), 409, "CONFLICT"), (ServiceError::new(403, DENIED, "posing"), 500, "INTERNAL_ERROR"), (ServiceError::new(400, PROTOCOL_ERROR, "posing"), 500, "INTERNAL_ERROR")];
    for (error, status, code) in cases {
      let taken = from_service(error.clone());
      assert_eq!((taken.status, taken.code.as_str()), (status, code), "{}", error.code);
    }
  }

  #[test]
  fn classifies_sqlite_failing_in_itself_as_a_system_failure() {
    let cases = [
      (ffi::SQLITE_IOERR, 503),
      (ffi::SQLITE_FULL, 503),
      (ffi::SQLITE_BUSY, 503),
      (ffi::SQLITE_LOCKED, 503),
      (ffi::SQLITE_CORRUPT, 503),
      (ffi::SQLITE_NOTADB, 503),
      (ffi::SQLITE_CONSTRAINT, 500),
      (ffi::SQLITE_READONLY, 500),
      (ffi::SQLITE_ERROR, 500),
    ];
    for (code, status) in cases {
      assert_eq!(sqlite(failing(code)).status, status, "{code}");
    }
  }
}
