# Contributing to compliance-primitives

Thanks for your interest in contributing. This repo is part of the **Drips
Wave Stellar Program**, and issues are labeled by complexity
(`complexity: trivial`, `complexity: medium`, `complexity: high`) so you can
pick something that matches how deep you want to go. Issues good for a first
contribution are also tagged `good first issue`.

For details on how issues are triaged, labeled, and prioritized, see
[GOVERNANCE.md](./GOVERNANCE.md).

## Workflow

1. **Fork** the repository and clone your fork.
2. **Branch** off `main` with a descriptive name, e.g. `add-jurisdiction-remove-fn`.
3. **Make your change**, keeping it scoped to the issue you're addressing.
   Each contract crate is meant to stay small, single-responsibility, and
   under ~300 lines — if a change grows a contract past that, consider
   whether it belongs in a new crate or `/examples` instead.
4. **Add tests.** Every public function needs coverage for its happy path
   and at least one failure/auth case. New functionality without tests
   won't be merged.
5. **If you've changed a `DataKey` enum or any other `#[contracttype]` used
   for storage in a contract with (or expected to gain) an `upgrade()`
   entrypoint**, read
   [`STORAGE_VERSIONING.md`](./STORAGE_VERSIONING.md) first — some
   storage-layout changes require a documented migration path before they
   can ship.
6. **If you've changed any public function signature or interface-related
   attribute on a contract, regenerate the docs interfaces:**
   ```sh
   ./scripts/regenerate-docs.sh
   ```
   This rebuilds all contracts to wasm and extracts each contract's Soroban
   XDR interface spec into `docs/interfaces/`.  Commit the updated files.
