// Local macOS upgrade rehearsal. Both packages and the disposable signer stay in a private temp directory.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const { version } = JSON.parse(await readFile(join(root, 'src-tauri/tauri.conf.json'), 'utf8'))
const oldZip = resolve(process.argv[2] || join(root, 'src-tauri/target/builds/0.7.0-preview/Passmanager-0.7.0-macos-arm64.zip'))
const newApp = resolve(process.argv[3] || join(root, 'src-tauri/target/release/bundle/macos/Passmanager.app'))
assert.equal(process.platform, 'darwin', 'This rehearsal uses the macOS installer')
const dir = await mkdtemp(join(tmpdir(), 'passmanager-upgrade-'))
const key = join(dir, 'test.key')
const env = { ...process.env, COPYFILE_DISABLE: '1' }
for (const name of ['PASSMANAGER_UPDATER_PUBLIC_KEY', 'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD']) delete env[name]
function run(command, args) {
  return execFileSync(command, args, { cwd: root, env, stdio: ['ignore', 'pipe', 'inherit'], encoding: 'utf8' })
}
try {
  for (const stage of ['old', 'new']) await mkdir(join(dir, stage))
  run('ditto', ['-x', '-k', oldZip, join(dir, 'old')])
  run('ditto', [newApp, join(dir, 'new/Passmanager.app')])
  run('pnpm', ['exec', 'tauri', 'signer', 'generate', '--ci', '--write-keys', key])
  for (const [stage, expected] of [['old', '0.7.0'], ['new', version]]) {
    const bundle = join(dir, stage, 'Passmanager.app')
    const actual = run('plutil', ['-extract', 'CFBundleShortVersionString', 'raw', join(bundle, 'Contents/Info.plist')]).trim()
    assert.equal(actual, expected)
    run('codesign', ['--verify', '--deep', '--strict', bundle])
    const archive = join(dir, stage + '.tar.gz')
    run('tar', ['-czf', archive, '-C', join(dir, stage), 'Passmanager.app'])
    run('pnpm', ['exec', 'tauri', 'signer', 'sign', '--private-key-path', key, '--password', '', '--app-version', actual, archive])
  }
  await rm(key)
  execFileSync('cargo', ['test', '--locked', '--manifest-path', 'src-tauri/Cargo.toml', '--test', 'signed_upgrade', '--', '--ignored'], {
    cwd: root, stdio: 'inherit', env: { ...env, PASSMANAGER_TEST_UPGRADE: dir },
  })
} finally {
  await rm(dir, { recursive: true, force: true })
}
