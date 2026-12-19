---
name: release
description: Cut a wartui release — the release PR and its version bump, the `vX.Y.Z-rc.N` dry run and its bench check, the final tag and the generated release notes. Use before bumping the workspace version for a release, pushing a `v*` tag, or publishing or fixing a release and its notes.
---

# Releasing

AGENTS.md § "Releasing" says what a pushed `v*` tag builds. The steps:

1. The release PR bumps `[workspace.package] version` in the root `Cargo.toml`, and `cargo check`
   updates `Cargo.lock` to match. `wartui-proto` keeps a version of its own, not the workspace's:
   the firmware lockfiles pin it, and a bump would break their `--locked` release builds. Label
   the PR `skip-changelog`. The lock's change runs the phone workflows on it.
2. Before pushing `vX.Y.Z-rc.N`, check that `main`'s CI, Bindings and Android app included, is
   green on the commit being tagged. A cancelled run counts as not green; dispatch another with
   `gh workflow run <file> --ref main`. Then push `vX.Y.Z-rc.N` for a dry run, which
   publishes a pre-release: a draft's assets are not served at the URL a release binary fetches
   from. On the bench, check that the rc binary's `flash-nodes`, `update-nodes` and
   `update-device` fetch the rc's own assets. The rc stays as a pre-release: it is history, and
   `verify` skips `*-*` tags when it finds the previous release, so a kept rc is never a final
   release's base.
3. Push `vX.Y.Z`, review the draft and publish it.

A final release's notes are generated from the PRs merged since the previous final release,
grouped by label into the categories `.github/release.yml` sets. Each PR has at most one area
label, which `tools/ci/area.py` gives it from the lines each area changed
(`.github/workflows/labeler.yml`). The release job generates the notes when it runs, so fix a PR's
labels before pushing the tag:

- `tools/ci/area.py since <previous tag>` prints the grouping the notes will get, and `--apply`
  relabels any PR whose area is out of date, such as one merged before a rule changed.
- To file a PR by hand, set its area label and add `area-manual`, which the script then leaves
  alone.
- The labeler skips fork and Dependabot PRs, so label a fork PR's area by hand. A PR with no area
  and no `dependencies`, `documentation` or `tooling` label lands under Other changes.

The release PR itself carries `skip-changelog`.

The node and bridge versions are bumped by the PRs that change them, never at release time. The
workflow's `verify` job fails a release when anything the node image builds from
(`firmware/node`, `firmware/common`, `crates/wartui-proto`) changed since the previous release and
the node version is not higher, and warns the same way for the bridge. Markdown files do not
count.

The asset names `release.yml` uploads are held in step with the code that fetches them
(`.claude/rules/updates.md`).
