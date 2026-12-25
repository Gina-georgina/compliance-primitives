# allowlist-token

A SEP-41-compatible token wrapper that gates transfers against an on-chain allowlist.

| Method | Purpose |
| --- | --- |
| `initialize(admin, token)` | Configure the administrator and underlying token. |
| `get_admin() -> Address` | Read the configured administrator. |
| `add_to_allowlist(admin, address, expiration_ledger: Option<u32>)` | Add an address to the allowlist. With `Some(n)` the entry auto-expires after ledger `n` (valid while sequence `<= n`); `None` never expires. |
| `add_multiple_to_allowlist(admin, addresses, expiration_ledger: Option<u32>)` | Add up to `MAX_BATCH_SIZE` addresses with one optional expiration ledger. |
| `remove_from_allowlist(admin, address)` | Remove an address from the allowlist. |
| `remove_multiple_from_allowlist(admin, addresses)` | Remove up to `MAX_BATCH_SIZE` addresses. |
| `is_allowed(address) -> bool` | Read whether an address is currently allowed. Expired entries read as `false`. |
| `get_allowlist_entry(address) -> Option<AllowlistEntry>` | Read the raw stored entry, including its `expiration_ledger`. |
| `list_frozen(start, limit) -> Vec<Address>` | Paginated view of frozen addresses. `start` is the zero-based index into the frozen set and `limit` is the maximum page size (clamped to `MAX_BATCH_SIZE`). Returns up to `limit` addresses beginning at `start`; returns an empty vector when `start` is at or past the end of the set. |
| `transfer(from, to, amount)` | Transfer only when the compliance policy permits it. |

This is a reference interface; confirm the deployed contract configuration before invoking write methods.

## Merkle proofs (`is_allowed_with_proof`)

`is_allowed_with_proof` verifies membership against an off-chain Merkle tree. Off-chain tooling must build trees using the same leaf and node encoding as the contract; see the Merkle leaf/node encoding section for the exact hashing details and a worked example.