# Contributing to ZoneCode

Use the [source build instructions](README.md#build-from-source) with the pinned toolchain and both lockfiles. Work on a branch in a complete checkout. The public base commit alone may not yet contain the application. An issue report, documentation fix or reproducible test is welcome even without a native build.

## Keep changes local and reviewable

- Describe the user-visible problem, affected platform, expected result and smallest reproducible example. Use invented project names and disposable files. For an issue involving private information, contact the maintainer privately rather than attaching a real project or dump.
- Keep desktop code here. `src/` contains the shell, settings and TypeScript bridge. `src-tauri/src/` owns native commands, storage and process lifetimes. `packages/chat-protocol/` contains shared contracts and `packages/chat-ui/` contains the renderer. Do not depend on an adjacent checkout, modify an installed extension or use a production controller to test a change.
- Preserve project and area identity through delayed events, cancellation, restart and archive. A missing acknowledgement must not resend a task. Do not enable remote registration or dispatch while the [ownership check](docs/verification/m5-2.md) fails.
- Keep credentials in the OS vault. Never include real account details, prompts, histories, logs, local paths, images, keys, backups, signed binaries or private configuration in patches, fixtures or screenshots. Inspect the actual diff and untracked file list, not just `.gitignore`.
- Keep compatibility changes explicit. Provide a synthetic old-format fixture and test interruption, recovery and rejection of unknown future formats. Configuration restore must not roll back the queue.
- Reuse adjacent controls and layout. Update all seven locales. Check keyboard focus, hover, loading, error, retry and cancellation in a local browser. Compare the changed view with the reference view at normal and 320 px widths, including long translations, large text and both themes. Record what actually happened.

## Version and changelog

For each completed batch of changes, increment the patch version once unless the maintainer specifies another version. Do not increment again for retesting or rebuilding the same changes. Update `package.json`, both root version fields in `package-lock.json`, `src-tauri/Cargo.toml` and only the `zonecode` package in `src-tauri/Cargo.lock` together. Tauri inherits the Cargo version. Leave dependency and data-format versions alone.

Prepend a dated entry to [CHANGELOG.md](CHANGELOG.md) in the form `## X.Y.Z — YYYY-MM-DD — unreleased internal test build`. Describe user-visible changes and any upgrade steps; keep earlier entries intact. Refresh the seven localized summaries in Settings → About for user-facing changes. Run `npm run version:check` before handoff. The build runs this offline check too. A new version number does not authorize a tag, package, push or release.

## Verify a change

With the pinned dependencies, Rust caches and both browsers already available, use `npm run verify` for the [offline, non-packaging gates](docs/verification-ci.md). Preview the steps with `npm run verify -- --plan`. Stop if a prerequisite is missing; the verifier does not provision it. The manual setup and individual checks below are separate from that offline run:

```sh
npm ci
npm run typecheck
npm run typecheck:chat
npm test
npm run test:protocol
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked -- --test-threads=2
npx playwright install chromium webkit
npm run test:e2e -- --workers=3
```

Use `npm run check` for the ordered checks including the host build, and `npm run package:audit` for the resulting test bundle. For a smaller change, start with the [focused suites](README.md#checks), for example `npm run test:e2e -- releases.spec.ts build.spec.ts`. Browser fixtures do not verify OS dialogs, notification delivery, signing or clean installation. Use disposable OS accounts or snapshots for native testing. The CLI, controller and GUI probes are opt-in. Do not install over someone’s working app or use real saved settings.

When changing dependencies, review the source, checksum and license, update the corresponding lockfile, regenerate [third-party notices](DISTRIBUTION.md#third-party-notices) and review the diff. Keep the original copyright and license for adapted code. Do not add unpinned downloads, post-install release actions or credentials to the build.

## Submit a focused change

Include rationale, the relevant test or fixture, OS and architecture, exact commands, pass/fail/skip counts and anything not tested. For UI changes include sanitized before/after evidence and name the reference view. For packaging work include the reviewed input revision, lockfile hashes, manifest, signature assessment and known limits, **not** installers or raw test output. Update [version notes](CHANGELOG.md) for user-visible changes. Keep independent changes separate and avoid unrelated reformatting.

Contributions should be your own work or properly attributed material you have permission to contribute under the [project license](LICENSE). A contribution is not authorization to publish binaries, submit to a store, sign a release or change a production service.
