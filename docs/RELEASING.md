# Publishing KompasTeyvat

The desktop client queries the latest stable release of `chromirked/KompasTeyvat` over HTTPS. It uses semantic versions from the workspace and expects a tag such as `v1.0.1`. Drafts, prereleases, build metadata, equal versions and downgrades do not trigger an install. Include both required assets before publishing.

## Build on Windows

1. Bump the workspace version in `rust/Cargo.toml` and refresh the lockfile. Run `./build.ps1 -Test`.
2. Use the publisher's Windows account with LLVM-MinGW, the GNU Rust target, Python 3.11+ and Python package `cryptography>=40`. From a fresh PowerShell process, run `powershell.exe -NoProfile -File tools/build_release.ps1`. The isolated build remaps developer paths and packages the EXE, loader, license, notices, both READMEs, language buttons and preview GIF.
3. Check `dist/v<version>/`. Extract the ZIP and launch it on Windows. For the integration test, copy the ZIP and signature into a temporary folder, extract to a sibling directory named `extracted`, set `KT_VERIFY_PACKAGE` to the absolute ZIP path and run `./build.ps1 -Test` again.
4. Prepare a draft release with the exact tag and describe changes. Attach `KompasTeyvat-Windows-x64.zip`, `KompasTeyvat-Windows-x64.zip.sig` and `KompasTeyvat-Windows-x64.zip.sha256`. For v1.0.0 also attach `dist/KompasTeyvat-Showcase-v2.mp4` so the README video works. Keep the video on that release.
5. After publishing, check the README links and test the update from a previous version. The app asks before downloading. If the new WebView2 loader differs, use the full ZIP manually. Keep the previous EXE until the new build runs successfully.

## Signing

The signature covers the UTF-8 text `KompasTeyvat/v<version>`, a single LF byte and the original ZIP bytes. The client verifies Ed25519 using `assets/update.pub`. This signature is independent of Windows Authenticode.

The private signing key is protected with Windows DPAPI for the publisher account in `%LOCALAPPDATA%\KompasTeyvatPublisher\signing.dpapi`. Keep the Windows account and its key material recoverable. Copying that encrypted file alone to another computer is insufficient. Never publish it. The initial key has already been created. Changing the public key requires a migration signed by the existing key or a manual reinstall for existing users.
