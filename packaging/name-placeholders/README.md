# Name placeholder

An empty package that holds the name `jazmin` where a look-alike could otherwise be published before the real
package exists (see [docs/design/more-languages.md](../../docs/design/more-languages.md), decision 7, and #337):

| Folder | Registry | Name | Version |
|---|---|---|---|
| `crates/jazmin/` | crates.io (Rust) | `jazmin` | 0.0.0 |

It says plainly, in its description and its README, that it is a placeholder with nothing to use yet, and links to
the plan. It contains no code. Version 0.0.0 is used so that every real version number stays free.

PyPI had a placeholder too (`jazmin` 0.0.0). The real Python package replaced it with version 0.1.0, and its
folder and upload job were removed.

**Only the owner publishes it**, with the workflow [reserve-names.yml](../../.github/workflows/reserve-names.yml).
A pull request that touches this folder only builds and checks the package.

## Publishing (owner)

The upload runs in the `registry-names` environment of this repository (Settings, Environments), with the owner as
a required reviewer, so that it waits for approval.

### crates.io: a key for one upload

crates.io can trust a workflow only for a crate that already exists, so the first upload needs a key.

1. On crates.io: Account Settings, API Tokens, New Token: scope "publish-new" only, the shortest expiry offered.
2. On GitHub: Settings, Environments, `registry-names`, add the secret `CARGO_REGISTRY_TOKEN` with that key.
3. Actions, "Reserve package names", Run workflow, branch `main`, registry `crates.io`. Approve the run.
4. Check https://crates.io/crates/jazmin, then **delete the secret and revoke the key on crates.io**.

Running the workflow again does no harm: if crates.io already has the name, nothing is published.

## When the real crate comes

The real Rust crate is published under this name with a higher version, and this folder and the workflow are
removed in the same change.
