#!/usr/bin/env node
// Lines-of-code report for the repository, printed as Markdown: the size of each area
// (product crates, spikes, JS packages, docs), how much of crates/core is tests, and the
// size of every core module, spike, service and package. Counts come from cloc over the
// files git tracks; "code" leaves out blank and comment lines.
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

process.chdir(join(dirname(fileURLToPath(import.meta.url)), '..'))

// Generated files that would swamp the counts.
const generated = new Set(['Cargo.lock', 'package-lock.json'])

// The areas of the summary table, each a list of paths (directories or files).
const areas = [
  { label: '`crates/` (the product)', paths: ['crates'] },
  { label: '`spikes/`', paths: ['spikes'] },
  { label: '`packages/` (JS/Node side)', paths: ['packages'] },
  { label: 'Docs (`docs`, `stories`, `perspectives`, README)', paths: ['docs', 'stories', 'perspectives', 'README.md'] },
]

const core = 'crates/core'
// Parts of crates/core/src that are test code rather than modules of the core.
const coreTestDirs = ['tests', 'testing']

const trackedFiles = () =>
  execFileSync('git', ['ls-files', '-z'], { encoding: 'utf8' })
    .split('\0')
    .filter(path => path && !generated.has(path.split('/').at(-1)))

// One row per file cloc can classify: { path, code, comment }. Files it can't
// (the vendored .wit, built .wasm, licenses) are absent.
const countFiles = paths => {
  const json = execFileSync('cloc', ['--by-file', '--json', '--quiet', '--skip-uniqueness', '--list-file=-'], {
    input: paths.join('\n'),
    encoding: 'utf8',
    maxBuffer: 64 << 20,
  })
  const { header, SUM, ...byFile } = JSON.parse(json)
  return Object.entries(byFile).map(([path, { code, comment }]) => ({ path, code, comment }))
}

const isUnder = (path, dir) => path === dir || path.startsWith(`${dir}/`)
const under = (rows, ...paths) => rows.filter(row => paths.some(p => isUnder(row.path, p)))

const total = rows =>
  rows.reduce((t, r) => ({ code: t.code + r.code, comment: t.comment + r.comment, files: t.files + 1 }), {
    code: 0,
    comment: 0,
    files: 0,
  })

// The rows under dir grouped by the next path segment: a child directory or a file.
const byChild = (rows, dir) =>
  Map.groupBy(under(rows, dir), row => row.path.slice(dir.length + 1).split('/')[0])

const isDirChild = (rows, dir, child) => rows.some(r => r.path.startsWith(`${dir}/${child}/`))

const largestFirst = groups => [...groups].sort(([, a], [, b]) => total(b).code - total(a).code)

// Lines from a Rust file's first #[cfg(test)] to its end, blanks left out: an estimate of
// its inline test module, which by convention closes the file.
const inlineTestLines = text => {
  const start = text.indexOf('#[cfg(test)]')
  return start < 0 ? 0 : text.slice(start).split('\n').filter(line => line.trim()).length
}

