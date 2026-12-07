// A fresh directory for a test's data, under the repository's target/test-data:
// on disk, not in the system's temporary directory, which is memory on some
// hosts. Every directory made is removed when the test file's process exits:
// a node:test `after` hook at the top level would end the run early.
// The [chat] tests use it too.

import {mkdirSync, mkdtempSync, rmSync} from 'node:fs'
import {join} from 'node:path'
import {fileURLToPath} from 'node:url'

const root = fileURLToPath(new URL('../../../target/test-data/', import.meta.url))
const made = []

process.once('exit', () => made.forEach((directory) => rmSync(directory, {recursive: true, force: true})))

export function testDirectory(prefix) {
  mkdirSync(root, {recursive: true})
  const directory = mkdtempSync(join(root, prefix))
  made.push(directory)
  return directory
}
