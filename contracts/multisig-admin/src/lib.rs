//! `multisig-admin` is a `#![no_std]` Soroban contract that implements
//! **M-of-N multisig authorization** using Soroban's custom-account
//! (`CustomAccountInterface`) pattern.
//!
//! ## Purpose
//!
//! Single-admin control is a known operational and security liability. This
//! contract can be set as the `admin` (or `issuer`) address of any of the
//! three compliance primitives — `allowlist-token`, `denylist-gate`,
//! `jurisdiction-flag` — because those contracts accept any `Address` as
//! their admin, and Soroban's auth model satisfies `require_auth()` for a
//! contract address by invoking `__check_auth` on that contract. No changes
//! to the primitives are needed.
//!
//! ## Tradeoff vs. #26 (built-in multisig)
//!
//! | Aspect | This contract (standalone) | #26 (built-in) |
//! |---|---|---|
//! | Primitive changes needed | None | Each primitive modified |
//! | Reusability | Shared across all three primitives | Per-primitive |
//! | Deployment | Extra contract to deploy | None |
//! | Upgrade path | Swap admin address | Redeploy primitive |
//! | Auth overhead | One cross-contract call per admin op | Inline |
//!
//! **When to use this contract**: you want a single multisig policy to govern
//! multiple deployed primitives, or you don't control the primitive's source
//! and cannot add built-in multisig. **When to use #26's approach**: you want
//! the tightest possible integration with a single primitive and don't mind
//! modifying it; one fewer deployment step.
//!
//! ## How `__check_auth` is invoked
//!
//! When any primitive calls `admin.require_auth()` and `admin` is the address
//! of this contract, the Soroban host calls
//! `MultisigAdmin::__check_auth(env, payload, signatures, context)`. The
//! `signatures` value is the `Vec<Address>` of approving signers provided by
//! the invoker. If at least `threshold` of those addresses are in the stored
//! signer set, authorization succeeds; otherwise it is rejected.
//!
//! ## Signer-set management
//!
//! `add_signer`, `remove_signer`, and `update_threshold` themselves go
//! through the multisig: they call `env.current_contract_address().require_auth()`
//! which re-enters `__check_auth`, ensuring no single signer can unilaterally
//! change the policy.
//!
//! ## Who calls this contract
//!
//! There are three distinct kinds of caller, and each touches a different
//! part of the surface:
//!
//! - **The deployer / issuer operations team** calls [`MultisigAdmin::initialize`]
//!   exactly once with the initial signer set and threshold. After that the
//!   deployer has no special privileges — every later change goes through
//!   the multisig itself.
//! - **The Soroban host** calls `__check_auth` on behalf of any contract
//!   that runs `admin.require_auth()` where `admin` is this contract's
//!   address. Signers never call `__check_auth` directly; they sign the
//!   authorization entry for the outer operation (e.g. `denylist-gate.add_to_denylist`)
//!   and the submitter attaches the list of approving signer addresses as the
//!   `signatures` value.
//! - **Individual signers** call `propose`, `approve`, and `execute` to
//!   coordinate an off-chain-visible approval trail before submitting the
//!   final transaction, and collectively (via `__check_auth`) call
//!   `add_signer`, `remove_signer`, `update_threshold`, `pause`, and
//!   `unpause` to govern this contract's own configuration.
//!
//! Read-only accessors (`get_signers`, `get_threshold`, `get_proposal`,
//! `get_proposal_eta`, `get_execution_delay`, `get_signer_weight`,
//! `get_total_weight`, `is_paused`) may be called by anyone, including
//! off-chain tooling such as `tools/indexer` and other contracts deciding
//! whether to trust this contract as an admin.
//!
//! ## View function naming
//!
//! Per the workspace convention documented in `CONTRIBUTING.md` (#987), every
//! read-only accessor is prefixed with `get_` (e.g. `get_threshold`,
//! `get_signers`). The only exception is boolean predicates, which use the
//! `is_` prefix (`is_paused`). Mutating entrypoints never take a `get_` prefix.
//!
//! ## Composition with the other contracts in this repo
//!
//! This contract never calls the other contracts itself — composition is
//! entirely by *address*: you pass this contract's ID wherever another
//! contract asks for an admin/issuer `Address`, and Soroban's auth framework
//! routes the `require_auth()` back here.
//!
//! | Contract | Role this contract plays | Operations it gates |
//! |---|---|---|
//! | `allowlist-token` | `admin` | allowlist add/remove, timelocked upgrade |
//! | `denylist-gate` | `admin` | denylist add/remove, timelocked upgrade |
//! | `jurisdiction-flag` | `issuer` | setting/clearing jurisdiction flags, upgrade |
//! | `policy-engine` | `admin` | registering/removing checks, combine op |
//! | `compliance-aggregator` | `admin` | wiring gate/flag/breaker addresses, pause |
//! | `circuit-breaker` | `admin` | `freeze` / `unfreeze` (emergency stop) |
//! | `audit-log` | `admin` | audit-log administration |
//! | `pausable` (shared crate) | — | used *internally* here to back `pause`/`unpause` |
//!
//! Typical deployment: deploy `multisig-admin` first, initialize it with the
//! operations team's signer keys, then initialize each primitive with the
//! multisig's contract ID as its admin. One multisig can govern every
//! primitive in a deployment, giving a single auditable M-of-N policy. A
//! common pattern is to pair it with `audit-log` (record proposal creation,
//! approvals, and execution — see the `multisig-audit-trail` example) and to
//! make it the admin of `circuit-breaker` so that an emergency freeze still
//! requires quorum.
//!
//! ## Storage and TTL policy
//!
//! All state (signer set, threshold, pending proposals, next proposal ID,
//! pause flag) lives in **instance storage**, which shares a single TTL with
//! the contract instance entry. Every write path calls
//! `extend_instance_ttl`, which extends that TTL to
//! [`INSTANCE_TTL_EXTEND_TO`] ledgers (~30 days at ~5s/ledger) whenever the
//! remaining TTL has fallen below [`INSTANCE_TTL_THRESHOLD`] ledgers
//! (~1 day). A multisig that is written to at least once a month therefore
//! never becomes archived; one that sits idle longer must be restored (e.g.
//! `stellar contract restore`) before its admin powers can be exercised,
//! otherwise every governed primitive's `require_auth()` would fail.
//!
//! ## Upgradeability
//!
//! `upgrade(new_wasm_hash)` moves the contract's code to a new WASM hash via
//! `env.deployer().update_current_contract_wasm`, following the same
//! admin-gated pattern as `jurisdiction-flag::upgrade` and the
//! `policy-engine::propose_upgrade` / `commit_upgrade` / `cancel_upgrade` flow.
//! Because this contract *is* the admin, the gate is
//! `env.current_contract_address().require_auth()` — the upgrade must be
//! approved by the current M-of-N signer threshold through `__check_auth`,
//! exactly like `add_signer` / `update_threshold`.
//!
//! The WASM swap does not touch storage: the signer set, threshold, pending
//! proposals and the next proposal ID are all preserved, and the contract
//! address is unchanged, so every primitive that uses this contract as its
//! admin keeps working without reconfiguration. An `Upgraded` event carrying
//! the new WASM hash is emitted for auditability. If a future version changes
//! the storage layout it must ship a migration entrypoint, per
//! `STORAGE_VERSIONING.md`.
//!
//! ## Execution delay and ETA semantics
//!
//! An optional execution delay (in **ledgers**) can be configured with
//! `set_execution_delay`. When a proposal's approval weight first reaches the
//! threshold, its `eta` is set to `current_ledger + delay`. `execute` rejects
//! the proposal with `TimelockNotMet` while `current_ledger < eta`. See
//! `DESIGN_MULTISIG_ADMIN.md` for the full semantics, including zero-delay
//! and already-elapsed-ETA edge cases.
#![no_std]

