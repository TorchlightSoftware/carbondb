// What crosses the seam between Node and the core, and what the JavaScript
// service runtime (`carbondb/service`) adds inside a component: handles,
// refs, calls, watches and RunState as an app reaches them; a JavaScript
// handler's async calls, effects, clock, randomness, console and fetch; and
// D1-style migrations. How the core applies, refuses and rolls back ops is
// tested in the core's own tests (crates/core/src/tests).

import {describe, it, before, after, beforeEach} from 'node:test'
import assert from 'node:assert'
import {writeFileSync} from 'node:fs'
import {spawn} from 'node:child_process'
import {createServer} from 'node:http'
import {once} from 'node:events'
import {dirname, join} from 'node:path'
import {configure} from '../src/index.js'
import {testDirectory} from './directory.js'

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

// A test service's package: the component `pretest` built from its source
// under fixtures/, with its service.toml.
const component = (name) => new URL(`../fixtures/${name}/${name}.wasm`, import.meta.url)

function configFile(text = 'system = "data/system.db"\n[sync]\nmode = "none"\n') {
  const directory = testDirectory('carbondb-')
  const path = join(directory, 'carbondb.toml')
  writeFileSync(path, text)
  return path
}

async function start(path) {
  const carbon = await configure(path)
  await carbon.services.add('notes', component('notes'))
  return carbon
}

// A channel made in `parent`, as an app makes one: a call there, a ref to it,
// then each of its services named in it.
async function channelIn(parent, {name, services = []}) {
  const {kind, slug} = await parent.call('POST [@carbon]/channel', {name})
  const channel = parent.ref(`${kind}:${slug}`)
  for (const service of services) await channel.call('POST [@carbon]/services', {name: service})
  return channel
}

// The id of the service a channel names `[name]`.
const serviceOf = async (channel, name) => (await channel.call('GET [channel]/services')).find((service) => service.name === name).service

let config, carbon, alice, identity, personal
beforeEach(async () => {
  config = configFile()
  carbon = await start(config)
  alice = await carbon.call('POST [@carbon]/identity', {slug: 'alice', device: 'Pixel9', services: ['notes']})
  identity = carbon.ref('identity:alice')
  personal = identity.ref('personal:alice')
})

const texts = async (channel) => (await channel.call('GET [notes]/notes')).map((row) => row.text)

describe('refs', () => {
  it('reach the personal channel from the system handle, acting as the identity they pass through', () => {
    const reached = carbon.ref('identity:alice').ref('personal:alice')
    assert.deepStrictEqual([reached.channel, reached.identity], [personal.channel, alice])
  })

  it('refuse a name the core refuses, with its service error', () => {
    assert.throws(() => carbon.ref('identity:sally'), {status: 404})
    assert.throws(() => carbon.ref('personal:alice'), {status: 404, message: /identities only/})
    assert.throws(() => personal.ref('channel:nowhere'), {status: 404})
    assert.throws(() => personal.ref('nowhere'), {status: 400, message: /kind:slug/})
  })
})

describe('services', () => {
  it('hands a handler its binding in env, under the name its service.toml gives it', async () => {
    await carbon.services.add('stash', component('stash'))
    const stash = await channelIn(personal, {name: 'Stash', services: ['stash']})
    await stash.call('POST [stash]/items', {name: 'kept'})
    assert.deepStrictEqual(await stash.call('GET [stash]/items'), {bindings: ['store'], items: [{name: 'kept'}]})
  })

  it('refuses a package it cannot read', async () => {
    await assert.rejects(carbon.services.add('lost', component('lost')), {code: 'ENOENT'})
  })
})

