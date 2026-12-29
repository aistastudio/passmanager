import { execFileSync } from 'node:child_process'
import { copyFile, mkdir, readFile, readdir, stat, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { checksumContents } from './release-checksums.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const { version, productName } = JSON.parse(await readFile(join(root, 'src-tauri/tauri.conf.json'), 'utf8'))
const checksumFile = 'SHA256SUMS'
const extension = `passmanager-extension-${version}.zip`
const compose = `passmanager-server-${version}-compose.tar.gz`
const servers = ['aarch64-apple-darwin', 'aarch64-unknown-linux-gnu', 'x86_64-unknown-linux-gnu']
const serverFilename = target => `passmanager-server-${version}-${target}.tar.gz`
const installers = {
  'passmanager-aarch64-apple-darwin': [`${productName}_${version}_aarch64.dmg`],
  'passmanager-x86_64-pc-windows-msvc': [`${productName}_${version}_x64-setup.exe`],
}
const packages = {
  'preview-addons': [extension, compose],
  ...Object.fromEntries(servers.map(target => [`preview-server-${target}`, [serverFilename(target)]])),
}
const releaseFiles = [...Object.values(installers).flat(), ...Object.values(packages).flat()]

function assertVersion() {
  if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version)) {
    throw new Error(`The preview needs a numeric desktop version. Found ${version}.`)
  }
}

function tag(number) {
  assertVersion()
  if (!/^[1-9]\d*$/.test(number ?? '')) {
    throw new Error('The preview number must be a positive integer.')
  }
  console.log(`v${version}-preview.${number}`)
}

function archive(...args) {
  execFileSync('git', ['archive', ...args], { cwd: root, stdio: 'inherit' })
}

async function packageAddons(directory) {
  assertVersion()
  for (const filename of ['package.json', 'extension/manifest.json', 'src-tauri/tauri.conf.json']) {
    const committed = execFileSync('git', ['show', `HEAD:${filename}`], { cwd: root, encoding: 'utf8' })
    if (JSON.parse(committed).version !== version) {
      throw new Error(`The committed version in ${filename} must match preview version ${version}.`)
    }
  }
  await mkdir(directory, { recursive: true })
  archive('--format=zip', `--output=${resolve(directory, extension)}`, 'HEAD:extension')
  archive('--format=tar.gz', `--output=${resolve(directory, compose)}`, 'HEAD', '--',
    '.dockerignore', '.env.example', 'Dockerfile', 'docker-compose.yml', 'docker-compose.dev.yml',
    'LICENSE', 'THIRD_PARTY_NOTICES.md', 'package.json', 'pnpm-lock.yaml', 'tsconfig.json', 'tsconfig.node.json',
    'src-tauri/icons/64x64.png', 'admin', 'design', 'i18n', 'server', 'sync-protocol', 'web')
}

async function stageServer(target, source, directory) {
  assertVersion()
  if (!servers.includes(target)) {
    throw new Error(`Unsupported preview server target ${target}.`)
  }
  if (!(await stat(source)).size) {
    throw new Error(`The server archive for ${target} is empty.`)
  }
  await mkdir(directory, { recursive: true })
  await copyFile(source, join(directory, serverFilename(target)))
}

async function assertFiles(directory, filenames) {
  const entries = await readdir(directory, { withFileTypes: true })
  if (entries.length !== filenames.length || entries.some(entry => !entry.isFile() || !filenames.includes(entry.name))) {
    throw new Error(`Expected exactly these files in ${directory}: ${filenames.join(', ')}.`)
  }
  for (const filename of filenames) {
    if (!(await stat(join(directory, filename))).size) {
      throw new Error(`Empty release asset ${filename}.`)
    }
  }
}

async function verify(directory, filenames = releaseFiles) {
  await assertFiles(directory, [...filenames, checksumFile])
  const expected = await checksumContents(directory, filenames)
  if (await readFile(join(directory, checksumFile), 'utf8') !== expected) {
    throw new Error(`SHA256SUMS does not match the files in ${directory}.`)
  }
}

async function assemble(artifacts, directory) {
  for (const [name, files] of Object.entries(installers)) {
    await verify(join(artifacts, name), files)
  }
  for (const [name, files] of Object.entries(packages)) {
    await assertFiles(join(artifacts, name), files)
  }
  await mkdir(directory)
  for (const [name, files] of Object.entries({ ...installers, ...packages })) {
    for (const filename of files) {
      await copyFile(join(artifacts, name, filename), join(directory, filename))
    }
  }
  await writeFile(join(directory, checksumFile), await checksumContents(directory, releaseFiles))
}

const [command, ...args] = process.argv.slice(2)
try {
  const commands = { tag, 'package-addons': packageAddons, 'stage-server': stageServer, assemble, verify }
  if (!Object.hasOwn(commands, command)) {
    throw new Error('Expected tag, package-addons, stage-server, assemble or verify.')
  }
  await commands[command](...args)
} catch (error) {
  console.error(error.message)
  process.exitCode = 1
}
