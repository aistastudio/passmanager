# Desktop releases

The [Desktop release workflow](../.github/workflows/desktop-release.yml) packages Passmanager for macOS on Apple Silicon and Windows on x64. Published downloads are on [GitHub Releases](https://github.com/aistastudio/passmanager/releases).

## Build a preview

In GitHub Actions, select **Desktop release**, choose a branch under **Run workflow**, and run it. The workflow adds two artifacts to the run, each containing its installer and a `SHA256SUMS` file. Preview builds have in-app updates disabled.

The [Checks workflow](../.github/workflows/checks.yml) runs the desktop Rust tests on both platforms with a dedicated PostgreSQL database on each runner. The macOS job also runs the Swift Touch ID tests with temporary software keys and checks vault interoperability with KeePassXC.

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
