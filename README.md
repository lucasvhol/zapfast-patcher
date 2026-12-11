# ZapFast Enhancement Patcher

Apply selected ZapFast Plus features to an existing official Windows x64 installation of ZapFast. The patcher replaces the verified executable in place, keeps a byte-for-byte original beside it, and provides a restore command. ZapFast uses its existing accounts, settings, credentials, message archive, and media cache.

## Supported release

| ZapFast | Package | Architecture |
| --- | --- | --- |
| [v0.22.0](https://github.com/crmne/zapfast/releases/tag/v0.22.0) | Official MSI or portable ZIP | Windows x64 |

The patcher accepts the signed executable shared by both packages. The reconstructed executable retains ZapFast’s version and branding and is unsigned. Windows may show a SmartScreen prompt or block unsigned programs under local policy.

## Apply or restore

1. Install the supported official release normally. In ZapFast, choose **Quit** from the tray menu before applying or restoring.
2. Download the matching ZIP and `SHA256SUMS.txt` from [Releases](https://github.com/lucasvhol/zapfast-patcher/releases). Run `Get-FileHash -Algorithm SHA256 .\zapfast-patcher-v0.22.0-windows-x64.zip` and compare it with the published hash.
3. Extract the ZIP. Open PowerShell in the extracted folder and run one of these commands.

```powershell
.\ZapFast-Patch.ps1
.\ZapFast-Patch.ps1 -Action Status
.\ZapFast-Patch.ps1 -Action Restore
```

For a portable copy or multiple detected installations, add `-ZapFastExe 'C:\path\to\zapfast.exe'`. You can also run `zapfast-patcher.exe apply|status|restore` with optional `--exe <path>`. Keep the bundle for restoration. Leave the original `*.bak` file beside your installed executable.

ZapFast still checks for and installs official updates. After an official update, use the bundle for the newly installed version once one is available. A patch compares the installed version and SHA-256 with its embedded manifest, and an older bundle refuses to touch the updated executable.

## Enhancements

- **Settings → Appearance** has message text size, monospace rendering, and a radius slider for WhatsApp-style bubbles.
- **Settings → Chats** can move new-call buttons into the chat header menu and configure optional quick replies. Type a configured `/shortcut` and press Space to expand it before sending. A shortcut sent as the entire message also expands.
- The voice message menus offer **2.5×** playback. The default speed and the phone-style speed button cycle stay the same. Stock v0.22.0 plays at up to 2× after restoration.

This preview ports the features listed above. Broader ZapFast Plus modules such as scheduling, automatic replies, status tools, media processing, and backup and transfer are still pending. Sender privacy bypasses are excluded. A live linked-account upgrade and rollback have yet to be verified. The settings additions are optional JSON fields. The port uses the existing playback fields and makes no database, credential, session, or cache format changes. Stock ZapFast can discard the enhancement-specific settings the next time it saves its settings file.

## Build

Run `pwsh -File scripts/build-release.ps1` from the project on Windows x64 with Rust, Visual Studio C++ Build Tools, CMake, Git, and Strawberry Perl on PATH. The build checks both upstream hashes, applies the source port to the pinned commit, and generates and tests the delta. Inspect `upstream.json` and `ports/` to review the inputs. GitHub Actions publishes the verified bundle for tags named `zapfast-v<upstream>-patcher-<revision>`.

ZapFast is by Carmine Paolino and contributors. The enhancement source is from Lucas Apolinário and the ZapFast Plus contributors. The original licenses and third-party notices are in [licenses](licenses/).
