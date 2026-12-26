import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { copyFile, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'

const releaseUrl = 'https://github.com/aistastudio/passmanager/releases'
const { version, productName } = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
const isTagBuild = process.env.GITHUB_EVENT_NAME === 'push'
const publicKey = process.env.PASSMANAGER_UPDATER_PUBLIC_KEY?.trim() ?? ''

const macInstaller = `${productName}_${version}_aarch64.dmg`
const macArchive = `${productName}.app.tar.gz`
const windowsInstaller = `${productName}_${version}_x64-setup.exe`

function assertReleaseTag() {
  const stableVersion = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/
  if (!stableVersion.test(version) || process.env.GITHUB_REF_NAME !== `v${version}`) {
    throw new Error(`The release tag must match the stable desktop version (v${version}).`)
  }
  if (!publicKey) {
    throw new Error('Set the PASSMANAGER_UPDATER_PUBLIC_KEY Actions variable for tagged releases.')
  }
}

async function configure(path) {
  const config = { bundle: { createUpdaterArtifacts: isTagBuild } }
  if (isTagBuild) {
    assertReleaseTag()
    config.plugins = {
      updater: {
        pubkey: publicKey,
        endpoints: [`${releaseUrl}/latest/download/latest.json`],
        requireSignedVersion: true,
      },
    }
  }
  await writeFile(path, JSON.stringify(config))
}

async function writeChecksums(directory, filenames) {
  const lines = []
  for (const filename of [...filenames].sort()) {
    const hash = createHash('sha256')
    for await (const chunk of createReadStream(join(directory, filename))) {
      hash.update(chunk)
    }
    lines.push(`${hash.digest('hex')}  ${filename}\n`)
  }
  await writeFile(join(directory, 'SHA256SUMS'), lines.join(''))
}

async function collect(target, bundleDir, assetDir) {
  const paths = {
    'aarch64-apple-darwin': [join('dmg', macInstaller)],
    'x86_64-pc-windows-msvc': [join('nsis', windowsInstaller)],
  }
  if (isTagBuild) {
    paths['aarch64-apple-darwin'].push(join('macos', macArchive), join('macos', `${macArchive}.sig`))
    paths['x86_64-pc-windows-msvc'].push(join('nsis', `${windowsInstaller}.sig`))
  }
  if (!Object.hasOwn(paths, target)) {
    throw new Error(`Unsupported desktop target ${target}.`)
  }

  await mkdir(assetDir, { recursive: true })
  for (const relativePath of paths[target]) {
    await copyFile(join(bundleDir, relativePath), join(assetDir, basename(relativePath)))
  }
  if (!isTagBuild) {
    await writeChecksums(assetDir, paths[target].map(relativePath => basename(relativePath)))
  }
}

async function manifest(assetDir) {
  assertReleaseTag()
  const updaterFiles = { 'darwin-aarch64': macArchive, 'windows-x86_64': windowsInstaller }
  const expectedFiles = [macInstaller, macArchive, `${macArchive}.sig`, windowsInstaller, `${windowsInstaller}.sig`]
  const assetFiles = await readdir(assetDir)
  if (assetFiles.length !== expectedFiles.length || expectedFiles.some(filename => !assetFiles.includes(filename))) {
    throw new Error('Expected both native installers and both signed updater assets.')
  }

  const verifyDir = await mkdtemp(join(tmpdir(), 'passmanager-updater-'))
  const platforms = {}
  try {
    const keyPath = join(verifyDir, 'updater.pub')
    const signaturePath = join(verifyDir, 'updater.minisig')
    await writeFile(keyPath, Buffer.from(publicKey, 'base64'))
    for (const [platform, filename] of Object.entries(updaterFiles)) {
      const signature = (await readFile(join(assetDir, `${filename}.sig`), 'utf8')).trim()
      const decodedSignature = Buffer.from(signature, 'base64')
      if (decodedSignature.toString('base64') !== signature) {
        throw new Error(`Malformed updater signature for ${filename}.`)
      }

      // Tauri wraps the standard Minisign key and detached signature in base64.
      await writeFile(signaturePath, decodedSignature)
      execFileSync('minisign', ['-V', '-q', '-m', join(assetDir, filename), '-p', keyPath, '-x', signaturePath])
      const trustedComment = decodedSignature.toString('utf8').split(/\r?\n/)[2]
      if (!trustedComment?.startsWith('trusted comment: ') || !trustedComment.endsWith(`\tversion:${version}`)) {
        throw new Error(`Updater signature for ${filename} must bind desktop version ${version}.`)
      }
      platforms[platform] = { url: `${releaseUrl}/download/v${version}/${encodeURIComponent(filename)}`, signature }
    }
  } finally {
    await rm(verifyDir, { recursive: true, force: true })
  }

  await writeFile(join(assetDir, 'latest.json'), JSON.stringify({ version, platforms }, null, 2) + '\n')
  await writeChecksums(assetDir, [...expectedFiles, 'latest.json'])
}

const [command, ...args] = process.argv.slice(2)
try {
  switch (command) {
    case 'configure':
      await configure(...args)
      break
    case 'collect':
      await collect(...args)
      break
    case 'manifest':
      await manifest(...args)
      break
    default:
      throw new Error('Expected configure, collect or manifest.')
  }
} catch (error) {
  console.error(error.message)
  process.exitCode = 1
}
