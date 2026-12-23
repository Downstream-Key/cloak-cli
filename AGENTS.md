# For agents working on cloak-cli

This repository is public. No customer names, internal links or private email addresses in code, commits or pull requests. Commit with a `users.noreply.github.com` address.

The API it talks to is in the private `Downstream-Key/cloak` repository. A change that needs both goes live there first.

## Before a pull request

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The same runs on the pull request, on Linux, macOS and Windows.

## Releasing

1. In a pull request, raise `version` in `Cargo.toml` and run `cargo build`, which updates `Cargo.lock`. Merge it.
2. Tag the merge with the same number and push the tag:

   ```bash
   git fetch origin && git tag v0.1.2 origin/main && git push origin v0.1.2
   ```

`.github/workflows/release.yml` does the rest. It took 6 minutes for 0.1.1, but the Intel Mac build can wait longer for a machine:

| What | Where |
| --- | --- |
| Downloads for five systems, with checksums and attestations | [GitHub releases](https://github.com/Downstream-Key/cloak-cli/releases) |
| Homebrew formula | [homebrew-tap](https://github.com/Downstream-Key/homebrew-tap), pushed by `publish-homebrew.yml` |
| `@cloakapp/cli` | npm, by `publish-npm.yml` |
| `cloakapp.dev/install.sh` and `install.ps1` | Nothing to do: they lead to the newest release |

Check it:

```bash
gh run list --workflow release.yml --limit 1
npm view @cloakapp/cli version
```

If one job fails, `gh run rerun <id> --failed` is safe: publishing the same version again changes nothing. A version that's out can't be replaced. Fix it in a new one.

Merging without a tag releases nothing.

## Good to know

- `release.yml` is generated. Change `dist-workspace.toml` and run `dist generate` with the version of [dist](https://github.com/axodotdev/cargo-dist) named there.
- npm trusts this repository's `release.yml` by name, so there's no token. Renaming that file, or moving to self-hosted machines, breaks publishing.
- Homebrew uses a deploy key that can only write to homebrew-tap, in the secret `HOMEBREW_TAP_KEY`.
- `npm/run-cloak.js` replaces dist's launcher, which could fail to download and say nothing.
- Checks stay on GitHub's machines. Anyone can open a pull request here, and its code must not run on ours.
- People keep old versions for years, so don't count on everyone having the newest one.
