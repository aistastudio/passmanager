import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const script = fileURLToPath(new URL('./preview-release.mjs', import.meta.url))
const { version, productName } = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
const macInstaller = `${productName}_${version}_aarch64.dmg`
const windowsInstaller = `${productName}_${version}_x64-setup.exe`
const extension = `passmanager-extension-${version}.zip`
const linuxX64 = `passmanager-server-${version}-x86_64-unknown-linux-gnu.tar.gz`
const files = {
  'passmanager-aarch64-apple-darwin': [macInstaller],
  'passmanager-x86_64-pc-windows-msvc': [windowsInstaller],
  'preview-addons': [extension, `passmanager-server-${version}-compose.tar.gz`],
  'preview-server-aarch64-apple-darwin': [`passmanager-server-${version}-aarch64-apple-darwin.tar.gz`],
  'preview-server-aarch64-unknown-linux-gnu': [`passmanager-server-${version}-aarch64-unknown-linux-gnu.tar.gz`],
  'preview-server-x86_64-unknown-linux-gnu': [linuxX64],
}

function release(...args) {
  return execFileSync(process.execPath, [script, ...args], { encoding: 'utf8', stdio: 'pipe' })
}

function checksum(filename) {
  return `${createHash('sha256').update(filename).digest('hex')}  ${filename}\n`
}

async function fixture(context) {
  const directory = await mkdtemp(join(tmpdir(), 'passmanager-preview-test-'))
  context.after(() => rm(directory, { recursive: true, force: true }))
  const artifacts = join(directory, 'artifacts')
  for (const [artifact, filenames] of Object.entries(files)) {
    const location = join(artifacts, artifact)
    await mkdir(location, { recursive: true })
    for (const filename of filenames) {
      await writeFile(join(location, filename), filename)
    }
    if (artifact.startsWith('passmanager-')) {
      await writeFile(join(location, 'SHA256SUMS'), filenames.map(checksum).join(''))
    }
  }
  return { artifacts, assets: join(directory, 'assets') }
}

test('creates a prerelease tag only for a valid positive preview number', () => {
  assert.equal(release('tag', '1').trim(), `v${version}-preview.1`)
  assert.equal(release('tag', '12').trim(), `v${version}-preview.12`)
  for (const number of ['', '0', '01', '-1', '1.2', '1\nv99.0.0']) {
    assert.throws(() => release('tag', number), /preview number must be a positive integer/)
  }
})

test('assembles all seven files with a single checksum list and verifies downloads', async context => {
  const { artifacts, assets } = await fixture(context)
  release('assemble', artifacts, assets)
  const filenames = Object.values(files).flat().sort()
  assert.deepEqual((await readdir(assets)).sort(), [...filenames, 'SHA256SUMS'].sort())
  assert.equal(await readFile(join(assets, 'SHA256SUMS'), 'utf8'), filenames.map(checksum).join(''))
  release('verify', assets)

  await writeFile(join(assets, extension), 'tampered')
  assert.throws(() => release('verify', assets), /SHA256SUMS does not match/)
  await writeFile(join(assets, extension), extension)
  await writeFile(join(assets, 'latest.json'), '{}')
  assert.throws(() => release('verify', assets), /Expected exactly these files/)
})

test('rejects incomplete or altered release inputs before producing a bundle', async context => {
  const { artifacts, assets } = await fixture(context)
  const server = join(artifacts, 'preview-server-x86_64-unknown-linux-gnu', linuxX64)
  await rm(server)
  assert.throws(() => release('assemble', artifacts, assets), /Expected exactly these files/)

  await writeFile(server, '')
  assert.throws(() => release('assemble', artifacts, assets), /Empty release asset/)
  await writeFile(server, linuxX64)

  await writeFile(join(artifacts, 'passmanager-aarch64-apple-darwin', macInstaller), 'tampered')
  assert.throws(() => release('assemble', artifacts, assets), /SHA256SUMS does not match/)
})