describe('calls', () => {
  it('commits an async handler, with the author and device from the acting identity', async () => {
    const result = await personal.call('POST [notes]/notes', {text: 'hello'})
    assert.deepStrictEqual([result.author, result.device], [alice.id, alice.device])
    assert.deepStrictEqual(await texts(personal), ['hello', 'hello again'])
  })

  it('rolls back a rejected handler, and the caller gets its service error intact', async () => {
    await assert.rejects(personal.call('POST [notes]/notes', {text: 'nope', refuse: true}), (error) => {
      assert.deepStrictEqual([error.status, error.code, error.message], [409, 'CONFLICT', 'Refused after writing'])
      assert.match(error.details.id, /^[0-9a-f]{32}$/)
      return true
    })
    assert.deepStrictEqual(await texts(personal), [])
  })

  it('rolls back a failing statement and reports it as a 500', async () => {
    await assert.rejects(personal.call('POST [notes]/duplicates'), {status: 500, message: /UNIQUE constraint failed/})
    assert.deepStrictEqual(await texts(personal), [])
  })

  it('applies concurrent calls one at a time', async () => {
    await Promise.all(['a', 'b', 'c'].map((text) => personal.call('POST [notes]/notes', {text})))
    assert.deepStrictEqual(await texts(personal), ['a', 'a again', 'b', 'b again', 'c', 'c again'])
  })

  // How a handler's awaited calls cross: what nests and rolls back is the core's (crates/core/src/tests/transactions.rs).
  const nested = [
    {why: 'a call inside a handler sees its writes, across awaits', input: {text: 'outer'}, seen: ['outer'], committed: ['outer']},
    {why: 'a failing call the handler catches rolls back only its own writes', input: {text: 'outer', inner: {text: 'in', refuse: true}, catch: true}, seen: ['outer'], committed: ['outer']},
    {why: 'a failing call the handler does not catch rolls back the whole op', input: {text: 'outer', inner: {text: 'in', refuse: true}}, status: 409, committed: []}
  ]

  for (const {why, input, seen, status, committed} of nested) {
    it(why, async () => {
      const call = personal.call('POST [notes]/nested', input)
      if (status) await assert.rejects(call, {status})
      else assert.deepStrictEqual((await call).seen, seen)
      assert.deepStrictEqual(await texts(personal), committed)
    })
  }

  it('fails a handler that finishes before the calls it made, and commits none of them', async () => {
    await assert.rejects(personal.call('POST [notes]/unawaited'), {status: 500, message: /finished before the calls it made/})
    await sleep(20)
    assert.deepStrictEqual(await texts(personal), [])
  })

  it("shows a write the op's time and randomness drawn from the op, and a GET this device's clock", async () => {
    const before = Date.now()
    const written = await personal.call('POST [notes]/clock')
    assert.strictEqual(written.now, written.time, 'Date.now() is the op\'s time')
    assert.ok(written.time >= before && written.random >= 0 && written.random < 1)
    assert.notStrictEqual((await personal.call('POST [notes]/clock')).random, written.random, 'another op draws other randomness')
    assert.ok((await personal.call('GET [notes]/clock')).now >= before)
  })

  it('logs through the host, outside the op', async () => {
    assert.deepStrictEqual(await personal.call('POST [notes]/logged', {text: 'hi'}), {logged: true})
  })

  it('asks for an effect, which no device carries out', async () => {
    await assert.rejects(personal.call('POST [notes]/reach', {}), {status: 503})
  })
})

