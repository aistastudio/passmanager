# Passmanager 0.12 device QA

Run this checklist on an Apple Silicon Mac with Touch ID and a Windows x64 PC with Windows Hello. Use test devices or an isolated installation, a disposable OS account, a fresh browser profile, a temporary password-only KDBX, and a test HTTPS form. Put a dummy username, password, and TOTP seed in the vault. Record the OS build, hardware, browser and extension versions, installer version, and pass or fail for each case. Record any cases you cannot exercise as untested.

## Screen lock, sleep, and browser access

- [ ] Enable browser access, pair the disposable profile, and verify a login fill and TOTP fill on the test form. Approve automatic fill until the vault locks. Clear the test form after each fill.
- [ ] Start another fill with the explicit account picker and leave its desktop approval open. Lock the OS with **Control–Command–Q** on macOS or **Win+L** on Windows. The approval and grant disappear, and the extension reports failure or cancellation. After signing back in, the vault is locked and the form is empty. Unlock the vault and repeat the fill with a fresh desktop approval.
- [ ] Repeat with an active TOTP request and with a browser-requested entry editor configured to fill after creation. Wake the device before the original request expires. The old prompt does not return and the page receives no fields or code. A new request works after vault unlock.
- [ ] Start a browser pairing from another disposable profile and put the device to sleep from the OS menu or by closing the lid. After wake, the old pairing code cannot be approved. A new pairing request works. Repeat on Windows with both a user-initiated wake and a wake followed later by user input, if the hardware supports it. A single wake locks the vault once.
- [ ] Make an unsaved vault change and type an editor draft. Allow the draft to checkpoint, then put the device to sleep. On wake, inspect the locked screen, unlock the vault, and verify recovery of the change and draft.
- [ ] If the device supports Fast User Switching or Remote Desktop, switch away or disconnect with a desktop approval open. Reconnect and verify that the vault still requires unlock and the pending approval is gone.
- [ ] With an automatic fill grant active and the last request finished, use **Lock all vaults** in the app. Repeat with a short idle timeout. In both cases a subsequent fill requires a new request and approval after unlocking.
- [ ] On macOS, start Touch ID unlock for a locked test vault and close the lid or lock the screen. After return, the vault is still locked and can be opened with a fresh Touch ID prompt or its password.

## Windows Hello

- [ ] Enable Windows Hello for the test vault while it is open. Lock the vault and unlock it with the configured PIN, face, or fingerprint. Repeat enrollment from a locked vault using the vault password.
- [ ] Cancel the Hello prompt and verify the vault stays locked, then unlock with the vault password. Start another Hello prompt, lock the OS or sleep the PC, and verify that the interrupted prompt cannot unlock the vault after return.
- [ ] Change the vault password or remove its Hello binding in Passmanager. Confirm that the old binding no longer works and that password unlock succeeds. On a disposable OS account without Hello configured, confirm that password unlock remains available.
- [ ] Restart Passmanager and Windows after successful enrollment. Confirm that the binding continues to work for that OS user and is unavailable for another OS account.

## Installers and upgrade

- [ ] Download the macOS DMG and Windows NSIS installer from the intended release or preview workflow. Verify the SHA-256 checksums against the same build. Install in the disposable account, launch from Applications or the Start menu, and verify the reported version.
- [ ] Open and lock a temporary KDBX from the installed app. Set up browser access and run the extension’s connection check. On Windows, confirm an installed copy can complete Hello enrollment and unlock, and exercise the browser registration with the installed executable.
- [ ] In a fresh disposable account, install the previous release (0.11.1 Preview 1 for the 0.12 upgrade) and create a test vault, one persistent browser pairing, and a quick-unlock binding. Close Passmanager and upgrade using the release candidate’s installer. Confirm that the vault list, vault file, and persistent pairing are usable. Verify the existing quick-unlock binding and run the screen lock and sleep cases again.
- [ ] On Windows, uninstall the candidate in the disposable account. Verify that the application and its shortcuts are gone and that the external KDBX still opens after reinstalling. On macOS, move the installed app to the Trash and reinstall from the DMG. Check the same external KDBX.

Device sign-in, physical power events, and installer behavior require the release candidate to be run on the target hardware.

## Installed browser integration

The [Windows workflow](../.github/workflows/installed-browser.yml) performs the upgrade automatically. For a local test on macOS, use a fresh, disposable **OS account** with no Passmanager installation or browser registrations. This script uses the real OS credential store and leaves test settings in that disposable account. It refuses to run over an existing profile. Verify each download first, extract the two extension ZIPs to separate directories, and install Playwright with full Chromium.

```sh
export NODE_PATH=/path/to/node_modules
node scripts/check-installed-browser.cjs --disposable-user \
  /path/to/old.dmg /path/to/new.dmg /path/to/old-extension /path/to/new-extension
```

Follow the terminal prompts for desktop confirmations on macOS. The script drives the browser and checks registration, the persistent pairing after both in-place updates, login, TOTP, repair after relocation, a fresh profile, and disconnection. If an ad hoc update cannot read a saved pairing, use **Settings → Browser access → Retry connection** and confirm access to the disposable Keychain. Record whether a manual retry was needed. A canceled retry must leave browser access to the vault denied. The script must never require re-pairing after the update.
