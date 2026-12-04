# Building ScreenLink on Windows x64

Run these commands in **PowerShell 7** on a Windows x64 development machine. The Windows 7 target describes the computers that run the resulting EXE. The release uses static CRT linking and Windows subsystem 6.1.

The application under `src/` is written in Rust and calls Win32 directly. Its TLS provider, `ring`, includes C and assembly code. The MSI also ships `ScreenLink.Startup.dll`, built from `setup/startup.cpp`, for elevated sign-in startup. PowerShell, Python and WiX handle build, validation and packaging.

## One-time tools

1. Install Git and rustup. Install the pinned Rust host toolchain, including its library notices.

   ```powershell
   rustup toolchain install 1.99.1-x86_64-pc-windows-gnullvm --profile default --component rust-docs
   ```

2. Provide LLVM with `clang-cl.exe`, `llvm-lib.exe`, `llvm-rc.exe` and `llvm-readobj.exe` in one bin directory. The reference build uses Clang 14.0.7 from the Windows x64 distribution of Android NDK r25c. Extract it and set `SCREENLINK_LLVM_BIN` to its `toolchains/llvm/prebuilt/windows-x86_64/bin` directory. Keep the accompanying DLLs and Clang resource headers in the extracted tree. The scripts also accept a complete LLVM installation in `.tools/llvm/bin` or on PATH. [NDK archives](https://developer.android.com/ndk/downloads/older_releases) · [Rust toolchains](https://rust-lang.github.io/rustup/concepts/toolchains.html)
3. Clone the source and prepare the pinned Rust sources, xwin, MSVC CRT and Windows SDK. Downloading the Microsoft libraries with xwin accepts the Microsoft SDK license. The scripts check the archive and SDK payload hashes.

   ```powershell
   git clone https://github.com/vaulthunt3r/ScreenLink.git
   cd ScreenLink
   ./checks/prepare-toolchain.ps1
   ./checks/download-sdk.ps1
   ./checks/build.ps1 -Action build
   ```

   If the pinned Rust toolchain is already available without rustup, pass its directory as `-SeedRust` to the preparation script. First-time setup downloads dependencies. With populated caches, `./checks/build.ps1 -Action build -Offline` produces `target/x86_64-win7-windows-msvc/release/kvm-compatibility.exe`. The packaged name is `ScreenLink.exe`.

## Validate and package

For the bilingual MSI install **Python 3.12 x64** with its standard-library `msilib` module and put that Python on PATH. Extract [WiX 3.14.1 binaries](https://github.com/wixtoolset/wix3/releases/tag/wix3141rtm) into `.tools/wix3141`. The SHA-256 of `wix314-binaries.zip` is `6ac824e1642d6f7277d0ed7ea09411a508f6116ba6fae0aa5f2c7daa2ff43d31`.

```powershell
./checks/validate.ps1
./checks/package.ps1
python checks/build-installer.py
python checks/test-universal-package.py
```

Validation runs Rust tests, simulated TLS handoffs, native UI probes, localization and PE checks on the build machine. The optional isolated Windows clipboard integration test can be run separately from an elevated console with `./checks/run-clipboard-probe.ps1`. Physical multi-PC testing remains a separate check.

The public release assets are the versioned MSI and ZIP under `dist/`. The ZIP starts from an empty staging directory. Native reports and package receipts stay in ignored directories. GitHub Pages serves the static files under `docs/` from the main branch. The demo uses a native UI fixture and an illustrated cursor movement.
