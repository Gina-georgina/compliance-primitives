# allowlist-token: Merkle-root allowlist mode

For large investor sets, writing every entry on-chain is expensive. In Merkle
mode the issuer publishes one 32-byte root with `set_allowlist_root(admin, root)`.
A holder proves membership by supplying the sibling hashes on the path from
their leaf to the root, using `is_allowed_with_proof(address, proof)` or
`transfer_with_proof(from, to, amount, from_proof, to_proof)`.

Merkle mode is separate from the on-chain entries used by `add_to_allowlist`,
`is_allowed` and `transfer`. The two can coexist, but only the proof functions
consult the root.

## Hash encoding

All hashes are SHA-256.

- **Leaf** for an address: `sha256(0x00 || S)`, where `S` is the address's
  StrKey string as ASCII bytes (`G...` for accounts, `C...` for contracts).
- **Internal node** for children `a` and `b` (each 32 bytes):
  let `lo` be the lexicographically smaller and `hi` the larger.
  `node = sha256(0x01 || lo || hi)`.
- **Proof**: the sibling hash at each level, from the leaf upward, as a
  `Vec<BytesN<32>>`. A proof may have at most `MAX_MERKLE_PROOF_LEN` (32) entries.
- **Verification**: start from the leaf hash, fold each sibling through the
  node function, and compare the result with the stored root.

The `0x00` and `0x01` prefixes separate leaves from internal nodes, so an
internal node cannot be passed off as a leaf. Sorting each pair means proofs
carry no left/right position bits.

An odd node at any level is promoted unchanged to the next level. It is not
hashed with a duplicate of itself.

## Generating a root (off-chain)

1. Collect the holder addresses and remove duplicates.
2. Compute each leaf hash.
3. Hash adjacent pairs level by level using the node rule. Promote an unpaired
   node unchanged.
4. Repeat until one hash remains. That is the root.
5. Publish it with `set_allowlist_root(admin, root)`.
6. For each holder, store the sibling list from their leaf to the root. Send it
   to them, or serve it from an API, so they can call `transfer_with_proof` or
   `is_allowed_with_proof`.

Use a standard Merkle library or write a small script that follows the encoding above.

## Building a root with the script

The repository ships a small Rust binary that implements the encoding above.
It lives under `scripts/` and is built as the `merkle-allowlist-root` bin.

### Input CSV

The input is a plain-text CSV with one StrKey address per line:

```
GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWN7
GBRPYHIL2CI3FNQ4BXLFMNDLFJUNPU2HY3ZMFSHONUCEOASW7QC7OX2H
CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM
```

- Blank lines and lines starting with `#` are ignored.
- Surrounding whitespace is trimmed.
- Duplicates are removed before hashing, so the same address listed twice
  produces the same root as listing it once.
- The first line may be a header row (`address`); it is skipped.
- Each remaining entry must be a valid StrKey address (`G...` for accounts,
  `C...` for contracts). The script exits with a non-zero status on an invalid
  entry or an empty list.

### Invocation

From the repository root:

```
cargo run --bin merkle-allowlist-root -- --input holders.csv --output proofs.json
```

- `--input <path>`: path to the CSV file (required).
- `--output <path>`: path to write the JSON result (required). Use `-` to write
  to stdout.
- `--pretty`: optional; pretty-print the JSON output.

### Output format

The output is a single JSON object:

```json
{
  "root": "9f2c...e1",
  "count": 3,
  "proofs": {
    "GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWN7": [
      "1b7d...04",
      "c3a9...7f"
    ],
    "GBRPYHIL2CI3FNQ4BXLFMNDLFJUNPU2HY3ZMFSHONUCEOASW7QC7OX2H": [
      "5e10...aa",
      "c3a9...7f"
    ],
    "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM": [
      "d4f8...21"
    ]
  }
}
```

- `root`: the 32-byte Merkle root as 64 lowercase hex characters.
- `count`: the number of unique addresses included in the tree.
- `proofs`: an object keyed by the StrKey address, whose value is the sibling
  list from the leaf upward, each entry 32 bytes as 64 lowercase hex
  characters. The list is empty when the tree has a single leaf. Proofs are
  emitted in the same order the verifier folds them, so no position bits are
  needed.

The hex strings are the raw bytes of the hashes; convert them to
`BytesN<32>` when calling the contract.

### Publishing the root and distributing proofs

1. Publish the root on-chain with `set_allowlist_root(admin, root)`, passing
   the `root` field decoded from hex as `BytesN<32>`.
2. Distribute each holder's proof from `proofs[address]` (decoded to
   `Vec<BytesN<32>>`), for example through an API or a per-holder file.
3. Holders call `is_allowed_with_proof(address, proof)` to check membership, or
   `transfer_with_proof(from, to, amount, from_proof, to_proof)` to move tokens.
   The `to` proof may be omitted/empty when the recipient is not allowlisted
   and the contract's transfer rules allow it.
4. When the holder set changes, regenerate the root and proofs from the updated
   CSV and publish the new root. Old proofs stop verifying immediately.

## Limits

- Proof mode has no per-address expiration. Entries are valid until the root
  changes.
- Removing a holder means publishing a new root without them. Holders with
  old proofs stop passing as soon as the root changes.
- `set_allowlist_root` is blocked while the contract is paused, like the other
  allowlist writes.
