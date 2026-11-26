# PV-01 — Tauri and Dev Tooling Setup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An empty repo becomes a Tauri v2 + React + TypeScript app that runs with `pnpm tauri dev` on Windows 11, with lint, tests, CI and project docs in place.

**Architecture:** Scaffold with `create-tauri-app` in a scratch folder and copy the files into this repo, keeping `.git`. The frontend gets Tailwind v4 and shadcn/ui, one accessible basic screen, and one test. The Rust side keeps the template's minimum with no custom IPC commands and no plugins.

**Tech Stack:** Tauri v2, React, TypeScript, Vite, Tailwind CSS v4 (`@tailwindcss/vite`), shadcn/ui, Biome, Vitest, React Testing Library, jsdom, Rust (stable, MSVC), GitHub Actions.

**Spec:** Notion "PV-01 — ตั้งค่า Tauri และเครื่องมือพัฒนา" (acceptance criteria) and Notion "06 — คู่มือเริ่มต้นการพัฒนาและ AGENTS.md" (PV-01 prompt, AGENTS.md draft, folder layout). Design approved in chat on 2026-11-26 with Tailwind v4 and shadcn/ui added.

## Global Constraints

- Package manager: pnpm. The `packageManager` field in `package.json` pins the local version (`pnpm@12.23.0`).
- Linting and formatting: Biome only. No ESLint, no Prettier.
- No network access, no clipboard access, no Zustand in PV-01.
- Tauri IPC: no custom commands and no plugins. `capabilities/default.json` keeps only `core:default`.
- Required files: README (Windows 11 prerequisites), AGENTS.md (from the Notion draft), LICENSE (MIT), SECURITY.md, CODEOWNERS.
- CI builds and checks only. It does not publish a release.
- Do not claim macOS, iOS or Linux testing.
- No commit, push or PR without the user's yes. Commits happen at the end of the flow, not per task.

## Review Focus

1. Windows line endings: with `core.autocrlf=true`, a checkout gets CRLF and Biome or `cargo fmt --check` fail in CI. Add `.gitattributes` with `* text=auto eol=lf` (Task 1).
2. pnpm version drift between local (12.x) and CI: CI must read `packageManager` through `pnpm/action-setup` with no `version:` input (Task 5).
3. Biome checking generated or vendored output (`dist`, `src-tauri/target`, `src-tauri/gen`): these paths must be ignored, or `pnpm lint` is slow and noisy (Task 3).
4. A shadcn component that Biome rejects would make `pnpm lint` fail on the first run: run `pnpm lint` after `shadcn add` and apply `biome check --write` (Task 3).
5. Template demo code left in place (greet command, opener plugin, logos) widens the IPC surface. Remove it (Task 2).

---

### Task 1: Scaffold Tauri v2 + React TS into the repo

**Files:**

- Create: everything `create-tauri-app` generates (`package.json`, `index.html`, `vite.config.ts`, `tsconfig*.json`, `src/`, `src-tauri/`), plus `.gitattributes`

**Interfaces:**

- Produces: `pnpm dev`, `pnpm build`, `pnpm tauri` scripts; `src/App.tsx` default export `App`; `src-tauri/` crate.

- [ ] **Step 1:** In the scratchpad, run `pnpm create tauri-app pastevia --template react-ts --manager pnpm --yes`. Expected: a `pastevia/` folder.
- [ ] **Step 2:** Copy its contents (not `.git`, not `node_modules`) into the repo root. Expected: `git status` shows the new files and `.claude/` intact.
- [ ] **Step 3:** Set `"packageManager": "pnpm@12.23.0"` in `package.json`, set the identifier in `src-tauri/tauri.conf.json` to `com.pastevia.app`, and add `.gitattributes` with `* text=auto eol=lf`.
- [ ] **Step 4:** Run `pnpm install` and `pnpm build`. Expected: both exit 0.

### Task 2: Strip template demo code

**Files:**

- Modify: `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml`, `src-tauri/capabilities/default.json`, `package.json`
- Delete: template logos and the template `App.css`

- [ ] **Step 1:** Remove the `greet` command, `tauri-plugin-opener` (Rust and npm), and `opener:default` from capabilities. `lib.rs` keeps only `tauri::Builder::default().run(tauri::generate_context!())`.
- [ ] **Step 2:** Run `cargo check --manifest-path src-tauri/Cargo.toml`. Expected: exit 0.

### Task 3: Tailwind v4, shadcn/ui, Biome, Vitest, and the basic screen

**Files:**

