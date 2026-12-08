# TTA Classroom native preview

TTA Classroom opens approved installed apps and enrolled coding workspaces. It includes native Windows and macOS desktop interfaces. The launcher uses the existing TTA pilot and requires an enrolled account for app access. See PRIVATE-TEST.md for setup, safety, and scope.

Downloads and version notes are on the [official releases page](https://github.com/The-Tech-Academy-BD/classroom-launcher/releases).

Build the native Rust application with Rust 1.95 and the locked Cargo dependencies. On macOS, use the Apple command-line build tools and `cargo build --release --locked`. For the reviewed Windows builds use the Rust GNU/LLVM targets and the matching LLVM-MinGW UCRT linker. Set the linker environment variable to the matching compiler from your approved LLVM-MinGW installation. The static CRT target feature is required to keep libunwind out of the Windows import table.

```sh
rustup target add x86_64-pc-windows-gnullvm aarch64-pc-windows-gnullvm
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="$LLVM_MINGW/bin/x86_64-w64-mingw32-clang"
export CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER="$LLVM_MINGW/bin/aarch64-w64-mingw32-clang"
cargo rustc --locked --release --target x86_64-pc-windows-gnullvm -- -C target-feature=+crt-static
cargo rustc --locked --release --target aarch64-pc-windows-gnullvm -- -C target-feature=+crt-static
```

Inspect each Windows import table. The reviewed binaries depend on the Windows OS APIs and UCRT. Install the supported OpenCode Desktop separately for coding.

This source snapshot contains production sources and dependency notices. Internal fixtures and release operations are excluded. No license for the TTA application is asserted here. Dependencies retain their respective licenses.