const testCount = text => (text.match(/#\[(tokio::)?test\b/g) ?? []).length

const n = x => x.toLocaleString('en-US')

const table = (headers, body) =>
  [headers, headers.map((_, i) => (i ? '---:' : '---')), ...body].map(cells => `| ${cells.join(' | ')} |`).join('\n')

const sizeList = groups => groups.map(([name, rows]) => `\`${name}\` ${n(total(rows).code)}`).join(', ')

const summarySection = rows =>
  table(
    ['Area', 'Code lines'],
    [...areas.map(({ label, paths }) => [label, n(total(under(rows, ...paths)).code)]), ['**Total**', `**${n(total(rows).code)}**`]],
  ) +
  '\n\nBlank and comment lines are left out. Lock files are skipped, and so are files cloc cannot classify (the vendored `.wit` files, the built `.wasm` binaries).'

const spikesSection = rows => {
  const spikes = largestFirst(byChild(rows, 'spikes'))
  const [[largest, largestRows], ...rest] = spikes
  const coreCode = total(under(rows, core)).code
  const comparison = total(largestRows).code > coreCode ? `, more than all of \`${core}\` (${n(coreCode)})` : ''
  return [
    `## Spikes: ${n(total(under(rows, 'spikes')).code)} lines, ${n(total(largestRows).code)} of them in \`${largest}\``,
    `\`${largest}\` has ${n(total(largestRows).files)} files${comparison}. The other ${rest.length} spikes: ${sizeList(rest)}.`,
  ].join('\n\n')
}

// Test code in crates/core: the test directories, plus the inline test modules and
// test functions found in the rest of src.
const coreTests = rows => {
  const src = `${core}/src`
  const testDirs = coreTestDirs.map(dir => [dir, total(under(rows, `${src}/${dir}`)).code])
  const moduleFiles = under(rows, src)
    .filter(r => r.path.endsWith('.rs') && !coreTestDirs.some(dir => isUnder(r.path, `${src}/${dir}`)))
    .map(r => readFileSync(r.path, 'utf8'))
  const inline = moduleFiles.reduce((sum, text) => sum + inlineTestLines(text), 0)
  const inlineTests = moduleFiles.reduce((sum, text) => sum + testCount(text), 0)
  const inlineFiles = moduleFiles.filter(text => text.includes('#[cfg(test)]')).length
  const dirTests = under(rows, ...coreTestDirs.map(dir => `${src}/${dir}`))
    .filter(r => r.path.endsWith('.rs'))
    .reduce((sum, r) => sum + testCount(readFileSync(r.path, 'utf8')), 0)
  const lines = testDirs.reduce((sum, [, code]) => sum + code, 0) + inline
  return { testDirs, inline, inlineTests, inlineFiles, dirTests, lines }
}

// Size of each module of crates/core/src (top-level .rs files lumped together), with
// the test directories left out, plus the migrations.
const coreModules = rows => {
  const src = `${core}/src`
  const groups = [...byChild(rows, src)].filter(([child]) => !coreTestDirs.includes(child))
  const dirs = largestFirst(groups.filter(([child]) => isDirChild(rows, src, child)))
  const files = groups.filter(([child]) => !isDirChild(rows, src, child))
  return [
    ...dirs.map(([child, r]) => [`\`${child}\``, n(total(r).code)]),
    [`Top-level files (${files.map(([f]) => `\`${f.replace(/\.rs$/, '')}\``).join(', ')})`, n(total(files.flatMap(([, r]) => r)).code)],
    ['`migrations` (SQL)', n(total(under(rows, `${core}/migrations`)).code)],
  ]
}

const coreSection = rows => {
  const coreCode = total(under(rows, core)).code
  const tests = coreTests(rows)
  const dirs = tests.testDirs.map(([dir, code]) => `${n(code)} in \`src/${dir}\``).join(' and ')
  return [
    `## \`${core}\`: ${n(coreCode)} lines, about ${n(coreCode - tests.lines)} of them production code`,
    `Tests take about ${n(tests.lines)}: ${dirs} (${tests.dirTests} tests between them), and about ${n(tests.inline)} in inline \`#[cfg(test)]\` modules (${tests.inlineTests} tests across ${tests.inlineFiles} files). The inline figure counts from each file's \`#[cfg(test)]\` marker to its end.`,
    table(['Module', 'Code lines'], coreModules(rows)),
  ].join('\n\n')
}

// Every crate but the core and every package, split into its child directories when it
// has more than one with code (services, src/test/fixtures).
const othersSection = rows => {
  const units = ['crates', 'packages'].flatMap(top =>
    [...byChild(rows, top)].filter(([child]) => `${top}/${child}` !== core).map(([child]) => `${top}/${child}`),
  )
  const line = dir => {
    const childDirs = largestFirst([...byChild(rows, dir)].filter(([child]) => isDirChild(rows, dir, child)))
    const size = n(total(under(rows, dir)).code)
    return childDirs.length > 1 ? `- \`${dir}\` (${size} total): ${sizeList(childDirs)}.` : `- \`${dir}\`: ${size}.`
  }
  return ['## The rest of `crates/` and `packages/`', units.map(line).join('\n')].join('\n\n')
}

const densitySection = rows => {
  const { code, comment } = total(under(rows, `${core}/src`))
  return `Comment density: \`${core}/src\` has ${n(comment)} comment lines next to its ${n(code)} code lines.`
}

const report = rows =>
  [summarySection, spikesSection, coreSection, othersSection, densitySection].map(section => section(rows)).join('\n\n')

console.log(report(countFiles(trackedFiles())))
