// Copyright (c) 2026 Stellar Compliance Kit contributors
// SPDX-License-Identifier: MIT
// See the LICENSE file in the repository root for the full license text.

//! `denylist-gate` is a `#![no_std]` Soroban contract that maintains a
//! standalone on-chain denylist.
//!
//! **Purpose**: give issuers a shared, independently auditable place to
//! record addresses that must never transact (sanctions hits, fraud, court
//! orders, etc.), decoupled from any single token contract's own storage.
//!
//! **Callers**: an `admin` address manages the denylist through
//! `add_to_denylist`/`remove_from_denylist`/`remove_multiple_from_denylist`. Other contracts — typically a
//! token's `transfer` function — call the read-only `check(address)` via a
//! cross-contract call before moving funds, so the denylist can be updated
//! without redeploying or touching the token contract itself.
//!
//! **Composition**: this contract is meant to be called into, not deployed
//! as a token itself. See `/examples/denylist-gate-consumer` for a worked
//! example of a token contract wiring `check()` into its `transfer` path.
//!
//! # Authorization model
//!
//! The contract starts in single-admin mode: `admin` (set in `initialize`)
//! authorizes every denylist mutation via `require_auth()`.
//!
//! Denylist entry mutations (`add_to_denylist`, `remove_from_denylist`, and
//! `remove_multiple_from_denylist`) also accept the compliance officer, if one
//! is set. Single and batch removal share the same authority check, so an
//! officer never needs admin rights to do a batch what it can do one by one.
//! Officer assignment, audit-log configuration, pause, and signer governance
//! remain admin-only.
//!
//! `initialize_multisig` (admin-only, callable once) additionally installs an
//! M-of-N signer set. From then on the signer set gates denylist mutations:
//!
//! - `add_to_denylist`, `remove_from_denylist` and
//!   `remove_multiple_from_denylist` take the calling `caller` explicitly.
//!   Each call runs `caller.require_auth()` and then requires `caller` to be in
//!   the *current* signer set; any other address is rejected with
//!   `NotAuthorized`. The `Admin` and `ComplianceOfficer` no longer have
//!   unilateral denylist authority once multisig mode is enabled.
//! - A denylist mutation does not take effect on a single signer's say-so.
//!   Each call records one approval from `caller` for that exact action
//!   (`DenyAdd(X)` / `DenyRemove(X)`), de-duplicated per signer. The mutation
//!   is applied, and its pending approvals cleared, only once `threshold`
//!   distinct current signers have approved it. Until then the call returns
//!   `Ok(())` with the mutation still pending.
//! - `Admin` keeps every admin-only power (pause, officer assignment,
//!   audit-log configuration, upgrades, admin rotation, signer governance).
//!   `ComplianceOfficer` keeps its role but has no denylist authority while
//!   multisig mode is enabled.
//!
//! The signer set governs its own membership as follows:
//!
//! - `add_signer` and `remove_signer` take the calling `caller` explicitly.
//!   Each call runs `caller.require_auth()` and then requires `caller` to be in
//!   the *current* signer set; any other address is rejected with
//!   `NotAuthorized`.
//! - A change does not take effect on a single signer's say-so. Each call
//!   records one approval from `caller` for that exact action (add X / remove
//!   X). Approvals are per action and de-duplicated per signer, so one signer
//!   calling twice still counts once. The change is applied, and its pending
//!   approvals cleared, only once `threshold` distinct current signers have
//!   approved it.
//! - Removals are validated before an approval is recorded: the set can never
//!   shrink to empty, nor below the threshold (`InvalidSignerSet` /
//!   `InvalidThreshold`). To remove a signer from a set that is already at its
//!   threshold, lower the threshold first.
//! - `set_threshold` goes through the same approval flow. Each call records an
//!   approval of `SetThreshold(n)`, applied once `threshold` distinct current
//!   signers have approved it. When applied, `n` must satisfy
//!   `1 <= n <= signers.len()` (`InvalidThreshold`), and a `ThresholdChanged`
//!   event is emitted. The threshold can therefore be raised or lowered, e.g. a
//!   3-of-3 set can lower to 2-of-3 and then remove a lost key.
//!
//! # View function naming
//!
//! Read-only accessors follow the `get_*` convention documented in
//! `CONTRIBUTING.md` (issue #987): `get_admin`, `get_compliance_officer`,
//! `get_audit_log`, `get_pending_admin`, `get_pending_upgrade`,
//! `get_denylist_entry`, `get_denylist_count`, `get_signers`,
//! `get_pending_approvals`. Predicate-style reads (`check`, `is_paused`,
//! `is_denylisted`, `is_compliant`, `is_denylisted_batch`) and version
//! accessors (`schema_version`, `interface_version`) keep their idiomatic
//! names.
#![no_std]

