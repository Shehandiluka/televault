# ADR-0008: iOS bridge = Flutter MethodChannel → Swift plugin → Rust C ABI
Status: Accepted (Phase 4, first iOS build)

**Decision.** The Rust core is exposed as one C function (`tv_call`, JSON in/out, crate `tv-ffi`) and linked into a local Flutter plugin as a static library. Dart calls the Swift plugin over a MethodChannel; Swift calls `tv_call` on a serial engine queue (long work) or a concurrent read queue (status polling).
**Why not dart:ffi directly?** Static-library symbols can be stripped from the iOS executable and `DynamicLibrary.process()` lookups then fail only at runtime; a direct Swift call is checked by the linker at build time. The same C ABI will be used by .NET on Windows (P/Invoke) and by Kotlin/JNI on Android.
**Why no Riverpod-free/native SwiftUI app?** The confirmed stack is Flutter; keeping Dart UI means the Android app reuses it.
**iOS project generation.** `ios/` is generated in CI with `flutter create` and patched by `scripts/prepare-ios.sh` (Podfile, iOS 14 minimum, Info.plist permissions, icon), so no hand-edited Xcode project lives in the repo.
