# Third-party notices

Passmanager includes third-party fonts, icons and software. These components retain their own license terms.

## Interface assets and libraries

| Component | License text |
| --- | --- |
| Inter | [@fontsource-variable/inter](docs/licenses/inter.txt) |
| JetBrains Mono | [@fontsource-variable/jetbrains-mono](docs/licenses/jetbrains-mono.txt) |
| Source Serif 4 | [@fontsource-variable/source-serif-4](docs/licenses/source-serif-4.txt) |
| Lucide and Feather icons | [lucide-react](docs/licenses/lucide-react.txt) |
| React and React DOM | [react](docs/licenses/react.txt) |
| Tauri JS API | [@tauri-apps/api](docs/licenses/tauri-api.txt) |
| Tailwind CSS | [tailwindcss](docs/licenses/tailwindcss.txt) |

## Dependency inventory

See the [desktop and web lockfile](pnpm-lock.yaml) and [admin lockfile](admin/pnpm-lock.yaml) for JavaScript packages. The [desktop](src-tauri/Cargo.lock), [server](server/Cargo.lock), [sync protocol](sync-protocol/Cargo.lock) and [web authentication](web/auth/Cargo.lock) crates have separate Cargo lockfiles.

The list above covers selected components. To review a distribution, use the lockfiles and package licenses for its target platform. For example, Cargo reports each package’s declared license, source and manifest path with the following command.

```sh
cargo metadata --locked --format-version 1 --manifest-path src-tauri/Cargo.toml
```

KeePass and KeePassXC are independent projects. The [KeePassXC fixture](src-tauri/tests/fixtures/keepassxc31.kdbx) is synthetic test data created by [this script](scripts/make_fixture.sh).
