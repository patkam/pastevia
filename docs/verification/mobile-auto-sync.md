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

- iOS build and `cargo clippy --target aarch64-apple-ios`: iOS CI is blocked by
  GitHub billing; not run.
- iPhone device run (foreground send, clipboard write on receive, paste
  prompt behaviour): not run.
- Two-machine LAN delivery through a manual address with Auto Sync: not run.
