# Android update notice verification

Date: 2026-12-25.

On Android the app reads the GitHub releases of this repository when it starts,
and again when it comes back to the front after 24 hours. If a published
release has an `.apk` and a higher version, a notice offers a button to that
release's page. A stable version is never offered a beta. The app does not
download or install anything. The check obeys the same setting as the desktop
updater, "Check for updates automatically".

| Criterion                                                  | Evidence                                                                                                          | Result           |
| ---------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- | ---------------- |
| Newer, equal, older, draft and Windows-only releases       | `src-app/release.test.ts`                                                                                         | Pass             |
| Notice, button, "Later", once a day, silent when offline   | `src-app/UpdateNotice.test.tsx`                                                                                   | Pass             |
| The button can only open a release page of this repository | `the_update_page_stays_inside_this_repository` in `src-core/src/commands.rs`                                      | Pass             |
| The Android content policy lets the page reach the API     | The Android build of the page in Chromium with the CSP of `tauri.android.conf.json`, answer from the API replaced | Pass             |
| The notice and the button on an Android phone              | None. No published release has an APK yet                                                                         | **Not verified** |

The notice stays silent until a published release has an APK. `release.yml`
builds one once the signing key exists, see `docs/android-release.md`.
