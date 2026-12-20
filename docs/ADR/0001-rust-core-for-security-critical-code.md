# ADR-0001: Rust core for all security-critical logic
Status: Accepted (Phase 0)

**Context.** Windows (C#), Android and iOS (Flutter/Dart + native) all need identical encryption, hashing, chunking, manifests and job rules. Re-implementing them per language multiplies the chance of a subtle incompatibility or crypto bug.
**Decision.** One Rust workspace (`core/rust`) implements them. .NET consumes a C ABI (`tv-ffi`, Phase 2); Flutter consumes UniFFI bindings (Phase 4). Dart and C# never implement crypto, chunk formats or state transitions.
**Consequences.** Cross-compilation for Android (cargo-ndk) and iOS (Xcode toolchain on a Mac) is required. FFI surface must be small, versioned, and never expose raw keys.
