> [!IMPORTANT]
> **Ferry is in beta.** The native Mac sign-in path is experimental. We haven't verified sign-in, installation or renewal on a real Mac yet. [Mac testing guide](#testing-on-a-mac)

![Ferry — IPA signing and renewal for iPhone](preview/cover.svg)

[Downloads](https://github.com/somethingxdev/Ferry/releases) · [Руководство для Windows](WINDOWS.ru.md) · [Build from source](#build-from-source) · [Report a bug](https://github.com/somethingxdev/Ferry/issues/new/choose)

Ferry signs an IPA on your computer, installs it on your iPhone and keeps track of when the signature expires. Each phone has its own app list and renewal settings. The native Rust interface follows your system theme and supports English and Russian.

| Platform | Status | Requirements |
| --- | --- | --- |
| [Windows x64 · Ferry.exe](https://github.com/somethingxdev/Ferry/releases) | Tested locally | Direct3D 11 and Apple Devices |
| [macOS 14+ · Apple Silicon ZIP](https://github.com/somethingxdev/Ferry/releases) | Experimental, needs device testing | Finder pairing and Keychain access |

**Before signing in:** Windows requires CoreADI. The Mac source build uses Apple's AOSKit directly. Mac releases through 0.1.2 use the CoreADI helper.

### First launch

Compare the file's SHA-256 with the [release notes](https://github.com/somethingxdev/Ferry/releases) using `Get-FileHash` on Windows or `shasum -a 256` on macOS.

- **Windows:** Quit any older version from the tray, then open `Ferry.exe`. It contains the Anisette helper, which Ferry starts in the background when needed. The Windows build is unsigned.
- **Mac:** Extract the ZIP and move `Ferry.app` to Applications. This build is ad hoc signed and has no Apple notarization. If macOS cannot verify the developer, read [Apple's instructions](https://support.apple.com/102445). Stop if macOS reports damage or malware. No system-wide security changes are necessary.

### CoreADI setup (Windows)

Ferry checks its cache and local files first. If no compatible local file is available, a manual install or renewal asks permission to download 3.5 MiB from [the third-party mirror used by Anisette](https://github.com/fdkevin0/anisette-server-rs/blob/f79e7f43e3bdc27815588d760df126802adbd799/assets/README.md#macos-coreadi-26x86_64). The site `sharebin.eu` sees your IP address. Ferry sends no sign-in, device or IPA data to it. Declining stops the operation before sign-in. Background renewal never starts this download.

Ferry checks the size and pinned SHA-256 before saving CoreADI in `%LOCALAPPDATA%\local.myloader.desktop\runtime`. It checks both the helper and CoreADI before launch. If verification fails, quit Ferry and move the affected file aside. Leave the account vault intact.

**Optional manual setup:** Put an authorized copy of `adid` or `CoreADI-26.x86_64` next to `Ferry.exe`. Ferry can import the Intel slice from `adid`. Only the matching **macOS 26.7.1 (25G241)** x86_64 component works. [Upstream component details](https://github.com/fdkevin0/anisette-server-rs/blob/f79e7f43e3bdc27815588d760df126802adbd799/assets/manifests/macos-26.json).

### Testing on a Mac

The native build uses the private AOSKit framework for installation, reauthentication and renewal. It ignores old CoreADI files and never falls back to a remote Anisette server. Apple can restrict the API, particularly on macOS 27. Error **A19** means that Ferry could not obtain the system data. Report the OS build and error code; leave system protections enabled.

After building from source, run `cargo test --locked --release native_headers_without_login -- --ignored` to check the native provider without entering an Apple ID. This checks local data availability only. Test sign-in, 2FA and renewal separately.

Start without signing in. Check that the window opens, the menu bar icon restores it and an unlocked, trusted iPhone appears when connected over USB. Try switching languages, then quit from the menu bar. [Send feedback](https://github.com/somethingxdev/Ferry/issues/new/choose) with your macOS version, chip, iOS version and any error code. Omit your Apple ID, device identifiers, private paths and logs.

## Install an app

1. Connect your unlocked iPhone over USB. Confirm trust in Apple Devices or Finder and on the phone.
2. Select the phone in Ferry, drop in an IPA you trust and sign in with your Apple Account. Choose **Auto-renew** if you want Ferry to renew this app in the background.
3. Click **Install on iPhone** and enter the verification code if prompted. On iOS 16 or later, enable Developer Mode under **Settings → Privacy & Security** if required.

Keep the original IPA on a local disk. To try wireless renewal, enable **Show this iPhone when on Wi-Fi** in Apple Devices or Finder, apply the change and disconnect the cable. Use **Check Wi-Fi** in Ferry on the same trusted network.

## What happens at renewal

Ferry checks the IPA hash, installed build, device and signing team. For compatible apps it replaces only the provisioning profile and reads it back before saving the new expiry. Apps with extensions or incompatible certificates may require a full reinstall. Back up important app data first.

Auto-renew is off by default. Choose **24, 48 or 72 hours** before expiry in Settings. Ferry checks at startup, when a phone connects and every five minutes while running. Closing the window keeps it running. To stop it, choose **Quit** from the tray or menu bar.

## Privacy

Signing runs locally. Apple receives authentication, device and app registration details, including the Mac device ID when using AOSKit. Ferry never saves your password. Auto-renew stores your Apple ID and developer session token. Windows uses DPAPI and runs an Anisette helper on a loopback port accessible to other local processes. The Mac build encrypts local records with a key stored in Keychain.

The Windows development build renewed one profile over USB without reinstalling the IPA. Wireless renewal, scheduled renewal on a real phone and launch beyond the previous expiry still need verification. The dependency tree includes `rsa 0.9.10` ([RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html)).

## Build from source

Use Git and rustup with the pinned [Rust toolchain](rust-toolchain.toml). Run commands from the repository root.

**Windows** — Install Visual Studio C++ Build Tools, Windows SDK, Clang, CMake and Ninja. Run `.\build.ps1` in PowerShell. It builds the helper and embeds it in `..\Ferry.exe`. CoreADI is not needed to compile. [Detailed instructions](WINDOWS.ru.md#повторная-сборка).

**macOS** — Install Xcode with the Metal toolchain, CMake and Ninja. Run `bash build-macos.sh` on Apple Silicon. The script runs tests and packages an ad hoc signed app in `dist/`.

**Releases** — Run [Ferry beta](.github/workflows/release.yml) on `main`. If the current version already has a tag, the workflow commits the next patch version before building. Leave **Publish release** off to test first. To publish those exact files, run the workflow again on the same commit, check **Publish release** and paste the successful run ID from the Actions URL into **reuse**. Both native builds are skipped. With an empty ID, publication follows a fresh build and tests. Pushing a matching new version tag still builds and publishes automatically.

Windows component: x86_64 slice of `CoreADI.framework/Versions/A/adid` from macOS 26.7.1 (25G241). SHA-256: `4b6b320f08edcf5d65ed1141399b76a8d9323fee2045c577c5d2f30f35a5dae1`.

The vendored [isideload 1.0.2](https://crates.io/crates/isideload/1.0.2) sources ([MIT](licenses/fallback/isideload.txt), crate SHA-256 `2fcbbe9e7027fc94abfc89d6e8d74c10c0fd9e4d77c767fd98102b69ac37e3dd`) add [one constructor](isideload-1.0.2.patch) for the native provider.

### Components

[GPUI](https://github.com/zed-industries/gpui) and [GPUI Kit](https://github.com/longbridge/gpui-kit) provide the interface. [isideload](https://github.com/nab138/isideload) handles signing. Ferry uses a [patched copy of idevice](vendor/idevice-0.1.69/LICENSE.txt) for device communication and builds [anisette-server-rs](https://github.com/fdkevin0/anisette-server-rs/tree/f79e7f43e3bdc27815588d760df126802adbd799) as a separate GPL-2.0-only executable.

Ferry's own code is [MIT licensed](LICENSE). The [Anisette patch](anisette-v3.patch) is GPL-2.0-only, like the helper. It restricts the server to loopback V3 and removes the V1 HTTP client from the release dependency graph. Apple retains its rights to CoreADI. Ferry is independent of Apple.
