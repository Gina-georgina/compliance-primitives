#![no_main]

//! Byte-driven fuzzer for the named-policy API of `policy-engine`.
//!
//! Each 3-byte chunk is one operation: `chunk[0] % 5` picks create policy /
//! remove policy / add check / remove check / evaluate, `chunk[1] % 4` picks
//! the policy name, and `chunk[2]` is an operation argument (check index or
//! combine op). A model of each policy's check count is kept and compared
//! against the contract after every step.

use libfuzzer_sys::fuzz_target;
use policy_engine::{
    CheckKind, CombineOp, DenylistCheck, Error, PolicyEngine, PolicyEngineClient, MAX_CHECKS,
};
use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, Env, Symbol};

const NAMES: [&str; 4] = ["pa", "pb", "pc", "pd"];
const MAX_SEQUENCE_LEN: usize = 64;

fuzz_target!(|data: &[u8]| {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let from = Address::generate(&env);
    let to = Address::generate(&env);
    let contract_id = env.register(PolicyEngine, ());
    let client = PolicyEngineClient::new(&env, &contract_id);
    client.initialize(&admin, &CombineOp::All, &None);

    // `denylist-gate` with no denied addresses: every check passes.
    let deny = env.register(denylist_gate::DenylistGate, ());
    denylist_gate::DenylistGateClient::new(&env, &deny).initialize(&admin);
    let check = CheckKind::Denylist(DenylistCheck { contract: deny });

    // `None` = policy absent, `Some(n)` = policy with `n` checks.
    let mut model: [Option<u32>; 4] = [None; 4];

    for chunk in data.chunks_exact(3).take(MAX_SEQUENCE_LEN) {
        let idx = chunk[1] as usize % NAMES.len();
        let name = Symbol::new(&env, NAMES[idx]);
        let arg = chunk[2] as u32;

        match chunk[0] % 5 {
            0 => {
                let op = if arg % 2 == 0 { CombineOp::All } else { CombineOp::Any };
                let res = client.try_create_policy(&admin, &name, &op);
                if model[idx].is_some() {
                    assert_eq!(res, Err(Ok(Error::PolicyAlreadyExists)));
                } else {
                    assert!(res.is_ok(), "create {idx}");
                    model[idx] = Some(0);
                }
            }
            1 => {
                let res = client.try_remove_policy(&admin, &name);
                if model[idx].is_some() {
                    assert!(res.is_ok(), "remove {idx}");
                    model[idx] = None;
                } else {
                    assert_eq!(res, Err(Ok(Error::PolicyNotFound)));
                }
            }
            2 => {
                let res = client.try_add_check_to_policy(&admin, &name, &check);
                match model[idx] {
                    None => assert_eq!(res, Err(Ok(Error::PolicyNotFound))),
                    Some(n) if n >= MAX_CHECKS => {
                        assert_eq!(res, Err(Ok(Error::MaxDepthExceeded)))
                    }
                    Some(n) => {
                        assert!(res.is_ok(), "add {idx}");
                        model[idx] = Some(n + 1);
                    }
                }
            }
            3 => {
                let res = client.try_remove_check_from_policy(&admin, &name, &arg);
                match model[idx] {
                    None => assert_eq!(res, Err(Ok(Error::PolicyNotFound))),
                    Some(n) if arg >= n => assert_eq!(res, Err(Ok(Error::IndexOutOfBounds))),
                    Some(n) => {
                        assert!(res.is_ok(), "remove check {idx}");
                        model[idx] = Some(n - 1);
                    }
                }
            }
            _ => {
                let res = client.try_evaluate_policy(&name, &from, &to);
                match model[idx] {
                    None => assert_eq!(res, Err(Ok(Error::PolicyNotFound))),
                    // Every check passes, so the verdict never errors.
                    Some(_) => assert!(res.is_ok(), "evaluate {idx}"),
                }
            }
        }

        for (i, expected) in model.iter().enumerate() {
            let name = Symbol::new(&env, NAMES[i]);
            match expected {
                None => assert!(client.try_get_policy(&name).is_err(), "absent {i}"),
                Some(n) => assert_eq!(client.get_policy(&name).checks.len(), *n, "count {i}"),
            }
        }
    }
});
