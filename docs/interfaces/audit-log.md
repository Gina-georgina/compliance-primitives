# audit-log

An append-only Soroban event log for compliance and governance records.

| Method | Purpose |
| --- | --- |
| `initialize(admin)` | Configure the authorized writer. |
| `record(writer, event_type, subject, data)` | Append a structured audit event. |
| `get_events(subject)` | Read events associated with an address or subject. |
| `propose_admin(admin, new_admin)` | Propose a new admin; the current admin keeps control. |
| `accept_admin(new_admin)` | Complete the transfer, called by the proposed admin. |
| `cancel_admin_proposal(admin)` | Withdraw a pending proposal. |
| `get_pending_admin()` | Read the proposed admin, if any. |

Events are intended for off-chain indexing and on-chain auditability.
