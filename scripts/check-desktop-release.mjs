import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const script = fileURLToPath(new URL('./desktop-release.mjs', import.meta.url))
const { version, productName } = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
const macInstaller = `${productName}_${version}_aarch64.dmg`
const macArchive = `${productName}.app.tar.gz`
const windowsInstaller = `${productName}_${version}_x64-setup.exe`
const tagged = { GITHUB_EVENT_NAME: 'push', GITHUB_REF_NAME: `v${version}` }

function release(args, env = {}) {
  execFileSync(process.execPath, [script, ...args], {
    env: { ...process.env, GITHUB_EVENT_NAME: 'workflow_dispatch', PASSMANAGER_UPDATER_PUBLIC_KEY: '', ...env },
    stdio: 'pipe',
  })
}

test('preview stages only the installer and checksums, and tagged builds require matching version and public key', async context => {
  const directory = await mkdtemp(join(tmpdir(), 'passmanager-release-test-'))
  context.after(() => rm(directory, { recursive: true, force: true }))
  const config = join(directory, 'release.json')
  const assets = join(directory, 'assets')
  const bundleDir = join(directory, 'bundle')
  await mkdir(join(bundleDir, 'nsis'), { recursive: true })
  await writeFile(join(bundleDir, 'nsis', windowsInstaller), 'test installer')
  await writeFile(join(bundleDir, 'nsis', `${windowsInstaller}.sig`), 'leftover signature')

  release(['configure', config], { PASSMANAGER_UPDATER_PUBLIC_KEY: 'public key' })
  assert.deepEqual(JSON.parse(await readFile(config, 'utf8')), { bundle: { createUpdaterArtifacts: false } })
  release(['collect', 'x86_64-pc-windows-msvc', bundleDir, assets])
  assert.deepEqual((await readdir(assets)).sort(), [windowsInstaller, 'SHA256SUMS'].sort())
  const expectedHash = createHash('sha256').update('test installer').digest('hex')
  assert.equal(await readFile(join(assets, 'SHA256SUMS'), 'utf8'), `${expectedHash}  ${windowsInstaller}\n`)

  assert.throws(() => release(['configure', config], { ...tagged, GITHUB_REF_NAME: 'v0.0.0-preview' }), /release tag must match/)
  assert.throws(() => release(['configure', config], tagged), /PASSMANAGER_UPDATER_PUBLIC_KEY/)
  release(['configure', config], { ...tagged, PASSMANAGER_UPDATER_PUBLIC_KEY: 'public key' })
  const taggedConfig = JSON.parse(await readFile(config, 'utf8'))
  assert.equal(taggedConfig.bundle.createUpdaterArtifacts, true)
  assert.equal(taggedConfig.plugins.updater.requireSignedVersion, true)
  assert.equal(taggedConfig.plugins.updater.pubkey, 'public key')
})

test('manifest requires both signed assets and rejects tampering or a mismatched signed version', async context => {
  try {
    execFileSync('minisign', ['-v'], { stdio: 'pipe' })
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
    context.skip('Minisign is required for the release signature integration test')
    return
  }
  const directory = await mkdtemp(join(tmpdir(), 'passmanager-release-test-'))
  context.after(() => rm(directory, { recursive: true, force: true }))
  const assets = join(directory, 'assets')
  await mkdir(assets)
  const key = join(directory, 'test.key')
  const tauri = (args) => execFileSync('pnpm', ['exec', 'tauri', ...args], { stdio: 'pipe' })
  tauri(['signer', 'generate', '--ci', '--write-keys', key])
  const env = { ...tagged, PASSMANAGER_UPDATER_PUBLIC_KEY: await readFile(key + '.pub', 'utf8') }
  const sign = (filename, signedVersion) => tauri([
    'signer', 'sign', '--private-key-path', key, '--password', '', '--app-version', signedVersion, join(assets, filename),
  ])
  for (const filename of [macInstaller, macArchive, windowsInstaller]) {
    await writeFile(join(assets, filename), filename)
  }
  sign(macArchive, version)
  assert.throws(() => release(['manifest', assets], env), /Expected both native installers/)
  sign(windowsInstaller, '0.0.0-test')
  assert.throws(() => release(['manifest', assets], env), /must bind desktop version/)
  sign(windowsInstaller, version)
  await writeFile(join(assets, macArchive), 'tampered')
  assert.throws(() => release(['manifest', assets], env), /minisign/)
  await writeFile(join(assets, macArchive), macArchive)

  release(['manifest', assets], env)
  const manifest = JSON.parse(await readFile(join(assets, 'latest.json'), 'utf8'))
  assert.equal(manifest.version, version)
  assert.deepEqual(Object.keys(manifest.platforms), ['darwin-aarch64', 'windows-x86_64'])
  const releaseUrl = `https://github.com/aistastudio/passmanager/releases/download/v${version}`
  assert.equal(manifest.platforms['darwin-aarch64'].url, `${releaseUrl}/${macArchive}`)
  assert.equal(manifest.platforms['windows-x86_64'].url, `${releaseUrl}/${windowsInstaller}`)
  assert.equal(manifest.platforms['windows-x86_64'].signature, (await readFile(join(assets, `${windowsInstaller}.sig`), 'utf8')).trim())
  const checksums = await readFile(join(assets, 'SHA256SUMS'), 'utf8')
  assert.equal(checksums.trimEnd().split('\n').length, 6)
})
