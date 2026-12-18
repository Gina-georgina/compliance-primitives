# audit-log

An append-only Soroban event log for compliance and governance records.

| Method | Purpose |
| --- | --- |
| `initialize(admin)` | Configure the authorized writer. |
| `record(writer, event_type, subject, data)` | Append a structured audit event. |
| `get_events(subject)` | Read events associated with an address or subject. |
| `count_entries_by_actor(actor)` | Count entries where the address is the source or subject. |
| `list_writers()` | Read the authorized writers (at most 50). |
| `list_entries_in_range(from_ts, to_ts, limit)` | Read entries recorded within an inclusive timestamp range. |
| `get_entry_timestamp(index)` | Read the ledger timestamp of an entry. |
| `propose_upgrade` / `commit_upgrade` / `cancel_upgrade` | Timelocked contract upgrade. |
| `get_pending_upgrade()` | Read the pending upgrade, if any. |

The hash-chain preimage is specified in [audit-log-hash-chain.md](../audit-log-hash-chain.md).

Events are intended for off-chain indexing and on-chain auditability.