#[cfg(test)]
#[macro_use]
extern crate std;

use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contractmeta,
    contracttype, Address, BytesN, Env, String, Symbol, Vec,
};

contractmeta!(key = "version", val = env!("CARGO_PKG_VERSION"));
contractmeta!(key = "source", val = env!("CARGO_PKG_REPOSITORY"));

/// Batch operations are capped to reduce the chance of a single invocation
/// exceeding Soroban instruction/resource limits. Set to 45 to fit comfortably
/// within Soroban's default per-invocation write-entry budget of ~50.
const MAX_BATCH_SIZE: u32 = 45;

/// Minimum upgrade review window, approximately one day at five seconds per ledger.
pub const MIN_UPGRADE_DELAY_LEDGERS: u32 = 17_280;

/// Instance-storage TTL policy: whenever the remaining instance TTL drops
/// below [`INSTANCE_TTL_THRESHOLD`], it is bumped back up to
/// [`INSTANCE_TTL_EXTEND_TO`]. Matches `compliance-aggregator`.
pub const INSTANCE_TTL_THRESHOLD: u32 = compliance_ttl::TTL_THRESHOLD; // ~7 days
/// Target instance TTL after an extension.
pub const INSTANCE_TTL_EXTEND_TO: u32 = compliance_ttl::TTL_EXTEND_TO; // ~90 days

// ---------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------

#[contracttype]
#[derive(Clone)]
enum DataKey {
    /// The admin address, set once in `initialize`. Instance storage.
    Admin,
    /// Admin proposed by `propose_admin`, awaiting `accept_admin`. Instance storage.
    PendingAdmin,
    Paused,
    ComplianceOfficer,
    AuditLog,
    SignerSet,
    /// Legacy denylist flag (`true`) written before entries carried metadata.
    /// Still honoured by `check()`; superseded by `DenyEntry` on the next
    /// add or removal. Never written by current code.
    Denied(Address),
    /// Denylist entry with its metadata (`DenyEntry`). Persistent storage.
    DenyEntry(Address),
    /// Number of addresses currently on the denylist. Instance storage.
    DenylistCount,
    /// Sanctions list an entry came from (e.g. `OFAC`). Persistent storage.
    DeniedSource(Address),
    PendingUpgrade,
    /// Approvals collected so far for one pending signer-set change.
    /// Persistent storage (not instance), so abandoned proposals do not bloat
    /// the instance entry that every call, including `check()`, loads.
    PendingSignerAction(SignerAction),
}

/// Delayed upgrade proposal state.
#[contracttype]
#[derive(Clone)]
pub struct UpgradeState {
    pub new_wasm: BytesN<32>,
    pub activated_at: u64,
}

/// Metadata recorded when an address is added to the denylist.
///
/// `added_at` is the ledger timestamp (seconds since the Unix epoch) of the
/// first add. `added_by` is the admin or compliance officer that made it.
/// Re-adding an address that is already denied keeps the original values.
///
/// **Migration.** Entries written before this struct existed are stored as a
/// bare `true` flag and have no `DenyEntry`. They remain denylisted (`check`
/// still reports them), but `get_denylist_entry` returns `None` for them and
/// they are not included in `get_denylist_count`. To give such an entry metadata
/// and count it, re-add it with `add_to_denylist`; that writes a `DenyEntry`
/// and drops the legacy flag.
#[contracttype]
#[derive(Clone)]
pub struct DenyEntry {
    pub added_at: u64,
    pub added_by: Address,
    /// Ledger sequence at which the entry stops applying. The address is
    /// denylisted while `current ledger < expires_at_ledger`. `None` means the
    /// entry lasts until it is removed. Set by `add_to_denylist_until`, and
    /// reset to `None` by `add_to_denylist`.
    pub expires_at_ledger: Option<u32>,
}

