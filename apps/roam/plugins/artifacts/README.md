# Artifacts

Manage session deliverables, internal creations, pinned files, and safe scratch cleanup inside a session.

## Verify macOS Trash

Run from `apps/roam` on macOS as a regular user. This opt-in test moves a generated file to the real
Trash, verifies its identity and contents, then returns it to the temporary fixture for cleanup. It also
checks that a stale fingerprint cannot move the file and that the neighboring file stays in place.

```sh
AMAZME_LIVE_TRASH=1 node --conditions=source --test plugins/artifacts/test/artifacts.test.ts
```
