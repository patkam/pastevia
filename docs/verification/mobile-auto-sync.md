# Mobile auto sync — verification

Date: 2026-12-08. Branch `mobile-auto-sync`. Spec:
`docs/superpowers/specs/2026-12-08-mobile-auto-sync-design.md`.

## Gates run on Windows (owner's PC)

| Gate                                                               | Result                                    |
| ------------------------------------------------------------------ | ----------------------------------------- |
| `pnpm lint`                                                        | pass, 103 files                           |
| `pnpm test`                                                        | 105 passed; lines 100 %, branches 99.31 % |
| `pnpm build`                                                       | pass                                      |
| `cargo fmt --check`                                                | pass                                      |
| `cargo clippy --all-targets -- -D warnings`                        | pass                                      |
| `cargo test`                                                       | 296 passed, 0 failed, 12 ignored          |
| `cargo cov`                                                        | lines 97.11 %                             |
| `cargo clippy --target aarch64-linux-android --lib -- -D warnings` | pass (compiles the `cfg(mobile)` code)    |

## Not verified

- iOS build and `cargo clippy --target aarch64-apple-ios`: not run at the time,
  because GitHub billing blocked iOS CI. Both passed in CI on 2026-12-23 at
  commit `d5a8d9f`.
- iPhone device run (foreground send, clipboard write on receive, paste
  prompt behaviour): not run.
- Two-machine LAN delivery through a manual address with Auto Sync: not run.

## Change on 2026-12-22 (PV-32b): iOS only receives

On iOS, Auto Sync no longer reads or sends the clipboard by itself. Text from
other devices is still received, and Paste and Send still work by hand. The
switch reads "Auto Sync (receive only)". Android and desktop are unchanged.

The first plan was to skip clipboard content marked as concealed. The source of
five iOS password managers, read on 2026-12-22, shows that this would not help:

| App         | Marks a copied password on iPhone             |
| ----------- | --------------------------------------------- |
| KeePassium  | No; only when it runs on a Mac (`2711bc3`)    |
| Bitwarden   | No; sets local-only and an expiry (`1345cf4`) |
| Proton Pass | No; sets local-only and an expiry (`c986949`) |
| Strongbox   | No; only its Mac version marks it             |
| Pass        | No                                            |

1Password and Apple Passwords are closed source and were not checked.

Tests: `only_android_reads_the_clipboard_without_a_tap` checks the source,
because the iOS code does not compile on Windows. `sends the clipboard by itself
everywhere but iOS` and `only receives where the clipboard is not sent by itself`
cover the UI. All three failed before the change.

Not verified: a run on an iPhone. The iOS build and `cargo clippy` for iOS passed
in CI on 2026-12-23 at commit `d5a8d9f`.
