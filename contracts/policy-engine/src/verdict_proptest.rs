//! Property test: `evaluate` and `evaluate_verbose` must always agree on the
//! final verdict, for any check set and either `CombineOp`.
extern crate std;

use super::test_utils::{MockDenylist, MockDenylistClient};
use super::*;
use proptest::prelude::*;
use soroban_sdk::testutils::Address as _;
use soroban_sdk::Env;

fn verdicts_agree(op: CombineOp, checks: std::vec::Vec<(bool, bool)>) {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let from = Address::generate(&env);
    let to = Address::generate(&env);
    let id = env.register(PolicyEngine, ());
    let client = PolicyEngineClient::new(&env, &id);
    client.initialize(&admin, &op, &None);

    // Each check is a denylist that may deny `from`, `to`, both or neither.
    for (deny_from, deny_to) in checks {
        let deny = env.register(MockDenylist, ());
        let deny_client = MockDenylistClient::new(&env, &deny);
        if deny_from {
            deny_client.add_to_denylist(&from);
        }
        if deny_to {
            deny_client.add_to_denylist(&to);
        }
        client.add_check(&admin, &CheckKind::Denylist(DenylistCheck { contract: deny }));
    }

    let passed = client.evaluate(&from, &to);
    let (verbose_passed, _) = client.evaluate_verbose(&from, &to);
    assert_eq!(passed, verbose_passed);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn evaluate_and_evaluate_verbose_agree(
        any_op in any::<bool>(),
        checks in prop::collection::vec((any::<bool>(), any::<bool>()), 0..=MAX_CHECKS as usize),
    ) {
        let op = if any_op { CombineOp::Any } else { CombineOp::All };
        verdicts_agree(op, checks);
    }
}