use soroban_sdk::{contract, contractimpl, contractmeta};

mod auth;
mod events;
mod execution;
mod proposals;
mod signers;
mod storage;
mod types;

pub use events::{
    AuthOk, ContractPausedEvent, ContractUnpausedEvent, ExecutionDelaySet, MigratedToWeighted,
    ProposalApproved, ProposalCancelled, ProposalCreated, ProposalExecuted, ProposalUnapproved,
    SignerAdded, SignerRemoved, SignerWeightSet, ThresholdSet, Upgraded,
};
pub use storage::{
    extend_instance_ttl, open_proposals, remove_open_proposal, INSTANCE_TTL_EXTEND_TO,
    INSTANCE_TTL_THRESHOLD,
};
pub use types::{DataKey, Error, Proposal};

// Embed crate version and repository URL in the deployed WASM so operators
// can identify which release is live on-chain.
contractmeta!(key = "version", val = env!("CARGO_PKG_VERSION"));
contractmeta!(key = "source", val = env!("CARGO_PKG_REPOSITORY"));

// ---------------------------------------------------------------------------
// Contract
// ---------------------------------------------------------------------------

#[contract]
pub struct MultisigAdmin;

#[contractimpl]
impl MultisigAdmin {
    // -----------------------------------------------------------------------
    // Lifecycle
    // -----------------------------------------------------------------------

