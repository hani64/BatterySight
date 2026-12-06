## Why

<!-- The problem this solves; link the issue. -->

## What changed

## Verification

<!-- Commands you ran, and the hardware you tested on: device, connection (receiver, Bluetooth, cable), Windows build. -->

## Checklist

- [ ] One change; unrelated fixes go in their own PR.
- [ ] The checks in CONTRIBUTING.md pass locally.
- [ ] Tests cover what could regress; an engine change comes with a replay test.
- [ ] Zero comments in code/catalog/script files; centralized docs (`docs/`, including `docs/safety.md` for `unsafe` changes) updated.
- [ ] README updated for anything a user sees (and `assets/screenshots/` regenerated if UI layout or menu items changed).
- [ ] Dependency changes checked against `deny.toml` (`cargo deny check advisories bans licenses sources`).
- [ ] No personal data: no user names or local paths.
- [ ] Catalog entries carry a `status` and a `source` with the evidence that status needs.
- [ ] I understand and take responsibility for every line, including AI-assisted code.
- [ ] No AI co-author trailers in my commits.