/// Current on-chain schema version for this contract instance.
pub const SCHEMA_VERSION: u32 = 1;

/// Version of the shared `ComplianceCheck` interface implemented by this
/// contract. Bumped whenever the trait's method set or result shape changes.
///
/// Callers must compare this against the version they were built against
/// (see [`DenylistGate::interface_version`]) before calling `is_compliant`.
pub const INTERFACE_VERSION: u32 = 2;

/// Reason code returned in [`CheckResult::code`] when an address is clear to
/// transact.
pub const REASON_ALLOWED: u32 = 0;
/// Reason code returned when the address is on the denylist.
pub const REASON_DENYLISTED: u32 = 2;

/// Result of the shared `ComplianceCheck` interface.
///
/// `allowed` is the pass/fail verdict; `code` explains it. A `code` of
/// [`REASON_ALLOWED`] (0) always accompanies `allowed == true`. Non-zero codes
/// accompany `allowed == false` and identify the reason:
///
/// - [`REASON_DENYLISTED`] (2): the address is on the denylist.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckResult {
    pub allowed: bool,
    pub code: u32,
}

/// The M-of-N signer set, stored under `DataKey::SignerSet` in instance
/// storage once `initialize_multisig` has run.
///
/// **Scope of the multisig layer.** Once installed, the signer set gates
/// denylist mutations as well as its own membership:
///
/// - `add_to_denylist`, `remove_from_denylist` and
///   `remove_multiple_from_denylist` each need `threshold` distinct approvals
///   from current `signers` before they take effect. The single-admin
///   `require_compliance_authority` check is bypassed entirely in this mode.
/// - `add_signer`, `remove_signer` and `set_threshold` each need `threshold`
///   distinct approvals from current `signers` before they take effect.
/// - `Admin` keeps every admin-only power (pause, officer assignment,
///   audit-log configuration, upgrades, admin rotation). `ComplianceOfficer`
///   keeps its role but has no denylist authority while multisig is enabled.
/// - Signers have no admin rights by virtue of being signers.
///
/// Treat the signer set as the governance layer for denylist mutations, not
/// as a replacement for the admin key for the remaining admin operations.
#[contracttype]
#[derive(Clone)]
pub struct SignerSet {
    /// Distinct addresses allowed to approve signer-set and denylist changes.
    pub signers: Vec<Address>,
    /// Number of distinct current signers whose approval applies a change
    /// (`1 <= threshold <= signers.len()`).
    pub threshold: u32,
}

/// Approvals collected for one pending `SignerAction`, stored in persistent
/// storage under `DataKey::PendingSignerAction(action)`.
#[contracttype]
#[derive(Clone)]
pub struct PendingApproval {
    /// Signers that have approved the action so far.
    pub approvals: Vec<Address>,
    /// Ledger sequence at which the first approval was recorded.
    pub created_ledger: u32,
}

/// Number of ledgers a pending signer-set approval stays valid after its
/// first approval (~7 days at 5s per ledger). Once expired, collected
/// approvals no longer count towards the threshold and the next approval
/// starts a fresh proposal.
pub const APPROVAL_TTL_LEDGERS: u32 = compliance_ttl::APPROVAL_TTL_LEDGERS;

/// An action that needs `threshold` distinct signer approvals to apply.
#[contracttype]
#[derive(Clone)]
pub enum SignerAction {
    Add(Address),
    Remove(Address),
    SetThreshold(u32),
    /// Add `address` to the denylist (multisig mode only).
    DenyAdd(Address),
    /// Remove `address` from the denylist (multisig mode only).
    DenyRemove(Address),
}