// The world outside, as the test plays it: an HTTP server that answers
// `/slow` after a pause, `/echo` with what it was sent, and any other path
// with its own name, and keeps what it was asked.
async function outside() {
  const asked = []
  const server = createServer(async (request, response) => {
    let body = ''
    for await (const chunk of request) body += chunk
    asked.push(`${request.method} ${request.url}`)
    if (request.url === '/slow') await sleep(100)
    const answer = request.url === '/echo' ? JSON.stringify({body, type: request.headers['content-type']}) : request.url === '/slow' ? 'slow' : request.url.slice(1)
    response.writeHead(200, {'content-type': request.url === '/echo' ? 'application/json' : 'text/plain'}).end(answer)
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const url = (path) => `http://127.0.0.1:${server.address().port}${path}`
  return {url, asked, close: () => server.close()}
}

// An address nothing listens on.
async function nowhere() {
  const world = await outside()
  const url = world.url('/gone')
  world.close()
  return url
}

// What `callsync` reads, and what `call` and `callsync` undo, is the core's
// (crates/core/src/tests/reads.rs, causes.rs).
describe('across services', () => {
  // A channel running [notes] and [roles], with Sarah the bookkeeper.
  let books
  beforeEach(async () => {
    await carbon.services.add('roles', component('roles'))
    books = await channelIn(personal, {name: 'Books', services: ['notes', 'roles']})
    await books.call('POST [roles]/grants', {person: 'sarah', role: 'bookkeeper'})
  })

  it('reads one row of another service through callsync', async () => {
    await books.call('POST [notes]/checked', {through: 'callsync', person: 'sarah'})
    await assert.rejects(books.call('POST [notes]/checked', {through: 'callsync', person: 'martha'}), {status: 409, details: {role: null}})
    assert.deepStrictEqual(await texts(books), ['checked sarah'])
  })
})

// `fetch` as the service runtime brings it to QuickJS: what the core records,
// replays and sends over TLS is the core's (crates/core/src/tests/fetch.rs).
describe('fetch', () => {
  let world, fetcher
  before(async () => {
    world = await outside()
  })
  after(() => world.close())
  beforeEach(async () => {
    world.asked.length = 0
    await carbon.services.add('fetcher', component('fetcher'))
    fetcher = await channelIn(personal, {name: 'Outside', services: ['fetcher']})
  })

  it('reaches the world outside from a write, sending its body and headers', async () => {
    const sent = {url: world.url('/echo'), method: 'POST', body: JSON.stringify({héllo: 'wörld'}), headers: {'content-type': 'application/json'}}
    const [answered] = await fetcher.call('POST [fetcher]/fetch', {requests: [sent]})
    assert.deepStrictEqual(answered, {status: 200, ok: true, type: 'application/json', text: JSON.stringify({body: sent.body, type: 'application/json'})})
    assert.deepStrictEqual(world.asked, ['POST /echo'])
  })

  it("keeps running the handler's own code while a request waits for its response", async () => {
    const finished = await fetcher.call('GET [fetcher]/race', {slow: world.url('/slow'), fast: world.url('/fast')})
    assert.deepStrictEqual(finished, ['fast', 'slow'])
  })

  it('rejects with a TypeError when the request fails, as fetch does', async () => {
    const [answered] = await fetcher.call('POST [fetcher]/fetch', {requests: [{url: await nowhere()}]})
    assert.match(answered.error, /^TypeError: fetch failed/)
  })
})

// A watch's answers as they cross to the app: when a watch runs again is the
// core's (crates/core/src/calls/watch.rs).
describe('watch', () => {
  // The results a watch delivers, and a way to wait for the next one.
  function watching(channel, key) {
    const results = []
    let next
    const stop = channel.watch(key, (value, error) => {
      results.push(error ? {error: error.status} : value)
      next?.()
    })
    const arrival = () => new Promise((resolve) => { next = resolve })
    return {results, stop, arrival}
  }

  it('runs the GET, then again after a commit that writes a table it read', async () => {
    const {results, arrival} = watching(personal, 'GET [notes]/notes')
    await arrival()
    personal.call('POST [notes]/notes', {text: 'hi'})
    await arrival()
    assert.deepStrictEqual(results, [[], [{text: 'hi'}, {text: 'hi again'}]])
  })

  it('stops when asked', async () => {
    const {results, stop, arrival} = watching(personal, 'GET [notes]/notes')
    await arrival()
    stop()
    await personal.call('POST [notes]/notes', {text: 'unseen'})
    await sleep(20)
    assert.deepStrictEqual(results, [[]])
  })

  it('has run again by the time a call whose commit touched it resolves', async () => {
    const {results, arrival} = watching(personal, 'GET [notes]/notes')
    await arrival()
    await personal.call('POST [notes]/notes', {text: 'seen'})
    assert.deepStrictEqual(results.at(-1), [{text: 'seen'}, {text: 'seen again'}])
  })

  it('has run again by the time a call resolves when watched and called at once', async () => {
    const {results} = watching(personal, 'GET [notes]/notes')
    await personal.call('POST [notes]/notes', {text: 'at once'})
    assert.deepStrictEqual(results.at(-1), await personal.call('GET [notes]/notes'))
    assert.deepStrictEqual(results.at(-1), [{text: 'at once'}, {text: 'at once again'}])
  })

  it('hands a failing GET its error', async () => {
    const {results, arrival} = watching(personal, 'GET [notes]/broken')
    await arrival()
    assert.deepStrictEqual(results, [{error: 500}])
  })
})

// RunState as an app reads, watches and resumes it, by the name the channel
// gives a service: when a service stops and resumes is the core's
// (crates/core/src/tests/run_states.rs).
describe('run state', () => {
  // Hold a service's file from another process, as a second copy of the app
  // would; resolves with a function that lets go of it.
  async function holdLock(service) {
    const path = join(dirname(config), 'data', alice.id, `${service}.db`)
    const holding = `const db = new (require('node:sqlite').DatabaseSync)(${JSON.stringify(path)}); db.exec('BEGIN IMMEDIATE'); console.log('held'); process.stdin.on('end', () => db.exec('ROLLBACK')); process.stdin.resume()`
    const holder = spawn(process.execPath, ['--no-warnings', '-e', holding], {stdio: ['pipe', 'pipe', 'inherit']})
    await once(holder.stdout, 'data')
    return async () => {
      holder.stdin.end()
      await once(holder, 'exit')
    }
  }

  it('stops a service on a system failure, failing its calls and watches with a 503, until it is resumed', async () => {
    const states = []
    personal.watchRunState('notes', (state) => states.push(state.state))
    const results = []
    let next
    personal.watch('GET [notes]/notes', (value, error) => {
      results.push(error ? {error: error.code} : value)
      next?.()
    })
    const arrival = () => new Promise((resolve) => { next = resolve })
    await arrival()
    assert.deepStrictEqual([personal.runState('notes'), personal.runState()], [{state: 'idle'}, {state: 'idle'}])
    assert.throws(() => personal.runState('chat'), {status: 404})

    const release = await holdLock(await serviceOf(personal, 'notes'))
    const stopped = arrival()
    await assert.rejects(personal.call('POST [notes]/notes', {text: 'lost'}), {status: 503, code: 'SERVICE_STOPPED'})
    await stopped
    assert.deepStrictEqual(results.at(-1), {error: 'SERVICE_STOPPED'})
    const {state, error} = personal.runState('notes')
    assert.deepStrictEqual([state, error.code], ['stopped', 'SYSTEM_FAILURE'])
    await assert.rejects(personal.call('GET [notes]/notes'), {status: 503})

    await release()
    const resumed = arrival()
    personal.resume('notes')
    await resumed
    assert.deepStrictEqual(results.at(-1), [])
    await personal.call('POST [notes]/notes', {text: 'kept'})
    assert.deepStrictEqual(await texts(personal), ['kept', 'kept again'])
    assert.deepStrictEqual(states, ['stopped', 'idle', 'applying', 'idle'])
  })
})

describe('migrations', () => {
  it("set up a service's schema from its setup, applying only the migrations not applied yet", async () => {
    await personal.call('POST [notes]/tags', {name: 'red'})
    const restarted = await configure(config)
    await restarted.services.add('notes', component('grown'))
    assert.deepStrictEqual(await restarted.ref('identity:alice').ref('personal:alice').call('GET [notes]/tags'), [{name: 'red', color: 'none'}])
  })
})
