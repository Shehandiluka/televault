# Environment Audit (Phase 0) — 2026-12-20

## Where Phase 1 was built and tested
Phase 1 (pure Rust, platform-independent) was implemented and tested in a Linux x86-64 build workspace:

| Tool | Version | Status |
|---|---|---|
| rustc / cargo | 1.97.0 | ✅ used |
| CPU features | AES-NI, SHA-NI, AVX2 | ✅ hardware-accelerated AES-GCM / SHA-256 |
| Python + `cryptography` 50.0.1, `argon2-cffi` | — | used only to cross-check test vectors |
| Flutter / Dart / .NET / Android SDK / Xcode | — | ❌ not present (not needed for Phase 1) |

The repository did not exist before; nothing was overwritten.

## The target Windows 11 PC
The PC was reachable through the desktop app bridge, but **no project folder was connected**, and the bridge cannot run Windows programs, so installed Windows tools (dotnet, flutter, Android Studio, Visual Studio Build Tools) **could not be inspected**. Run `scripts/setup.ps1` on the PC: it prints the real audit and lists what is missing — it installs nothing.

## Required per phase
| Phase | Needed on Windows 11 | Why |
|---|---|---|
| 1 | Rust (rustup, MSVC toolchain) + Visual Studio 2022 Build Tools "Desktop development with C++" | builds Rust + bundled SQLite (C) |
| 2 | .NET 10 SDK (LTS), Visual Studio 2022/2026 or Rider | WPF + Worker Service |
| 3 | TDLib prebuilt for Windows x64 (or build: CMake, gperf, OpenSSL, zlib) + Telegram `api_id/api_hash` from my.telegram.org | Telegram adapter |
| 4 | Flutter SDK (stable), Android Studio + SDK/NDK, `cargo-ndk`, a physical Android phone | Android app |
| 4 (iOS) | **A Mac with Xcode** + Apple Developer account + iPhone | iOS build/signing/testing cannot be done on Windows |
| 6 | A NAS with SMB 3 (not purchased) | NAS adapter testing |

## Platform limitations to remember
* iOS: background execution is OS-scheduled (BGProcessingTask / BGAppRefreshTask, background URLSession). Continuous background upload cannot be promised; foreground continuation is the reliable path.
* Android: WorkManager with constraints; battery optimizations may delay work; scoped storage requires MediaStore / SAF.
* Telegram: limits differ between Bot API and user-account TDLib and can change; must be queried/configured at runtime.
