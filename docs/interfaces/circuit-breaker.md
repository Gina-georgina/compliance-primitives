# circuit-breaker

An emergency control that lets an authorized operator stop and resume protected flows.

| Method | Purpose |
| --- | --- |
| `initialize(admin)` | Configure the administrator. |
| `freeze(caller, reason)` | Freeze immediately; the admin or any configured guardian may call it. `reason` is optional. |
| `unfreeze(admin)` | Resume protected flows; admin-only. Guardians cannot unfreeze. |
| `is_frozen()` | Read the current breaker state. |
| `freeze_history(limit)` | Return up to `limit` of the newest freeze records, ordered oldest to newest. |
| `add_guardian(admin, guardian)` / `remove_guardian(admin, guardian)` | Manage freeze-only guardians. |
| `freeze_for(caller, ledgers)` | Freeze for `ledgers` ledgers; same callers as `freeze`. Zero fails with `ZeroDuration`. |
| `frozen_until()` | Ledger sequence at which the timed freeze lapses; `None` when not frozen or when an untimed freeze is active. |
| `list_frozen_scopes()` | Scopes frozen with `freeze_scope`, in freeze order. Does not reflect a global freeze. |
| `propose_upgrade(admin, new_wasm, delay_ledgers)` | Admin-only. Propose new WASM with a delay of at least 17,280 ledgers (about one day). |
| `commit_upgrade(admin)` / `cancel_upgrade(admin)` | Admin-only. Install the proposal once its delay has elapsed, or drop it. Storage is preserved. |
| `get_pending_upgrade()` | Read the pending upgrade and its activation ledger. |

Each history record contains `{ by, at, until, reason }`. `at` and `until` are
ledger timestamps; `until` is `None` while the breaker remains frozen and is
filled when the admin unfreezes it. The contract retains the most recent 10
records.
