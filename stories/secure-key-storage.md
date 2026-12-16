# A device's keys should be kept in its platform's secure storage

Status: draft

## Idea

Each identity's device key pair is generated as p2panda credentials and kept in the system database (`crate::keys`, [docs/sync.md](../docs/sync.md)), as development and tests need. A device's keys should instead live where its platform guards secrets: the iOS and macOS Keychain, the Android Keystore, the Windows Credential Manager or DPAPI, the Secret Service on Linux, and in the browser a non-extractable WebCrypto key. Whoever copies the database files then holds no keys.

- The system database keeps a reference to each key, never the key itself.
- Signing and decrypting go through the platform where it can do them itself, so the private key never enters the process; where it can only store bytes, the key is read into memory for the node's lifetime and nowhere else.
- Development and tests keep keys in the database, by a setting in `carbondb.toml`, never by default.

## To decide

- Which operations each platform can do inside its secure storage: Ed25519 signing is not offered everywhere, and p2panda's node expects credentials in memory.
- Whether a key may leave the device for backup, or the [paper key](paper-key.md) is the only way back when every device is lost.
- What happens when the platform loses a key, such as a phone restored without its Keychain: the device is revoked and paired again.
- How the [security review](security-review.md) checks each platform's storage.
