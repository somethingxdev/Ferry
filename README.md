![Ferry — IPA signing and renewal for iPhone](preview/cover.svg)

[Руководство для Windows](WINDOWS.ru.md) · [Settings](preview/settings.png) · [Build from source](#build-from-source)

Ferry signs an IPA on your computer, installs it on your iPhone and keeps track of when the signature expires. Each phone has its own app list and renewal settings. The native Rust interface follows your system theme and supports English and Russian.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="preview/dark.png">
  <img src="preview/light.png" width="690" alt="Ferry on Windows showing the IPA picker, sign-in form and expiry dates for sample apps">
</picture>

## 0.1.0 preview

| Platform | Status | Requirements |
| --- | --- | --- |
| Windows x64 | Built and tested locally | Direct3D 11 and Apple Devices |
| macOS 14+ · Apple Silicon | Experimental port, pending device testing | Finder pairing, Keychain access |

Both platforms need a separately supplied Apple component for sign-in. **CoreADI is not included.** Use only files you are authorized to use. The preview has no publisher signature or Apple notarization.

## Install an app

1. Connect your unlocked iPhone over USB. Confirm trust in Apple Devices or Finder and on the phone.
2. Select the phone in Ferry, drop in an IPA you trust and sign in with your Apple Account. Choose **Auto-renew** if you want Ferry to renew this app in the background.
3. Click **Install on iPhone** and enter the verification code if prompted. On iOS 16 or later, enable Developer Mode under **Settings → Privacy & Security** if required.

Keep the original IPA on a local disk. To try wireless renewal, enable **Show this iPhone when on Wi-Fi** in Apple Devices or Finder, apply the change and disconnect the cable. Use **Check Wi-Fi** in Ferry on the same trusted network.

## What happens at renewal

Ferry checks the IPA hash, installed build, device and signing team. For compatible apps it replaces only the provisioning profile and reads it back before saving the new expiry. Apps with extensions or incompatible certificates may require a full reinstall. Back up important app data first.

Auto-renew is off by default. Choose **24, 48 or 72 hours** before expiry in Settings. Ferry checks at startup, when a phone connects and every five minutes while running. Closing the window keeps it running. To stop it, choose **Quit** from the tray or menu bar.

## Privacy

Signing runs locally. Apple receives authentication, device and app registration details. Ferry never saves your password. Auto-renew stores your Apple ID and developer session token. Windows uses DPAPI; the Mac port encrypts local records with a key stored in Keychain. The local Anisette helper listens on a loopback port accessible to other local processes.

The Windows development build renewed one profile over USB without reinstalling the IPA. Wireless renewal, scheduled renewal on a real phone and launch beyond the previous expiry still need verification. The dependency tree includes `rsa 0.9.10` ([RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html)).

## Build from source

Use Git and rustup with the pinned [Rust toolchain](rust-toolchain.toml). Run commands from the repository root.

**Windows** — Install Visual Studio C++ Build Tools, Windows SDK, Clang, CMake and Ninja. Place `CoreADI-26.x86_64` in the parent directory. Run `.\build.ps1` in PowerShell. It writes `Ferry.exe` and the helper to that directory. [Detailed instructions](WINDOWS.ru.md#повторная-сборка).

**macOS** — Install Xcode with the Metal toolchain, CMake and Ninja. Run `bash build-macos.sh` on Apple Silicon. The script builds the helper, runs tests and packages an ad hoc signed `dist/Ferry.app`. Place `CoreADI-26.x86_64` in `~/Library/Application Support/Ferry/` before signing in.

Expected component: x86_64 slice of `CoreADI.framework/Versions/A/adid` from macOS 26.7.1 (25G241). SHA-256: `4b6b320f08edcf5d65ed1141399b76a8d9323fee2045c577c5d2f30f35a5dae1`.

### Components

[GPUI](https://github.com/zed-industries/gpui) and [GPUI Kit](https://github.com/longbridge/gpui-kit) provide the interface. [isideload](https://github.com/nab138/isideload) handles signing. Ferry uses a [patched copy of idevice](vendor/idevice-0.1.69/LICENSE.txt) for device communication and builds [anisette-server-rs](https://github.com/fdkevin0/anisette-server-rs/tree/f79e7f43e3bdc27815588d760df126802adbd799) as a separate GPL-2.0-only executable.