    /// One-time setup. `signers` is the initial signer set; `threshold` is
    /// the minimum number of valid signatures required (`1 <= threshold <=
    /// signers.len()`).
    pub fn initialize(
        env: soroban_sdk::Env,
        signers: soroban_sdk::Vec<soroban_sdk::Address>,
        threshold: u32,
    ) -> Result<(), Error> {
        signers::initialize(env, signers, threshold)
    }

    /// One-time setup with custom signer weights. `signers` is the initial signer set;
    /// `weights` is the corresponding weight for each signer; `threshold` is the minimum
    /// total weight required to authorize.
    pub fn initialize_with_weights(
        env: soroban_sdk::Env,
        signers: soroban_sdk::Vec<soroban_sdk::Address>,
        weights: soroban_sdk::Vec<u32>,
        threshold: u32,
    ) -> Result<(), Error> {
        signers::initialize_with_weights(env, signers, weights, threshold)
    }

    /// Set an execution delay (in ledgers) between reaching threshold and execution.
    /// Requires current multisig threshold.
    ///
    /// # Semantics
    ///
    /// The delay is measured in **ledger sequences**, not wall-clock time
    /// (at ~5s per ledger, `delay = 17_280` is roughly one day). It is
    /// applied at the moment a proposal's approval weight first reaches the
    /// threshold: `approve` records `eta = current_ledger + delay` on the
    /// proposal. The delay is *not* retroactive — changing it only affects
    /// proposals that reach threshold after the change; proposals that
    /// already have an `eta` keep the value computed when they crossed the
    /// threshold.
    ///
    /// A `delay` of `0` disables the timelock: `eta` is set to the ledger in
    /// which the threshold was reached, so `execute` is immediately allowed
    /// in that same ledger (or any later one). If a signer later revokes an
    /// approval and the proposal drops below threshold, `eta` is reset to
    /// `0` and recomputed from scratch when the threshold is reached again.
    ///
    /// Requires the current multisig threshold (the call goes through
    /// `__check_auth`). Emits [`ExecutionDelaySet`].
    pub fn set_execution_delay(env: soroban_sdk::Env, delay: u32) -> Result<(), Error> {
        execution::set_execution_delay(env, delay)
    }

    /// Return the execution delay (in ledgers), or 0 if none is configured.
    ///
    /// See [`MultisigAdmin::set_execution_delay`] for how the delay is
    /// applied to proposals and [`MultisigAdmin::get_proposal_eta`] for how
    /// the resulting ETA is computed.
    pub fn get_execution_delay(env: soroban_sdk::Env) -> u32 {
        execution::get_execution_delay(env)
    }

    /// Set the weight of a specific signer. Requires current multisig threshold.
    pub fn set_signer_weight(
        env: soroban_sdk::Env,
        signer: soroban_sdk::Address,
        weight: u32,
    ) -> Result<(), Error> {
        signers::set_signer_weight(env, signer, weight)
    }

    /// Returns the weight of a specific signer (defaults to 1 if signer is in set, 0 if not).
    pub fn get_signer_weight(env: soroban_sdk::Env, signer: soroban_sdk::Address) -> u32 {
        signers::get_signer_weight(env, signer)
    }

    /// Returns the total weight of all signers in the current signer set.
    pub fn get_total_weight(env: soroban_sdk::Env) -> u32 {
        signers::get_total_weight(env)
    }

    /// Explicitly migrates existing equal-weighted signers by writing weight 1 for each signer.
    /// Requires current multisig threshold.
    pub fn migrate_to_weighted(env: soroban_sdk::Env) -> Result<(), Error> {
        signers::migrate_to_weighted(env)
    }

    /// Pause the contract to prevent new proposals/approvals. Requires multisig threshold.
    pub fn pause(env: soroban_sdk::Env) -> Result<(), Error> {
        signers::pause(env)
    }

    /// Resume operations after a pause. Requires multisig threshold.
    pub fn unpause(env: soroban_sdk::Env) -> Result<(), Error> {
        signers::unpause(env)
    }

    /// Check if the contract is currently paused.
    pub fn is_paused(env: soroban_sdk::Env) -> bool {
        signers::is_paused(env)
    }

