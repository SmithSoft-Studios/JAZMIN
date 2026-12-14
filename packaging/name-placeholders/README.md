# Name placeholders

Two empty packages that hold the name `jazmin` where a look-alike could otherwise be published before the real
package exists (see [docs/design/more-languages.md](../../docs/design/more-languages.md), decision 7, and #337):

| Folder | Registry | Name | Version |
|---|---|---|---|
| `pypi/` | PyPI (Python) | `jazmin` | 0.0.0 |
| `crates/jazmin/` | crates.io (Rust) | `jazmin` | 0.0.0 |

Each says plainly, in its description and its README, that it is a placeholder with nothing to use yet, and links to
the plan. Neither contains any code. Version 0.0.0 is used so that every real version number stays free.

**Only the owner publishes them**, with the workflow [reserve-names.yml](../../.github/workflows/reserve-names.yml).
A pull request that touches this folder only builds and checks both packages.

## Publishing (owner)

Both uploads run in the `registry-names` environment of this repository (Settings, Environments). Create it first
and add yourself as a required reviewer, so that every upload waits for your approval.

### PyPI: no key stored

1. On pypi.org: Your account, Publishing, "Add a new pending publisher" (GitHub):
   project name `jazmin`, owner `SmithSoft-Studios`, repository `JAZMIN`, workflow `reserve-names.yml`,
   environment `registry-names`.
2. On GitHub: Actions, "Reserve package names", Run workflow, branch `main`, registry `PyPI`. Approve the run.
3. Check https://pypi.org/project/jazmin/.

### crates.io: a key for one upload

crates.io can trust a workflow only for a crate that already exists, so the first upload needs a key.

1. On crates.io: Account Settings, API Tokens, New Token: scope "publish-new" only, the shortest expiry offered.
2. On GitHub: Settings, Environments, `registry-names`, add the secret `CARGO_REGISTRY_TOKEN` with that key.
3. Actions, "Reserve package names", Run workflow, branch `main`, registry `crates.io`. Approve the run.
4. Check https://crates.io/crates/jazmin, then **delete the secret and revoke the key on crates.io**.

Running the workflow again does no harm: a registry that already has the name is skipped.

## When the real packages come

The real Python package and Rust crate are published under these names with a higher version, and this folder and
the workflow are removed in the same change.