#[contractclient(name = "AuditLogClient")]
pub trait AuditLogInterface {
    fn record(env: Env, source: Address, kind: Symbol, subject: Address, detail: String);
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[contractevent]
pub struct DenyAdd {
    #[topic]
    pub address: Address,
    /// Admin or compliance officer that authorized the change.
    pub by: Address,
}

/// Emitted alongside [`DenyAdd`] when an entry is tagged with its source list.
#[contractevent]
pub struct DenyAddSourced {
    #[topic]
    pub address: Address,
    #[topic]
    pub source: Symbol,
}

/// View of a single denylist entry.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DenylistEntry {
    pub address: Address,
    /// Sanctions list the entry came from, if tagged.
    pub source: Option<Symbol>,
}

#[contractevent]
pub struct DenyRemove {
    #[topic]
    pub address: Address,
    /// Admin or compliance officer that authorized the change.
    pub by: Address,
}

/// Emitted when the optional audit-log write fails (paused, archived, or
/// reverting). The denylist mutation itself still succeeds; see
/// `docs/fail-open-fail-closed-audit.md`.
#[contractevent]
pub struct AuditLogFailed {
    pub kind: Symbol,
    #[topic]
    pub subject: Address,
}

#[contractevent]
pub struct MultisigInitialized {
    pub threshold: u32,
    pub signer_count: u32,
}

#[contractevent]
pub struct SignerApproved {
    #[topic]
    pub signer: Address,
}

#[contractevent]
pub struct SignerAdded {
    #[topic]
    pub signer: Address,
}

#[contractevent]
pub struct SignerRemoved {
    #[topic]
    pub signer: Address,
}

#[contractevent]
pub struct ThresholdChanged {
    pub old_threshold: u32,
    pub new_threshold: u32,
}

#[contractevent]
pub struct AdminTransferred {
    #[topic]
    pub old_admin: Address,
    #[topic]
    pub new_admin: Address,
}

#[contractevent]
pub struct AdminProposed {
    #[topic]
    pub current: Address,
    #[topic]
    pub proposed: Address,
}

#[contractevent]
pub struct AdminProposalCancelled {
    #[topic]
    pub current: Address,
}

#[contractevent]
pub struct UpgradeProposed {
    #[topic]
    pub admin: Address,
    pub new_wasm: BytesN<32>,
    pub activated_at: u64,
}

#[contractevent]
pub struct UpgradeCancelled {
    #[topic]
    pub admin: Address,
}

#[contractevent]
pub struct UpgradeCommitted {
    #[topic]
    pub admin: Address,
    pub new_wasm: BytesN<32>,
}

#[contractevent]
pub struct Paused {
    #[topic]
    pub admin: Address,
}

#[contractevent]
pub struct Unpaused {
    #[topic]
    pub admin: Address,
}

#[contractevent]
pub struct ComplianceOfficerSet {
    #[topic]
    pub officer: Address,
}

#[contractevent]
pub struct ComplianceOfficerRevoked {
    #[topic]
    pub officer: Address,
}

#[contractevent]
pub struct AuditLogSet {
    #[topic]
    pub audit_log: Address,
}

/// Emitted when `clear_audit_log` detaches the audit log, so denylist
/// mutations stop being recorded. `previous` is the audit-log contract that
/// was detached, if one was configured.
#[contractevent]
pub struct AuditLogCleared {
    #[topic]
    pub admin: Address,
    pub previous: Option<Address>,
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    NotAuthorized = 3,
    ContractPaused = 4,
    BatchTooLarge = 5,
    ThresholdNotMet = 6,
    InvalidThreshold = 7,
    InvalidSignerSet = 8,
    SignerNotInSet = 9,
    UpgradeNotReady = 10,
    SignerAlreadyExists = 11,
    MultisigNotEnabled = 12,
    NoPendingAdmin = 13,
    PendingAdminMismatch = 14,
    UpgradeDelayTooShort = 15,
    InvalidExpiry = 16,
    /// `check_pair`: the sender (`from`) is denylisted.
    SenderDenied = 17,
    /// `check_pair`: the receiver (`to`) is denylisted.
    ReceiverDenied = 18,
    /// The caller is not a current signer, or multisig mode is required for
    /// this operation but has not been enabled.
    SignerApprovalRequired = 19,
}

