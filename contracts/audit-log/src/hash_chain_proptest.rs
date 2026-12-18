//! Property test: after every `record`, `head_hash` must equal `compute_hash`
//! of the last entry, and the whole chain must verify.
extern crate std;

use super::*;
use proptest::prelude::*;
use soroban_sdk::testutils::{Address as _, Ledger as _};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn head_hash_matches_compute_hash_of_last_entry(
        // Kinds cover both packed (<= 9 chars) and object (> 9 chars) symbols.
        records in prop::collection::vec(
            (0usize..3, 0usize..3, "[a-zA-Z0-9_]{1,32}", "[ -~]{0,64}", 0u32..1000),
            1..12,
        ),
    ) {
        let env = Env::default();
        env.mock_all_auths();
        let client = AuditLogClient::new(&env, &env.register(AuditLog, ()));
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let actors: std::vec::Vec<Address> = (0..3).map(|_| Address::generate(&env)).collect();
        for actor in &actors {
            client.add_writer(&admin, actor);
        }

        for (source, subject, kind, detail, ledgers) in &records {
            env.ledger().with_mut(|l| l.sequence_number += ledgers);
            let prev_head = client.head_hash();
            client.record(
                &actors[*source],
                &Symbol::new(&env, kind),
                &actors[*subject],
                &String::from_str(&env, detail),
            );

            let last = client.get_entry(&(client.entry_count() - 1)).unwrap();
            prop_assert_eq!(&last.prev_hash, &prev_head);
            prop_assert_eq!(
                client.head_hash(),
                client.compute_hash(
                    &last.prev_hash,
                    &last.source,
                    &last.kind,
                    &last.subject,
                    &last.detail,
                    &last.ledger,
                )
            );
        }
        prop_assert!(client.verify_chain(&0, &MAX_PAGE_SIZE));
    }
}
