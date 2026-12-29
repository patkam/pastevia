---

title: Install
summary: Install on Windows 11, macOS and Android, and check the file first
---

The [download page](/download/) has files for Windows 11, macOS and Android. The macOS and Android versions are experimental. On Linux and iOS you have to build the app yourself.

## Windows 11 {#windows}

1. Download `Pastevia_{{version}}_x64-setup.exe` from the [download page](/download/)
2. [Check the file](#verify) to confirm it came from the Pastevia repository
3. Run the installer and accept the administrator prompt (UAC). It installs for every user on the computer
4. Set your home network to Private in Windows

The installer is not code-signed yet, so Windows SmartScreen may warn you. If you checked the file and still have doubts, don't install it.

### Ports the installer opens {#ports}

The installer adds inbound Windows Firewall rules for `pastevia.exe`, on Private networks only.

| Port      | Used for                           |
| --------- | ---------------------------------- |
| TCP 47321 | Receiving text                     |
| TCP 47322 | Pairing devices                    |
| UDP 5353  | Finding devices on your LAN (mDNS) |

On Public or Domain networks, other devices cannot connect in. On a computer joined to a company domain, an administrator has to add the rules.

## Check the file before installing {#verify}

The recommended way uses the [GitHub CLI](https://cli.github.com), signed in. This command checks that the file was built from the Pastevia repository:

```powershell
gh attestation verify .\Pastevia_{{version}}_x64-setup.exe --repo patkam/pastevia --signer-workflow patkam/pastevia/.github/workflows/release.yml --source-ref refs/tags/v{{version}}
```

Without a GitHub account, compare the result of this command with the SHA-256 on the [download page](/download/):

```powershell
Get-FileHash -Algorithm SHA256 .\Pastevia_{{version}}_x64-setup.exe
```

A checksum only tells you the download is not damaged. It cannot reveal someone replacing both the file and the checksum. The attestation tells you where the file came from. It does not certify that the code is safe.

## macOS {#macos}

1. Download `Pastevia_{{version}}_universal.dmg` from the [download page](/download/). It works on Apple silicon and Intel Macs
2. Open the file and drag Pastevia to Applications
3. Open Pastevia. The first time, macOS refuses because the app is not signed with an Apple certificate yet
4. If you checked the file and trust it, go to System Settings > Privacy & Security and press Open Anyway

## Android {#android}

1. Download `Pastevia_{{version}}_arm64.apk` from the [download page](/download/). It is for arm64 phones
2. Open the file and allow installs from this source. The app is not from the Play Store, so the phone asks first

Some phones may need the app installed through adb, because Google has started to verify developers.

## Linux and iOS {#other-platforms}

There are no files to download yet. To try one, build it from source: start with the [README](repo:README.md) (in Thai) and read the [platform limits](/docs/platform-limits/) first.

## Web browser {#web}

The web client sends and receives text only, and needs a relay you run yourself. See [run your own relay](/docs/self-host-relay/).

## Update and uninstall {#uninstall}

When a new version is out, open Settings and press **Update and reopen**. The app downloads it, installs it and opens again. This works on Windows, and on a Mac once the app is in Applications. By default the app asks GitHub for a new version when it opens and every 24 hours. Turn that off with **Check for updates automatically**. Published versions are in the [changelog](/changelog/).

Uninstall from Settings > Apps. That removes all three firewall rules, but the app's data may stay on the computer. [Erase it](/docs/data/#erase) before you uninstall.