    /// Upgrade the contract WASM to `new_wasm_hash`. Requires the current
    /// M-of-N threshold (the call goes through `__check_auth`).
    ///
    /// All storage — signers, threshold and proposals — is preserved across
    /// the upgrade and the contract address does not change. The new WASM
    /// must already be uploaded to the network.
    pub fn upgrade(
        env: soroban_sdk::Env,
        new_wasm_hash: soroban_sdk::BytesN<32>,
    ) -> Result<(), Error> {
        signers::upgrade(env, new_wasm_hash)
    }

    // -----------------------------------------------------------------------
    // Signer-set management (all require the current multisig threshold)
    // -----------------------------------------------------------------------

    /// Add `new_signer` to the signer set. Requires the current M-of-N
    /// threshold to be met (the call goes through `__check_auth`).
    pub fn add_signer(
        env: soroban_sdk::Env,
        new_signer: soroban_sdk::Address,
    ) -> Result<(), Error> {
        signers::add_signer(env, new_signer)
    }

    /// Remove `signer` from the signer set. Requires the current M-of-N
    /// threshold. The resulting signer weight must still be >= threshold.
    pub fn remove_signer(
        env: soroban_sdk::Env,
        signer: soroban_sdk::Address,
    ) -> Result<(), Error> {
        signers::remove_signer(env, signer)
    }

    /// Update the signing threshold. Requires the current M-of-N threshold.
    pub fn update_threshold(env: soroban_sdk::Env, threshold: u32) -> Result<(), Error> {
        signers::update_threshold(env, threshold)
    }

    // -----------------------------------------------------------------------
    // Read-only accessors
    // -----------------------------------------------------------------------

    /// Returns the currently configured signer set together with the
    /// signing threshold, as `(signers, threshold)`. Used by off-chain
    /// tooling (e.g. the indexer) and by other contracts deciding whether to
    /// trust this contract as an admin.
    pub fn get_signers(
        env: soroban_sdk::Env,
    ) -> (soroban_sdk::Vec<soroban_sdk::Address>, u32) {
        signers::get_signers(env)
    }

    pub fn get_threshold(env: soroban_sdk::Env) -> u32 {
        signers::get_threshold(env)
    }

    // -----------------------------------------------------------------------
    // Proposal workflow
    // -----------------------------------------------------------------------

    /// Create a new proposal with the given payload. Returns the proposal ID.
    /// The proposal expires at `expiry_ledger`.
    ///
    /// Emits `ProposalCreated { id, expiry, payload_hash }`.
    ///
    /// # Example
    ///
    /// ```ignore
    /// // `multisig` is a `MultisigAdminClient`; signers approve until the threshold is met.
    /// let id = multisig.propose(&payload, &expiry_ledger);
    /// multisig.approve(&id, &signer_a);
    /// multisig.approve(&id, &signer_b);
    /// multisig.execute(&id);
    /// ```
    pub fn propose(
        env: soroban_sdk::Env,
        payload: soroban_sdk::Bytes,
        expiry_ledger: u32,
    ) -> Result<u64, Error> {
        proposals::propose(env, payload, expiry_ledger)
    }

    /// Create a proposal carrying an optional hash of a human-readable
    /// description, so signers reviewing opaque payload bytes in a wallet can
    /// tell what they are approving (#803).
    pub fn propose_with_description(
        env: soroban_sdk::Env,
        payload: soroban_sdk::Bytes,
        expiry_ledger: u32,
        description_hash: Option<soroban_sdk::BytesN<32>>,
    ) -> Result<u64, Error> {
        proposals::propose_with_description(env, payload, expiry_ledger, description_hash)
    }

    /// Approve a proposal. The approver must be a valid signer. A signer can
    /// only approve once. Returns true if the proposal now has enough approvals
    /// to execute.
    ///
    /// Emits `ProposalApproved { id, signer, approvals }`.
    pub fn approve(
        env: soroban_sdk::Env,
        proposal_id: u64,
        approver: soroban_sdk::Address,
    ) -> Result<bool, Error> {
        proposals::approve(env, proposal_id, approver)
    }

    /// Revoke a signer's earlier approval on a pending proposal.
    /// Emits `ProposalUnapproved { id, signer, approvals }`.
    pub fn unapprove(
        env: soroban_sdk::Env,
        signer: soroban_sdk::Address,
        proposal_id: u64,
    ) -> Result<bool, Error> {
        proposals::unapprove(env, signer, proposal_id)
    }

    /// Cancel a pending proposal. May be called by any valid signer.
    /// Emits `ProposalCancelled { id, signer }`.
    pub fn cancel(
        env: soroban_sdk::Env,
        signer: soroban_sdk::Address,
        proposal_id: u64,
    ) -> Result<(), Error> {
        proposals::cancel(env, signer, proposal_id)
    }

