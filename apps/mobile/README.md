# TeleVault for iPhone (Phase 4 — first iOS build)

Flutter app (Riverpod + GoRouter) + a local iOS plugin (`plugins/televault_native`, Swift) + the shared Rust core (`tv-ffi` C ABI, linked as a static library). All crypto, chunking, verification and job logic runs in Rust — the same code as the PC.

## What it does
* Backs up **original** photos/videos from PhotoKit (`PHAssetResourceManager`: HEIC stays HEIC, Live Photo video included, RAW alternates included, originals downloaded from iCloud if needed). Edits are not included yet.
* Destination = **Telegram** (private channel in your account, via official TDLib) and/or a folder picked in Files: USB-C/Lightning external drive, the PC's shared folder (Files → ⋯ → Connect to Server → `smb://PC-NAME`), iCloud Drive, or On My iPhone.
* Create a new vault, or **join the vault the PC created** in that folder (same password) — PC and iPhone then back up into one vault, and `televault recover` on the PC restores both.
* An item counts as backed up only after the engine re-read and verified every chunk and the manifest at the destination.
* Restore to Files (`On My iPhone → TeleVault → Restored`) or back into Photos; every restore is SHA-256 verified.

## Install with SideStore
1. In SideStore: **Sources → +** → `https://github.com/Shehandiluka/televault/releases/latest/download/altstore.json` → install TeleVault. (Or download `TeleVault.ipa` from the latest GitHub Release and open it with SideStore.)
2. Open TeleVault → choose the destination folder → create (or join) the vault → allow Photos (Full Access) → **Back up now**.

## Honest limitations (this build)
* iOS does not allow continuous background uploads: keep the app open during a large first backup (the screen stays awake). If iOS suspends it, the next run continues from the last verified chunk.
* The vault password is asked at every app launch (Keychain unlock comes later).
* At most one folder destination + Telegram in the app UI (the engine supports more).
* Each item is exported to a private staging folder before encryption, so free space ≥ the largest single video is needed.
* Android build: not yet.

## Build
CI only (no Mac needed): `.github/workflows/ios.yml` → `scripts/build-ios-rust.sh` → `scripts/prepare-ios.sh` (generates the Xcode host project, sets permissions/icon) → `flutter build ios --no-codesign` → IPA + SideStore source in a GitHub Release.
