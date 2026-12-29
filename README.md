![Passmanager · KDBX for macOS and Windows](docs/assets/passmanager.svg)

**English** · [Русский](README.ru.md) &nbsp; / &nbsp; [Get started](#get-started) · [Self-host](#self-host) · [Build](#build) · [Contribute](CONTRIBUTING.md)

# Passmanager

A desktop password manager for **macOS and Windows**. Open an existing KeePass file or create a new one. Your vault is a local `.kdbx` file you can use offline, without an account. If you work on more than one computer, you can run your own sync server.

## One server, several accounts

Keep a server’s addresses and accounts in a single entry. For example, give `deploy` an SSH key on the internal address and `admin` a password and TOTP on the management address. Search for `deploy` across all unlocked vaults to jump straight to that account.

| In the app | What you can do |
| --- | --- |
| **Vaults** | Open several files, browse groups, pin favorites and restore entries from history or trash. |
| **Search** | Filter by vault, entry type, tag, protocol or expiration. Copy a username, password or one-time code from a result. |
| **Credentials** | Generate passwords, save attachments and keep TOTP secrets per entry or per server account. The local report flags predictable and reused passwords, repeated SSH keys and upcoming rotations. Tag an entry `2fa-required` to check for missing TOTP. |
| **Wallets** | Check public addresses derived locally from a BIP-39 phrase. Compare paths and account indices for Bitcoin, EVM networks, Solana and TRON. |
| **Quick unlock** | Set up Touch ID on Mac or Windows Hello on Windows for each password-only vault. Set the idle lock and clipboard timers in Settings. |

## Get started

Use Node.js 24 and pnpm 12.30.1 for the UI. For the desktop app, install Rust and the [Tauri build prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform. The macOS build also uses Swift through Xcode.

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
```

1. Choose **EN** in the toolbar. The default language is Russian. Passmanager remembers your selection.
2. Select **Create vault** and set a master password, or choose **Add vault** to open a copy of an existing file.
3. Choose **New** to add an entry. For multiple users on one device, pick **Server / network**.

To explore the interface without Rust, run `pnpm dev`. This opens a browser demo with in-memory sample data. Use fictional credentials only.

### Before opening your first vault

| Format | Save behavior |
| --- | --- |
| KDBX 4.1 | The default for new vaults. Confirmed edits are saved automatically unless you disable auto-save. |
| KDBX 4.0 | The first save asks to upgrade the file to 4.1. |
| KDBX 3.x | Read only. Use **Save as…** to create a 4.1 copy. |

Keep a backup before converting a file. Choose a master password, a KeePass key file or both. Back up the key file separately. Sync does not send it to the server. Your account cannot recover your credentials. YubiKey is not supported.

Use **…** beside a vault to see its properties, change its encrypted name or replace its credentials. Sync linked vaults first. Keep the old credentials for older backups. From an unlocked vault, select several entries to move, tag, copy to another vault or delete together.

## Chrome, Edge and Brave extension

The 0.12 preview uses an unpacked [browser extension](extension). The desktop app opens your vault. Filling a form requires no cloud account, sync server or clipboard.

1. Open or create your first vault. Choose **Enable browser access** in the optional setup guide, or use **Settings → Browser access** and close Settings.
2. In your browser’s extensions manager, enable developer mode and choose **Load unpacked**. Select the `extension` folder containing `manifest.json`.
3. Click the extension icon and **Connect to Passmanager**. Review the request in the desktop app and enter the six characters shown in the extension.
4. Choose **Check connection** to see both versions. Open **Test autofill** to try a local form with fictional data, without reading vault entries.
5. On an HTTPS login page, choose a vault under **Vault for this site** or keep **All unlocked vaults**. Click **Fill login and password**. Passmanager comes to the foreground. Check the origin, choose an entry and approve.
6. For one-click fills, check **Don’t ask again until lock** when approving. One-time codes require separate permission.

Passmanager remembers the vault for each site. Use **Choose entries** to share specific accounts until lock. Click **Fill** or **TOTP** beside an account. The star sets the default for this site and its keyboard shortcuts. The choice survives a restart. Fill permissions still expire on lock.

If you moved or reinstalled Passmanager, open the installed copy. Go to **Settings → Browser access** and choose **Restore browser access** if offered. Close Settings, then choose **Check connection** in the extension.

Choose **Add entry** to open the desktop editor with the current site, select a group and generate a password. Add other exact HTTPS sites to an entry when a service uses several domains.

Pairing normally ends on restart. On a trusted computer, opt in to keeping the browser paired. **Settings → Browser access** shows each browser, its last request and its permissions. Revoke a single permission or disconnect a browser there. Screen lock and sleep lock vaults and clear permissions. A saved pairing alone cannot unlock a vault.

The extension supports visible forms using POST to the same HTTPS origin, including separate username and password steps and split one-time codes. Each fill requests fresh data from desktop. The extension never submits the form. Site scripts can read filled fields immediately. Check the address before approving.

## Recovery and updates

After a crash, unlock the vault to resume the last encrypted draft. The last keystrokes may be missing if the write was interrupted. Before replacing a vault, Passmanager keeps its previous encrypted file in `.passmanager-backups/<vault filename>/` beside the original. Settings lets you choose how many versions to keep. The default is 10. Choose **… → Local backups** to preview a version and restore it to a new file.

In releases configured for [signed updates](docs/release.md), select **Settings → App updates → Check for updates**. Save changes and lock all vaults before installing.

## Self-host

Sync is optional. Docker Compose starts the API, website, account dashboard and admin panel together with PostgreSQL and MinIO. For a local trial, run the following from the repository root.

```sh
docker compose up -d --build
docker compose ps -a
```

Open the [local site](http://localhost:18787/), [account dashboard](http://localhost:18787/account/) or [admin panel](http://localhost:18787/admin/). If registration is open, create an account. In the desktop app select **Cloud → Custom server**, enter `http://localhost:18787`, sign in and link a saved vault.

The dashboard lists devices, vault revisions and recent sign-ins. You can revoke a device or end web sessions. Revoking access leaves previously downloaded copies on the device. Vault contents open in the desktop app. The server stores encrypted vault files and names, along with sync metadata such as file size, revision number and update time.

> **Before storing real data**, configure your own credentials in `.env` using [the example](.env.example), set up HTTPS and back up the database and object store. See the [server guide in Russian](server/README.md) for deployment, admin setup and migration instructions.

## Build

Run the command for your target platform from the repository root.

For everyday use on macOS, `pnpm desktop:local` updates `build/Passmanager.app` and `build/extension/` in place. With the Windows cross-build tools installed, `pnpm desktop:local all` also creates `build/Passmanager-Setup.exe`.

| Target | Command |
| --- | --- |
| macOS app | `pnpm tauri build --bundles app` |
| Windows NSIS installer | `pnpm tauri build --bundles nsis` |
| Server with all web interfaces | `docker compose build server` |

Desktop bundles go to `src-tauri/target/release/bundle/`. Release builds offer a custom server by default. To include a preset, set `VITE_PASSMANAGER_CLOUD_URL` to a public HTTPS URL at build time. Development and `pnpm build:local` use `http://localhost:18789`. Set `PASSMANAGER_PORT=18789` in the Compose environment to match that preset.

## License

Passmanager is released under the [MIT License](LICENSE). [Third-party components](THIRD_PARTY_NOTICES.md) retain their own licenses.

## Project guide

[Contributing and tests](CONTRIBUTING.md) · [Report a security issue](SECURITY.md) · [Russian user guide](docs/guide.ru.md) · [Localization](docs/i18n.md) · [Third-party notices](THIRD_PARTY_NOTICES.md)
