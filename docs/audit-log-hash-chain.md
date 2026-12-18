# audit-log hash chain format

Each `audit-log` entry stores `prev_hash` and `hash`. This page specifies the
bytes that are hashed, so the chain can be verified without calling the contract.

## Preimage layout

`hash = SHA-256(preimage)`, where the preimage is these fields concatenated in order:

| # | Field | Length (bytes) | Encoding |
| --- | --- | --- | --- |
| 1 | `prev_hash` | 32 | Raw bytes: the previous entry's `hash`, or 32 zero bytes for entry 0 |
| 2 | `source` | 56 | ASCII strkey (`G...` or `C...`) |
| 3 | separator | 1 | `0x3a` (`:`) |
| 4 | `kind` | 8, or 8 + padded length | See below |
| 5 | separator | 1 | `0x3a` |
| 6 | `subject` | 56 | ASCII strkey |
| 7 | separator | 1 | `0x3a` |
| 8 | `detail` | 0 to 256 | Raw string bytes, no length prefix |
| 9 | separator | 1 | `0x3a` |
| 10 | `ledger` | 4 | Big-endian `u32` |

There is no separator between `prev_hash` and `source`. The entry's index and
its timestamp (`get_entry_timestamp`) are **not** covered by the hash.

### `kind` encoding

- **Up to 9 characters**: the 64-bit Soroban `SymbolSmall` value, big-endian.
  Start at 0; for each character, shift left 6 bits and add its code (`_` = 1,
  `0`-`9` = 2-11, `A`-`Z` = 12-37, `a`-`z` = 38-63). Then shift left 8 bits and
  add the tag `14` (`0x0e`).
- **10 to 32 characters**: the XDR of `ScVal::Symbol`: `0x0000000f`, the length
  as a big-endian `u32`, the ASCII characters, then zero bytes up to a multiple of 4.

> **Older deployments:** before the XDR encoding was introduced, kinds longer
> than 9 characters were hashed using a transient host object handle. Hashes of
> those entries cannot be reproduced, and `verify_chain` may return `false` for
> them. Links (`prev_hash`) can still be checked. Entries with kinds of up to 9
> characters are unaffected.

## Verifying a chain

1. Read entries in order with `list_entries`, and the head with `head_hash`.
2. Check that entry 0 has an all-zero `prev_hash`, and that every later
   `prev_hash` equals the preceding entry's `hash`.
3. Recompute each `hash` and compare it with the stored one.
4. Check that the last entry's `hash` equals `head_hash()`.

## Worked example

Both entries use:

- `source`: `CAAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQC526`
- `subject`: `GABAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEJXA`

| | Entry 0 | Entry 1 |
| --- | --- | --- |
| `kind` | `deny_add` | `jurisdiction_set` |
| `kind` bytes (hex) | `00a6acfe066a690e` | `0000000f000000106a7572697364696374696f6e5f736574` |
| `detail` | `sanctions list match` | `US` |
| `ledger` | 1000 (`000003e8`) | 1001 (`000003e9`) |
| Preimage length | 180 | 178 |

```text
entry 0 hash: 4a68ca6fa2fe543720c9fb49e95d440935f4bc3916ba3bf2b1eceb5a988afb40
entry 1 hash: 970879ff02b24b535df49c828c374de8391926216f0caddc06ddae5162294ad1
```

This Python script reproduces both hashes:

```python
import hashlib
import struct

ALPHABET = "_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"


def encode_kind(kind):
    if len(kind) <= 9:
        value = 0
        for char in kind:
            value = value << 6 | ALPHABET.index(char) + 1
        return struct.pack(">Q", value << 8 | 14)
    return struct.pack(">II", 15, len(kind)) + kind.encode() + bytes(-len(kind) % 4)


def entry_hash(prev_hash, source, kind, subject, detail, ledger):
    return hashlib.sha256(
        prev_hash + source.encode() + b":" + encode_kind(kind) + b":"
        + subject.encode() + b":" + detail.encode() + b":" + struct.pack(">I", ledger)
    ).digest()


SOURCE = "CAAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQC526"
SUBJECT = "GABAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEJXA"
h0 = entry_hash(bytes(32), SOURCE, "deny_add", SUBJECT, "sanctions list match", 1000)
h1 = entry_hash(h0, SOURCE, "jurisdiction_set", SUBJECT, "US", 1001)
print(h0.hex())
print(h1.hex())
```

The same values are asserted by `test_compute_hash_matches_documented_example`
in `contracts/audit-log/src/test.rs`.
