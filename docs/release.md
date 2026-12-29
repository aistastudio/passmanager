# Releases

The [Desktop release workflow](../.github/workflows/desktop-release.yml) packages the Passmanager desktop app, browser extension and self-hosted sync server for previews. Published downloads are on [GitHub Releases](https://github.com/aistastudio/passmanager/releases).

## Build a preview

In GitHub Actions, select **Desktop release**, choose a branch under **Run workflow**, and leave **Publish a GitHub prerelease from main after Checks passes** unchecked. Download the `passmanager-preview` artifact for the complete set.

- macOS Apple Silicon DMG and Windows x64 NSIS installer
- Chromium extension ZIP with `manifest.json` at its root
- Native sync server archives for macOS Apple Silicon, Linux arm64 and Linux x64, each with the website, admin UI and `start.sh`
- Docker Compose source archive for the sync server, with `Dockerfile`, Compose configuration and `.env.example`
- `SHA256SUMS` covering all seven downloads

Preview builds have in-app updates disabled. Linux native packages are built on Ubuntu 22.04. For the extension, extract the ZIP, turn on Developer mode in the browser's extensions page, and select **Load unpacked**. Open **Settings → Browser access** in Passmanager to connect it. See the [sync server guide](../server/README.md) for installing the native or Docker Compose package.

The [Checks workflow](../.github/workflows/checks.yml) runs the desktop Rust tests on both platforms with a dedicated PostgreSQL database on each runner. The macOS job also exercises the extension in Chromium against a temporary Native Messaging fixture and the Rust handler, runs the Swift Touch ID tests with temporary software keys and checks vault interoperability with KeePassXC.

The [installed browser workflow](../.github/workflows/installed-browser.yml) runs a clean install, upgrade from 0.11.1 Preview 1, fill, relocation, repair and disconnect on a disposable Windows runner. Preview builds pass the assembled installer and extension ZIP to this workflow. Publication waits for it to pass. For physical devices, use the [device checklist](device-qa.md).

## Publish a preview

1. Match the desktop and Chromium extension versions and add English and Russian notes in `docs/releases/<version>.md`.
2. Push the release commit to `main` and wait for its **Checks** run to succeed.
3. Run **Desktop release** on `main` with **Publish a GitHub prerelease from main after Checks passes** checked. Enter a positive preview number. With desktop version `0.12.0` and preview number `1`, the tag is `v0.12.0-preview.1`.
4. Open **Publish GitHub prerelease** in the run and confirm that GitHub served the verified downloads.

The workflow builds the exact commit selected at dispatch and checks the **Checks** result for that commit. It creates a preview tag, uploads a draft, downloads all assets to compare them with the original checksums, and then publishes a GitHub prerelease. It checks the assets again from the published release. Preview builds do not need updater signing credentials.

If publication fails with an incomplete draft, review the run output and delete the draft before dispatching again for the same commit and number. Keep the tag for that commit. If the run failed after publishing, verify the existing release's downloads before issuing another preview.

Download `SHA256SUMS` beside the files. To verify the entire set, run `shasum -a 256 -c SHA256SUMS` on macOS or `sha256sum -c SHA256SUMS` on Linux. On Windows, run `Get-FileHash .\Passmanager_0.12.0_x64-setup.exe -Algorithm SHA256` in PowerShell and compare the result with the matching line.

## Rehearse a signed upgrade on macOS

Build the new app with `APPLE_SIGNING_IDENTITY=- pnpm tauri build --ci --bundles app -- --locked`. Run the following in the repository root with a local 0.8.0 ZIP and the new app.

```sh
node scripts/check-local-upgrade.mjs path/to/Passmanager-0.8.0-macos-arm64.zip src-tauri/target/release/bundle/macos/Passmanager.app
```

The script verifies the two bundle versions and signatures, signs both update packages using a temporary Tauri key, then removes the private key. The integration test exercises the macOS updater against a disposable copy. It checks version and signature rejection, installs the new package, verifies its code signature and compares the executable. It never launches the app or publishes a release. For the release manifest checks, install Minisign and run `node --test scripts/check-desktop-release.mjs`.

## Configure release signing

Generate a Tauri updater key pair on a trusted machine and keep a protected backup. Use the same key pair for successive releases so installed copies can verify updates.

```sh
pnpm tauri signer generate -w ~/.tauri/passmanager.key
```

In the repository's **Settings → Secrets and variables → Actions**, add these values.

| Kind | Name | Value |
| --- | --- | --- |
| Variable | `PASSMANAGER_UPDATER_PUBLIC_KEY` | Contents of `passmanager.key.pub` |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | Contents of `passmanager.key` |
| Secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | The password used to generate the updater key, if set |

Use the full file contents for each key. The public key is embedded in the installed app. Protect stable release tags so only maintainers can create them. See the [Tauri updater signing documentation](https://v2.tauri.app/plugin/updater/#signing-updates).

The workflow signs updates with the Tauri updater key. The macOS app uses ad hoc signing without notarization, and the Windows installer has no Authenticode signature. Gatekeeper or SmartScreen may show a prompt on first install.

## Publish a stable release

1. Update the desktop version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, and refresh `src-tauri/Cargo.lock`.
2. After checks pass on the release commit, create and push a matching stable tag such as `v0.10.0`.
3. Check that the **Desktop release** run published the release with the macOS DMG, Windows NSIS installer, macOS updater archive, both updater signatures, `latest.json` and `SHA256SUMS`.

The tag starts both native builds. Publishing runs only after both updater signatures verify against the configured key and the signed version matches the tag. The manifest references versioned download URLs. The app fetches it from [the latest-release endpoint](https://github.com/aistastudio/passmanager/releases/latest/download/latest.json).

If GitHub fails to upload an asset and leaves a draft, remove the incomplete draft before rerunning publication. Keep the existing tag. A published release's files should remain available to clients using its versioned URLs.
