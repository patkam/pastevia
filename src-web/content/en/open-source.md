---

title: Open source
summary: Read the code, report a bug, suggest an idea or send a pull request
---

Pastevia is published under the [MIT license](repo:LICENSE). The code for the app, the relay and this website is in [patkam/pastevia](https://github.com/patkam/pastevia).

## How to help {#help}

- **Try it for real.** What helps most is testing between two Windows PCs on a real network
- **Report a bug or suggest a feature** in a [GitHub issue](https://github.com/patkam/pastevia/issues/new/choose). Don't include clipboard content, pairing codes or keys
- **Report a vulnerability** privately, as described in [SECURITY.md](repo:SECURITY.md)
- **Send a pull request** following [CONTRIBUTING.md](repo:CONTRIBUTING.md). For a large change, open an issue first
- **Translate or fix wording.** The app's text is in [i18n.ts](repo:src-app/i18n.ts), and this website's is in [src-web/content](repo:src-web/content)

The documents in the repository are mostly in Thai.

## Start developing {#setup}

Install the tools listed in the [README](repo:README.md), then run:

```powershell
pnpm install
pnpm tauri dev
```

Before you send a pull request, run every check in [AGENTS.md](repo:AGENTS.md).
