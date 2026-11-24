# Repository Audit and Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Audit the current WithType repository against its live Git state and executable entry points, remove only files and code proven to be obsolete or invalid, validate the resulting repository, and commit the cleanup.

**Architecture:** Treat the repository as four independently verifiable surfaces: runtime source under `src/` and `src-tauri/`, executable scripts and package metadata, tests and verification assets, and documentation/design artifacts. Use Git history, import/call references, package scripts, Rust module declarations, and fresh test/build output to classify candidates. Preserve active implementation and evidence that is still linked from current workflows.

**Tech Stack:** React 19, Vite, Node.js ESM tests, Tauri 2, Rust 2021, PowerShell, Git.

---

### Task 1: Establish the repository baseline

**Files:**
- Read: `AGENTS.md`, `README.md`, `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
- Read: `.gitignore`, `.github/workflows/build-windows.yml`, `scripts/`
- Record: `docs/superpowers/plans/2026-11-24-repository-audit-cleanup.md`

- [ ] **Step 1: Confirm the authenticated remote and current branch**

Run:

```powershell
git fetch --verbose origin --prune
git status --short --branch
git rev-parse HEAD
git rev-parse origin/codex/processing-windows-20261019
git rev-parse origin/main
```

Expected evidence: the current branch and its remote tracking branch resolve to the same commit, and the working tree inventory is captured before edits.

- [ ] **Step 2: Run the existing JavaScript test suite before cleanup**

Run:

```powershell
npm test
```

Expected evidence: record the exit code and the complete test summary as the pre-cleanup baseline.

- [ ] **Step 3: Run the Rust test baseline without changing release artifacts**

Run:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
```

Expected evidence: record the exit code, skipped tests, and any platform-specific limitations.

### Task 2: Audit active code and executable entry points

**Files:**
- Read: `src/`, `src-tauri/src/`, `tests/`, `scripts/`, `src-tauri/Cargo.toml`
- Modify only when a candidate is proven obsolete: the exact source, test, or script file identified by the audit

- [ ] **Step 1: Build the code reference inventory**

Use GitNexus for symbol and process discovery, then use `rg` only for string literals, configuration values, scripts, and non-code files. Record candidates that have no import, module declaration, package script, workflow reference, or test reference.

- [ ] **Step 2: Inspect every orphan candidate before removal**

For each candidate, verify its Git history and search for dynamic references, documentation links, build-resource references, and platform-specific entry points. Keep any file whose use is established by a current command, Rust module declaration, Tauri resource, test harness, or release workflow.

- [ ] **Step 3: Remove only proven-dead implementation or test code**

Delete or simplify the smallest confirmed obsolete unit. Update direct references and add or adjust a focused test only when the cleanup changes an executable behavior.

### Task 3: Audit documentation, design artifacts, and generated evidence

**Files:**
- Read: `README.md`, `docs/`, `recovery/`, `reflection.md`, `research.md`, `project.json`
- Modify: documentation files whose commands, paths, product states, or feature descriptions are contradicted by current source
- Delete: generated artifacts or historical duplicates only when no current document, script, workflow, test, or release process references them

- [ ] **Step 1: Find stale paths, commands, product names, and branch references**

Search for old worktree paths, obsolete package commands, deprecated shortcut names, stale Typefree/Typefree-Windows references, and files that no longer exist.

- [ ] **Step 2: Classify historical evidence separately from active documentation**

Keep evidence that is linked from current acceptance or release records. Remove duplicate or abandoned generated artifacts only after checking references and Git history.

- [ ] **Step 3: Update active documentation to match current entry points**

Use current `package.json` scripts, Tauri configuration, and release scripts as the source of truth. Preserve factual historical records in their dated evidence directories.

### Task 4: Validate the cleanup

**Files:**
- Read: all changed files
- Modify: only files required to repair validation failures introduced by cleanup

- [ ] **Step 1: Run the focused tests for changed runtime areas**

Run the relevant test files selected from the changed source paths, including delivery, pipeline, overlay, settings migration, and voice-ask coverage when those areas remain modified.

- [ ] **Step 2: Run the complete JavaScript test suite**

Run:

```powershell
npm test
```

Expected evidence: exit code `0` and a complete passing summary.

- [ ] **Step 3: Run Rust tests and the frontend build**

Run:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
npm run build
npm run verify:appearance
```

Expected evidence: each command exits with `0`, or the final report names the environment-specific blocker with its exact output.

- [ ] **Step 4: Inspect the final diff and repository state**

Run:

```powershell
git diff --check
git status --short
git diff --stat
```

Expected evidence: no accidental secrets, generated release directories, unrelated file deletions, or unresolved references remain.

### Task 5: Commit the audited repository

**Files:**
- Stage: all reviewed changes that belong to this audit and cleanup
- Commit: Git history only

- [ ] **Step 1: Review staged paths and sensitive files**

Run:

```powershell
git add -A
git diff --cached --name-status
git diff --cached --check
```

Confirm that private model profiles, user data, build caches, and unrelated work are excluded.

- [ ] **Step 2: Create the cleanup commit**

Run:

```powershell
git commit -m "chore: audit and clean repository"
```

- [ ] **Step 3: Verify the committed state and remote alignment**

Run:

```powershell
git status --short --branch
git show --stat --oneline HEAD
git rev-parse HEAD
```

Expected evidence: the commit exists, the working tree is clean for the committed scope, and the final report states whether the commit has been pushed.