6. **If you've bumped the workspace version in `Cargo.toml`**, add a corresponding entry to `CHANGELOG.md`. CI enforces this via `./scripts/check-changelog.sh`, which ensures every version bump is accompanied by a changelog entry.

   `CHANGELOG.md` is organized **per contract**: each contract crate has its
   own `## <contract-name>` heading (e.g. `## allowlist-token`,
   `## policy-engine`), and entries go under the heading for the contract
   they affect. If your change touches more than one contract, add an entry
   under each affected heading. Changes that don't belong to a single
   contract (workspace tooling, CI, docs) go under the `## Workspace`
   heading.

   The per-contract sections are generated with
   [`git-cliff`](https://git-cliff.org/) from the commit history, scoped by
   the paths each contract owns (see `cliff.toml`). During the release
   process, maintainers run the changelog generation step, which
   regenerates each contract's section from the commits that touched that
   contract's crate. Contributors don't need to run `git-cliff`
   themselves — writing a clear, conventional commit message (e.g.
   `feat(allowlist-token): add get_admin view`) and adding a manual entry
   under the right heading is enough; the generated section will pick up
   the commit on the next release.

7. **Before submitting a PR, run:**
   ```sh
   make test
   make lint
   ```
   Both must pass locally — the same checks run in CI on every PR.

   In addition to per-PR CI, the scheduled
   [`scheduled-workspace.yml`](./.github/workflows/scheduled-workspace.yml)
   workflow runs `cargo check --workspace --all-targets` and
   `cargo test --workspace` against the tip of `main` every day, independent of
   any single PR. Two PRs can each pass CI in isolation and still fail to
   compose once merged; this job catches that. When it goes red it opens (or
   comments on) a tracking issue labelled `ci-main-red`, so a broken `main` is
   not left failing silently in Actions.
7. **If your change touches `contracts/multisig-admin` or
   `contracts/circuit-breaker`**, work through
   [`docs/admin-control-review-checklist.md`](./docs/admin-control-review-checklist.md)
   before opening the PR — these two contracts have a larger blast radius
   than the rest of the workspace, and the PR template will ask you to
   confirm you've done this.
8. **Open a pull request** against `main`, referencing the issue it closes
   (e.g. `Closes #12`). Describe what changed and why.

## Complexity labels and expected PR size

The complexity label on an issue is also a signal for how big the resulting
PR should be. Before you start, gut-check your planned change against the
issue's label:

- **`complexity: trivial`** — typically a single file, or a small
  documentation/test addition. No new public API surface. Example: adding an
  issue template, or a single focused unit test like the one requested in
  this same batch (`check()` returns true immediately after
  `remove_from_denylist`).
- **`complexity: medium`** — typically adds one new public function, or a
  new test category, to a single contract. Example: adding a `get_admin()`
  view function to `allowlist-token`, including happy-path and
  not-initialized test coverage.
- **`complexity: high`** — typically involves a design or threat-model
  writeup, changes that span multiple contracts, or new tooling/CI. Example:
  introducing a new cross-contract composition pattern or a new primitive
  crate.

If your planned PR looks a lot bigger (or smaller) than the label suggests,
that's worth flagging in the issue before you start — the label may be
wrong, or the issue may need to be split.

## Picking up an issue

Comment on the issue to let others know you're working on it. If you go
quiet for a while, don't worry — someone else may pick it up, and you're
welcome to jump back in on something else.

## Fuzz targets

This repo uses lightweight seeded-PRNG sequence fuzzers inside each
contract's `#[cfg(test)]` tree rather than a separate `cargo-fuzz`
workspace — see [`/fuzz/README.md`](./fuzz/README.md) for the full
rationale and the list of contracts already covered.

**Running the existing fuzz targets locally:**

```sh
# Short run (also covered by `cargo test` / CI), e.g. jurisdiction-flag
cargo test -p jurisdiction-flag fuzz_jurisdiction_set_get_sequences -- --nocapture

# Periodic longer campaign — run after non-trivial changes to the
# fuzzed functions, or as part of a release checklist
FUZZ_ITERATIONS=2000 FUZZ_OPS=64 \
  cargo test -p jurisdiction-flag fuzz_jurisdiction_set_get_sequences -- --nocapture
```

A failing run prints the failing `seed`, so the exact operation sequence
that triggered it is reproducible by re-running with that seed.

**Adding a new fuzz target for a contract:**

1. Add a `fuzz.rs` module to the contract crate (see
   `contracts/jurisdiction-flag/src/fuzz.rs` for the reference shape) and
   wire it in with `#[cfg(test)] mod fuzz;` in `lib.rs`.
2. Write a tiny xorshift-style PRNG (or reuse the pattern from an existing
   `fuzz.rs`) to generate a bounded sequence of random operations against
   the contract's public functions, using `soroban_sdk::testutils` to set
   up the `Env`, `mock_all_auths`, and generated `Address`es.
3. After each generated operation, assert the invariant(s) that must hold
   regardless of the operation sequence (e.g. "last write wins", "a
   read-only check's result is consistent with the underlying state").
4. Read iteration/operation counts from env vars (e.g. `FUZZ_ITERATIONS`,
   `FUZZ_OPS`) with small defaults so the target runs quickly under normal
   `cargo test` / CI, and print the seed on failure so a crash is
   reproducible.
5. Document the new target in [`/fuzz/README.md`](./fuzz/README.md):
   the harness location, the invariants it checks, and the short-run vs.
   longer-campaign commands.

**Interpreting a crash artifact:** since these are plain `#[test]` loops
rather than libFuzzer targets, a failure surfaces as a normal test
failure — there's no binary corpus file to inspect. Each iteration's
`seed` doubles as its loop index (`1..=FUZZ_ITERATIONS`) and is included
in every assertion message (e.g. `seed=57 addr=2: last-write-wins
mismatch`), so the run is already deterministic and reproducible: rerun
with `FUZZ_ITERATIONS` set to at least that seed and add a temporary
`if seed == 57 { std::eprintln!("{:?}", ...); }` (or similar) inside the
loop to print the operation sequence and state at the point of failure.

## Code style

- `#![no_std]` throughout; no `std`-only dependencies in contract crates.
- Public functions should have doc comments explaining behavior, especially
  auth requirements and failure conditions.
- Prefer returning `Result<T, Error>` with a `#[contracterror]` enum over
  panicking, except where `require_auth()`'s own panic behavior is the
  expected failure mode.
- Keep events auditable: if a function's outcome should be visible off-chain
  (e.g. a blocked transfer), don't put it behind a code path that would
  cause the whole invocation to revert — Soroban rolls back events emitted
  during any invocation that ultimately fails.
- **`#[contracttype]` enum variants must be unit or single-tuple — not
  named-field variants.** The pinned Soroban SDK version encodes enums as
  XDR tagged unions; named-field variants (`Foo { bar: T, baz: U }`) are
  not supported and will fail to compile. If a new enum variant needs more
  than one field, define a separate `#[contracttype]` struct for those
  fields and wrap it in a single-tuple variant — exactly the pattern used
  by `CheckKind::Jurisdiction(JurisdictionCheck { ... })` in
  `contracts/policy-engine`. Do not attempt to "simplify" these wrapper
  structs back into named-field variants without first verifying that the
  pinned SDK version supports them.

## Deprecating public contract functions

Public contract functions are part of the on-chain ABI: external contracts,
indexers, and user scripts call them directly, and a deployed contract cannot
be "un-deployed". Removing or changing a public function is therefore a
breaking change. Follow the policy below when a function is superseded by a
better one (for example, `transfer_admin` vs `propose_admin`).

### When to deprecate vs. remove

- **Deprecate** when a function still works but a preferred replacement
  exists, or when its semantics are being narrowed. Keep the old function
  callable and behaviourally compatible for the notice period.
- **Remove** only after the notice period has elapsed, and only in a release
  that is explicitly documented as breaking. Removal is never done in the same
  release that introduces the deprecation.
- **Never** silently change the signature, return type, or error set of an
  existing public function. That is a removal plus an addition, and must go
  through the deprecation flow.

### Notice period

- A deprecated function must remain available for **at least one full release
  cycle** after the release that marks it deprecated (i.e. deprecated in
  release `N`, earliest removal in release `N+1`).
- If the function is used by another contract in this workspace, or is part of
  an admin/ownership flow, keep it for **two release cycles** and note the
  extended window in the deprecation notice.
- The notice period starts when the deprecation ships in a tagged release, not
  when the PR merges.

### How to mark a deprecated function

1. **Doc comment** — add a `# Deprecated` section to the function's doc
   comment stating: what replaces it, since which version it is deprecated,
   and the earliest version in which it may be removed. Example:

   ```rust
   /// Transfers admin rights immediately.
   ///
   /// # Deprecated
   /// Since 0.4.0. Use [`propose_admin`] / [`accept_admin`] instead, which
   /// require the new admin to opt in. Scheduled for removal no earlier than
   /// 0.5.0.
   pub fn transfer_admin(env: Env, new_admin: Address) { /* ... */ }
   ```

2. **`#[deprecated]` attribute** — add `#[deprecated(since = "x.y.z", note = "...")]`
   on the Rust function where the toolchain allows it. Note that Soroban's
   `#[contractimpl]` macro generates the exported entrypoint from the Rust
   function; the attribute is for Rust callers and tooling, and the on-chain
   entrypoint must still be kept working. Verify the contract still builds and
   the generated interface spec is unchanged apart from doc text.
3. **CHANGELOG entry** — add an entry under the affected contract's heading in
   `CHANGELOG.md` (see the workflow section above) using a `deprecate(...)`
   conventional commit prefix, naming the replacement and the earliest removal
   version.
4. **Interface docs** — run `./scripts/regenerate-docs.sh` so
   `docs/interfaces/` reflects the updated doc comments.
5. **Tests** — keep the existing tests for the deprecated function passing.
   Do not delete them until the function is actually removed.

### Migration guidance

Every deprecation must ship with migration guidance:

- A short "before / after" snippet showing the old call and the replacement
  call, including any extra steps (e.g. the two-step accept flow).
- Any behavioural differences callers must handle (auth requirements, error
  codes, event changes, state written).
- An entry in [`docs/MIGRATION.md`](./docs/MIGRATION.md) describing the change
  and the versions involved, so downstream integrators have a single place to
  look.

### Worked example: `transfer_admin` → `propose_admin`

`transfer_admin` hands admin rights over in one step, which is a footgun: a
typo in the new admin address permanently locks the contract. `propose_admin`
(paired with `accept_admin`) requires the new admin to opt in.

1. **Release N (deprecation):**
   - Add `propose_admin` / `accept_admin` with tests.
   - Keep `transfer_admin` working exactly as before.
   - Add the `# Deprecated` doc section and `#[deprecated]` attribute to
     `transfer_admin`, pointing at `propose_admin`.
   - Add a `CHANGELOG.md` entry under the contract's heading:
     `deprecate(allowlist-token): transfer_admin in favour of propose_admin`.
   - Add a `docs/MIGRATION.md` section with the before/after snippet:

     ```rust
     // Before
     client.transfer_admin(&new_admin);

     // After
     client.propose_admin(&new_admin);
     client.accept_admin(); // called by new_admin
     ```

   - Regenerate `docs/interfaces/`.
2. **Release N+1 (earliest removal):**
   - Remove `transfer_admin`, its tests, and its interface entry.
   - Add a `CHANGELOG.md` entry noting the removal and the version it was
     deprecated in.
   - Update `docs/MIGRATION.md` to mark the old path as removed.

## Verifying reproducible builds

The contracts are intended to be reproducible builds — meaning the wasm binaries should be identical byte-for-byte when built in isolated environments. To verify this locally:

```sh
./scripts/verify-reproducible-builds.sh
```

This script builds each contract twice in isolated Docker containers and compares the resulting wasm binaries. All contracts should produce matching SHA256 hashes. Reproducible builds let external parties (issuers deploying these contracts) independently verify that the wasm they're using matches this repository's source.

## Questions

Open an issue with your question, or comment on the relevant existing issue.