- Modify: `vite.config.ts`, `tsconfig.json`, `tsconfig.node.json` if needed, `src/App.tsx`, `src/main.tsx`, `package.json`
- Create: `src/index.css`, `components.json`, `src/lib/utils.ts`, `src/components/ui/button.tsx`, `biome.json`, `src/test/setup.ts`, `src/App.test.tsx`

**Interfaces:**

- Produces: path alias `@/` mapped to `src/`; `cn()` from `@/lib/utils`; `Button` from `@/components/ui/button`; scripts `lint` (`biome check .`), `format` (`biome check --write .`), `test` (`vitest run`).

- [ ] **Step 1:** Add Tailwind v4 with `@tailwindcss/vite`, `@import "tailwindcss";` in `src/index.css`, and the `@/` alias in `vite.config.ts` and `tsconfig.json`. Run `pnpm dlx shadcn@latest init` and `pnpm dlx shadcn@latest add button`.
- [ ] **Step 2:** Add Biome (`biome.json`: formatter and linter on, ignore `dist`, `src-tauri/target`, `src-tauri/gen`, `node_modules`) and Vitest with jsdom and `@testing-library/react`, `@testing-library/jest-dom` (setup file `src/test/setup.ts`, `test` block in `vite.config.ts`).
- [ ] **Step 3: Write the failing test** `src/App.test.tsx`:

```tsx
it("shows the app heading inside the main landmark", () => {
  render(<App />);
  const main = screen.getByRole("main");
  expect(
    within(main).getByRole("heading", { level: 1, name: "Pastevia" }),
  ).toBeInTheDocument();
});
it("shows the empty-state status text", () => {
  render(<App />);
  expect(screen.getByText("ยังไม่มีอุปกรณ์ที่เชื่อมต่อ")).toBeInTheDocument();
});
```

- [ ] **Step 4:** Run `pnpm test`. Expected: FAIL (template App has no such heading or text).
- [ ] **Step 5:** Rewrite `App` as a `<main>` with an `<h1>Pastevia</h1>`, the status text `ยังไม่มีอุปกรณ์ที่เชื่อมต่อ`, and a disabled shadcn `Button` labelled `เชื่อมต่ออุปกรณ์`, styled with Tailwind classes. Set `<html lang="th">` and the title `Pastevia` in `index.html`.
- [ ] **Step 6:** Run `pnpm test`, then `pnpm format` and `pnpm lint`, then `pnpm build`. Expected: all exit 0, 2 tests pass.

### Task 4: Rust checks and `pnpm tauri dev`

**Files:** none new, unless clippy or fmt asks for a fix.

- [ ] **Step 1:** Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` in `src-tauri/`. Expected: all exit 0.
- [ ] **Step 2:** Run `pnpm tauri dev` in the background. Expected: the Rust build finishes, the `pastevia` process starts, and the window shows the basic screen. Record what was observed.

### Task 5: CI

**Files:**

- Create: `.github/workflows/ci.yml`

- [ ] **Step 1:** One job on `windows-latest`, on `push` and `pull_request`: `actions/checkout`, `pnpm/action-setup` (no `version:`), `actions/setup-node` with `node-version: lts/*` and `cache: pnpm`, `dtolnay/rust-toolchain@stable` with `rustfmt, clippy`, `Swatinem/rust-cache` for `src-tauri`, then `pnpm install --frozen-lockfile`, `pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (working directory `src-tauri`). Permissions `contents: read`. No release step.
- [ ] **Step 2:** Validate the YAML parses (`node -e` with a YAML parse, or `pnpm dlx yaml-lint`). CI itself runs only after a push, so it is reported as not verified until then.

### Task 6: Project docs and test record

**Files:**

- Create: `README.md`, `AGENTS.md`, `LICENSE`, `SECURITY.md`, `.github/CODEOWNERS`, `docs/verification/PV-01.md`

- [ ] **Step 1:** README: what Pastevia is (one paragraph), Windows 11 prerequisites (Git, Node LTS, pnpm, rustup MSVC, VS Build Tools C++ workload, WebView2) with the check commands, and the dev/lint/test commands.
- [ ] **Step 2:** AGENTS.md: the Notion draft, verbatim, plus the exact check commands from this plan.
- [ ] **Step 3:** LICENSE: MIT, `Copyright (c) 2026 Weerapat Phupiam`. SECURITY.md: report privately through GitHub Security Advisories, supported version is the latest `main`. CODEOWNERS: `* @patkam`.
- [ ] **Step 4:** `docs/verification/PV-01.md`: every command run in Tasks 1–5 with its result, the tool versions, and the real limits (CI not run until pushed; only Windows tested).