    /// Execute a proposal. Requires that it has at least `threshold` weight,
    /// has not expired, and any configured execution delay has elapsed.
    pub fn execute(env: soroban_sdk::Env, proposal_id: u64) -> Result<(), Error> {
        execution::execute(env, proposal_id)
    }

    /// Cancel a pending proposal. Only a current signer may cancel, and the
    /// proposal is removed from both storage and the open-proposal index (#802).
    pub fn cancel_proposal(
        env: soroban_sdk::Env,
        proposal_id: u64,
        signer: soroban_sdk::Address,
    ) -> Result<(), Error> {
        proposals::cancel_proposal(env, proposal_id, signer)
    }

    /// List open proposal IDs, skipping expired ones and pruning their state.
    ///
    /// `start` is an index into the open list and `limit` bounds the page so a
    /// caller cannot be forced to decode an unbounded vector (#802).
    pub fn list_proposals(
        env: soroban_sdk::Env,
        start: u32,
        limit: u32,
    ) -> soroban_sdk::Vec<u64> {
        proposals::list_proposals(env, start, limit)
    }

    /// Get the details of a proposal (payload, expiry, current approvals).
    #[must_use]
    pub fn get_proposal(
        env: soroban_sdk::Env,
        proposal_id: u64,
    ) -> Result<
        (
            soroban_sdk::Bytes,
            u32,
            soroban_sdk::Vec<soroban_sdk::Address>,
            Option<soroban_sdk::BytesN<32>>,
        ),
        Error,
    > {
        proposals::get_proposal(env, proposal_id)
    }

    /// Return the execution timelock ETA ledger sequence for a proposal
    /// (`0` if the proposal is not currently timelocked).
    ///
    /// # ETA calculation
    ///
    /// The ETA is a **ledger sequence**, not a Unix timestamp. It is computed
    /// exactly once, at the moment a proposal's approval weight first reaches
    /// the configured threshold:
    ///
    /// ```text
    /// eta = ledger_sequence_at_threshold_reached + execution_delay
    /// ```
    ///
    /// where `execution_delay` is the value returned by
    /// [`MultisigAdmin::get_execution_delay`] at that moment. Approvals added
    /// after the threshold is reached do not move the ETA, and changing the
    /// execution delay afterwards does not retroactively alter it.
    ///
    /// # Edge cases
    ///
    /// - **Threshold not yet reached**: returns `0`. `execute` treats `0` as
    ///   "no timelock" and only checks the threshold and expiry.
    /// - **Zero delay configured**: `eta` is set to the ledger in which the
    ///   threshold was reached, so `execute` is allowed immediately (in that
    ///   same ledger or any later one).
    /// - **Approval revoked below threshold**: `unapprove` resets `eta` to
    ///   `0`; it is recomputed from the new threshold-crossing ledger if the
    ///   threshold is reached again.
    /// - **ETA already in the past**: once `current_ledger >= eta` the
    ///   timelock is satisfied and `execute` proceeds (subject to expiry and
    ///   threshold). The stored `eta` is not cleared, so this accessor keeps
    ///   returning the original value until the proposal is executed,
    ///   cancelled, or expires.
    /// - **Proposal expired before the ETA**: `execute` returns
    ///   `ExpiredProposal` regardless of the ETA; the timelock never extends
    ///   a proposal's lifetime.
    ///
    /// Returns [`Error::ProposalNotFound`] if the proposal does not exist.
    pub fn get_proposal_eta(env: soroban_sdk::Env, proposal_id: u64) -> Result<u32, Error> {
        execution::get_proposal_eta(env, proposal_id)
    }
}

// ---------------------------------------------------------------------------
// Custom account interface — the heart of the multisig pattern
// ---------------------------------------------------------------------------

impl soroban_sdk::auth::CustomAccountInterface for MultisigAdmin {
    /// The signature type is a `Vec<Address>` — the list of approving signer
    /// addresses. The invoker must provide addresses that are all present in
    /// the stored signer set whose total weight meets or exceeds `threshold`.
    type Signature = soroban_sdk::Vec<soroban_sdk::Address>;
    type Error = Error;

    fn __check_auth(
        env: soroban_sdk::Env,
        signature_payload: soroban_sdk::crypto::Hash<32>,
        signatures: soroban_sdk::Vec<soroban_sdk::Address>,
        auth_context: soroban_sdk::Vec<soroban_sdk::auth::Context>,
    ) -> Result<(), Error> {
        auth::check_auth(env, signature_payload, signatures, auth_context)
    }
}

#[cfg(test)]
mod test;