// ---------------------------------------------------------------------------
// Contract
// ---------------------------------------------------------------------------

#[contract]
pub struct DenylistGate;

#[contractimpl]
impl DenylistGate {
    /// One-time setup. Stores `admin` as the only address allowed to update
    /// the denylist afterward.
    pub fn initialize(env: Env, admin: Address) -> Result<(), Error> {
        Self::extend_instance_ttl(&env);
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(&DataKey::Paused, &false);
        env.storage().instance().set(&DataKey::DenylistCount, &0u32);
        Ok(())
    }

    /// Return the configured admin address.
    #[must_use]
    pub fn get_admin(env: Env) -> Result<Address, Error> {
        env.storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(Error::NotInitialized)
    }

    /// Assign the compliance-officer role. Admin-only.
    pub fn set_compliance_officer(
        env: Env,
        admin: Address,
        officer: Address,
    ) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage()
            .instance()
            .set(&DataKey::ComplianceOfficer, &officer);
        ComplianceOfficerSet {
            officer: officer.clone(),
        }
        .publish(&env);
        Ok(())
    }

    /// Revoke the compliance-officer role. Admin-only.
    pub fn revoke_compliance_officer(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        if let Some(officer) = env
            .storage()
            .instance()
            .get::<DataKey, Address>(&DataKey::ComplianceOfficer)
        {
            env.storage().instance().remove(&DataKey::ComplianceOfficer);
            ComplianceOfficerRevoked { officer }.publish(&env);
        }
        Ok(())
    }

    /// Return the currently assigned compliance officer, if any.
    pub fn get_compliance_officer(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::ComplianceOfficer)
    }

    /// Configure the optional append-only audit log. Admin-only.
    pub fn set_audit_log(env: Env, admin: Address, audit_log: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::AuditLog, &audit_log);
        AuditLogSet {
            audit_log: audit_log.clone(),
        }
        .publish(&env);
        Ok(())
    }

    /// Propose a new admin. The current admin remains active until the
    /// proposed admin calls `accept_admin`. Replaces any earlier proposal.
    pub fn propose_admin(
        env: Env,
        current_admin: Address,
        new_admin: Address,
    ) -> Result<(), Error> {
        Self::require_admin(&env, &current_admin)?;
        env.storage()
            .instance()
            .set(&DataKey::PendingAdmin, &new_admin);
        AdminProposed {
            current: current_admin,
            proposed: new_admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Accept a pending admin transfer. Must be called by the proposed admin.
    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        Self::extend_instance_ttl(&env);
        new_admin.require_auth();
        let pending_admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::PendingAdmin)
            .ok_or(Error::NoPendingAdmin)?;
        if pending_admin != new_admin {
            return Err(Error::PendingAdminMismatch);
        }
        let old_admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(Error::NotInitialized)?;
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminTransferred {
            old_admin,
            new_admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Withdraw a pending admin proposal. Admin-only.
    pub fn cancel_admin_proposal(env: Env, current_admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &current_admin)?;
        if !env.storage().instance().has(&DataKey::PendingAdmin) {
            return Err(Error::NoPendingAdmin);
        }
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminProposalCancelled {
            current: current_admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Disconnect the audit log so denylist mutations stop calling it. Admin-only.
    ///
    /// Emits `AuditLogCleared { admin, previous }` so that silencing the audit
    /// trail is itself visible off-chain.
    pub fn clear_audit_log(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let previous: Option<Address> = env.storage().instance().get(&DataKey::AuditLog);
        env.storage().instance().remove(&DataKey::AuditLog);
        AuditLogCleared { admin, previous }.publish(&env);
        Ok(())
    }

    /// Return the currently configured audit-log address, if any.
    pub fn get_audit_log(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::AuditLog)
    }

    /// Reassign the admin role to `new_admin` immediately. Requires auth from
    /// `current_admin`, which must be the stored admin.
    ///
    /// Single-step, for emergency rotation: the old admin loses all privileges
    /// as soon as this call succeeds, and `new_admin`'s key is not checked
    /// first. Use `propose_admin` / `accept_admin` for routine handovers.
    /// Clears any pending proposal from `propose_admin`. Deliberately *not*
    /// blocked by `pause`, so a compromised or rotated admin key can always be
    /// replaced.
    ///
    /// Emits `AdminTransferred { old_admin, new_admin }`.
    pub fn transfer_admin(
        env: Env,
        current_admin: Address,
        new_admin: Address,
    ) -> Result<(), Error> {
        Self::require_admin(&env, &current_admin)?;
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        env.storage().instance().remove(&DataKey::PendingAdmin);
        AdminTransferred {
            old_admin: current_admin,
            new_admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Propose a two-step upgrade to `new_wasm_hash` (the hash of the
    /// already-uploaded replacement contract Wasm).
    ///
    /// Admin-only. The upgrade does **not** take effect immediately: it becomes
    /// committable only once the ledger sequence reaches `activated_at`, which
    /// `propose_upgrade` sets to `current_ledger + delay_ledgers`. This gives the
    /// admin, the compliance officer, and any external watchguard a
    /// `delay_ledgers`-long window to review the proposed Wasm and call
    /// `cancel_upgrade` before it can be installed — the safe "migration path"
    /// required by issue #114, in contrast to `jurisdiction-flag::upgrade`, which
    /// is single-step and issuer-only (see threat model J6).
    pub fn propose_upgrade(
        env: Env,
        admin: Address,
        new_wasm: BytesN<32>,
        delay_ledgers: u32,
    ) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        if delay_ledgers < MIN_UPGRADE_DELAY_LEDGERS {
            return Err(Error::UpgradeDelayTooShort);
        }
        let state = UpgradeState {
            new_wasm: new_wasm.clone(),
            activated_at: u64::from(env.ledger().sequence())
                .saturating_add(u64::from(delay_ledgers)),
        };
        env.storage().instance().set(&DataKey::PendingUpgrade, &state);
        UpgradeProposed {
            admin,
            new_wasm,
            activated_at: state.activated_at,
        }
        .publish(&env);
        Ok(())
    }

    /// Commit a previously proposed upgrade, installing `new_wasm_hash`.
    ///
    /// Admin-only. Errors with `UpgradeNotReady` if no upgrade is pending or if
    /// the current ledger has not yet reached `activated_at`.
    pub fn commit_upgrade(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let state: UpgradeState = env
            .storage()
            .instance()
            .get(&DataKey::PendingUpgrade)
            .ok_or(Error::UpgradeNotReady)?;
        if u64::from(env.ledger().sequence()) < state.activated_at {
            return Err(Error::UpgradeNotReady);
        }
        env.deployer()
            .update_current_contract_wasm(state.new_wasm.clone());
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        UpgradeCommitted {
            admin,
            new_wasm: state.new_wasm,
        }
        .publish(&env);
        Ok(())
    }

    /// Cancel a pending upgrade. Admin-only.
    pub fn cancel_upgrade(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        UpgradeCancelled { admin }.publish(&env);
        Ok(())
    }

    /// Return the pending admin proposal, if one exists.
    pub fn get_pending_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    /// Return the pending upgrade and activation ledger, if one exists.
    pub fn get_pending_upgrade(env: Env) -> Option<UpgradeState> {
        env.storage().instance().get(&DataKey::PendingUpgrade)
    }

    /// Current on-chain schema version (see [`SCHEMA_VERSION`]).
    pub fn schema_version(_env: Env) -> u32 {
        SCHEMA_VERSION
    }

    /// Pause admin mutations (`add_to_denylist` / `remove_from_denylist`).
    /// `check()` continues to work while paused. Admin-only.
    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &true);
        Paused {
            admin: admin.clone(),
        }
        .publish(&env);
        Ok(())
    }

    /// Resume admin mutations after a `pause`. Admin-only.
    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &false);
        Unpaused {
            admin: admin.clone(),
        }
        .publish(&env);
        Ok(())
    }

    /// Returns `true` while admin mutations are paused. Mirrors
    /// `allowlist-token::is_paused`. Reads `false` before `initialize` and
    /// after `unpause`.
    pub fn is_paused(env: Env) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::Paused)
            .unwrap_or(false)
    }

    /// Add `address` to the denylist.
    ///
    /// **Single-admin mode** (no signer set installed): `caller` must be the
    /// `Admin` or the `ComplianceOfficer`.
    ///
    /// **Multisig mode** (signer set installed): `caller` must authorize the
    /// call and be in the current signer set. The entry is added once
    /// `threshold` distinct current signers have approved this exact action;
    /// until then the call returns `Ok(())` with the mutation still pending.
    ///
    /// Uses persistent storage with a long TTL to avoid fail-open archival.
    ///
    /// Persistent denylist entries receive an explicit long TTL because their
    /// reads can happen independently of instance-storage activity. Instance
    /// configuration keys (admin, pause flag, signer set, ...) are kept alive
    /// separately: Soroban never extends instance TTL implicitly, so every
    /// write path (and `check`) calls `extend_instance_ttl` explicitly.
    pub fn add_to_denylist(env: Env, caller: Address, address: Address) -> Result<(), Error> {
        Self::reject_if_paused(&env)?;
        if env.storage().instance().has(&DataKey::SignerSet) {
            let signer_set = Self::require_signer(&env, &caller)?;
            return Self::approve(&env, caller, SignerAction::DenyAdd(address), signer_set);
        }
        // `deny` authorizes `caller`. Authorizing twice in one frame traps.
        Self::deny(&env, &caller, &address, None, None)
    }

    /// Add `address` to the denylist, tagged with the sanctions list it came
    /// from (e.g. `OFAC`, `UN`, `EU`). Admin or compliance-officer.
    ///
    /// Emits [`DenyAdd`] and [`DenyAddSourced`]; the tag is returned by
    /// [`get_entry`](Self::get_entry) and cleared on removal.
    pub fn add_to_denylist_with_source(
        env: Env,
        admin: Address,
        address: Address,
        source: Symbol,
    ) -> Result<(), Error> {
        Self::deny(&env, &admin, &address, None, Some(source))
    }

    /// Return the denylist entry for `address`, or `None` if not denylisted.
    pub fn get_entry(env: Env, address: Address) -> Option<DenylistEntry> {
        if !Self::is_denied(&env, &address) {
            return None;
        }
        let source = env
            .storage()
            .persistent()
            .get(&DataKey::DeniedSource(address.clone()));
        Some(DenylistEntry { address, source })
    }

    /// Add `address` to the denylist for a limited time. Admin or compliance-officer.
    ///
    /// The address is denylisted while the current ledger sequence is below
    /// `until_ledger`, and clear from `until_ledger` onwards. `until_ledger`
    /// must be in the future (`InvalidExpiry` otherwise). Calling this on an
    /// address that is already denylisted replaces its expiry.
    ///
    /// Expired entries are not removed from storage, so they still count in
    /// `get_denylist_count` until `remove_from_denylist` is called for them.
    pub fn add_to_denylist_until(
        env: Env,
        admin: Address,
        address: Address,
        until_ledger: u32,
    ) -> Result<(), Error> {
        Self::deny(&env, &admin, &address, Some(until_ledger), None)
    }

    /// Shared body of the add entry points.
    fn deny(
        env: &Env,
        admin: &Address,
        address: &Address,
        expires_at_ledger: Option<u32>,
        source: Option<Symbol>,
    ) -> Result<(), Error> {
        Self::reject_if_paused(env)?;
        Self::require_compliance_authority(env, admin)?;
        if let Some(until) = expires_at_ledger {
            if until <= env.ledger().sequence() {
                return Err(Error::InvalidExpiry);
            }
        }

        Self::record_entry(env, admin, address, expires_at_ledger);

        let source_key = DataKey::DeniedSource(address.clone());
        match &source {
            Some(src) => {
                env.storage().persistent().set(&source_key, src);
                env.storage().persistent().extend_ttl(
                    &source_key,
                    compliance_ttl::DENYLIST_ENTRY_TTL_THRESHOLD,
                    compliance_ttl::DENYLIST_ENTRY_TTL_EXTEND_TO,
                );
            }
            None => env.storage().persistent().remove(&source_key),
        }

        DenyAdd {
            address: address.clone(),
