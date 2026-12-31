//! Clash replay against small contracts, with the exact reason for each refusal.

use crate::fixtures::{
    Host, fuel, graphs, hex,
    json::Json,
    norm::{
        CONTRACT, Case, atom, clash, escrow, examples, half, leq, model, norm, numbers, overriding,
        row, step, unlock, unlocked, whole,
    },
    v,
};
use weavon_proof_check::{
    Error, R, V,
    arithmetic::Fraction,
    norm::{
        Branch, Clash, ClauseId, ContextId, Dual, Formula, Modal, Op, Path, Proof, RowId, Rule,
        Sort, Step, Symbol, Value, Var, check_clash, check_linear, check_model, coverage, emit,
        graph, replay,
    },
};

fn judge((case, clash): &(Case, Clash)) -> R<()> {
    let instance = case.decode(&mut Host::default(), &mut fuel())?;
    check_clash(&instance, clash, &mut fuel())
}

/// Change one part of a valid clash and return the verdict.
fn altered(mut case: (Case, Clash), change: impl FnOnce(&mut Clash)) -> R<()> {
    change(&mut case.1);
    judge(&case)
}

/// Change the source files of a valid clash and return the verdict.
fn moved(mut case: (Case, Clash), change: impl FnOnce(&mut Case)) -> R<()> {
    change(&mut case.0);
    case.0.pin();
    if matches!(case.1.proof, Proof::Derive(_)) {
        case.1.proof = unlock(&case.0);
    }
    judge(&case)
}

#[test]
fn each_proof_kind_replays() {
    for case in [escrow(), half(), unlocked()] {
        assert_eq!(judge(&case), Ok(()));
        let mut host = Host::default();
        let instance = case.0.decode(&mut host, &mut fuel()).unwrap();
        let first = emit(&instance, &case.1, &mut fuel()).unwrap();
        let second = emit(&instance, &case.1, &mut fuel()).unwrap();
        assert_eq!(first, second);
        assert_eq!(replay(&instance, &first, &mut host, &mut fuel()), Ok(()));
        let derived = matches!(case.1.proof, Proof::Derive(_));
        assert_eq!(first.certificate.is_none(), derived);
    }
}

fn weights(clash: &mut Clash) -> &mut Dual {
    match &mut clash.proof {
        Proof::Farkas(dual) => dual,
        _ => panic!("not a Farkas proof"),
    }
}

#[test]
fn a_farkas_proof_needs_its_exact_weights() {
    let half = Fraction { num: 1, den: 2 };
    let set = |at: usize, x| altered(escrow(), |c| weights(c).multipliers[at] = x);
    assert_eq!(set(0, whole(2)), Err(Error::Mismatch));
    assert_eq!(set(0, whole(0)), Err(Error::Mismatch));
    assert_eq!(set(1, half), Err(Error::Mismatch));
    assert_eq!(set(2, whole(-1)), Err(Error::Range));
    assert_eq!(set(2, whole(i128::MIN)), Err(Error::Range));
    assert_eq!(
        set(0, Fraction { num: 1, den: 0 }),
        Err(Error::ZeroDenominator)
    );
    assert_eq!(set(0, Fraction { num: 2, den: 2 }), Err(Error::Range));
    assert_eq!(
        set(
            0,
            Fraction {
                num: 1,
                den: i128::MIN
            }
        ),
        Err(Error::Range)
    );

    let rhs = |x| altered(escrow(), |c| weights(c).rhs = x);
    assert_eq!(rhs(whole(-9)), Err(Error::Mismatch));
    assert_eq!(rhs(whole(10)), Err(Error::Mismatch));
    assert_eq!(
        altered(escrow(), |c| weights(c).strict = true),
        Err(Error::Mismatch)
    );
    let short = altered(escrow(), |c| weights(c).multipliers = v([whole(1); 2]));
    assert_eq!(short, Err(Error::Mismatch));
}

#[test]
fn a_farkas_proof_names_each_column_once() {
    assert_eq!(
        altered(escrow(), |c| c.columns = v([Var(0)])),
        Err(Error::Unbound)
    );
    assert_eq!(
        altered(escrow(), |c| c.columns = v([Var(0), Var(1), Var(1)])),
        Err(Error::Type)
    );
    assert_eq!(
        altered(escrow(), |c| c.columns = v([Var(0), Var(9)])),
        Err(Error::Unbound)
    );
    assert_eq!(
        altered(escrow(), |c| c.columns = v([Var(1), Var(0)])),
        Ok(())
    );
}

/// The escrow case with a fourth row of the buyer clause.
fn wider(fourth: &str, weights: [Fraction; 4]) -> (Case, Clash) {
    let (mut case, mut found) = escrow();
    let fourth = row("c_4", "cl_1_buyer", "QF_LRA", "obligatory", fourth);
    case.graph["constraints"].list().push(Json::parse(&fourth));
    found.rows.push(RowId(3), &mut fuel()).unwrap();
    found.proof = Proof::Farkas(Dual {
        multipliers: v(weights),
        rhs: whole(-10),
        strict: false,
    });
    (case, found)
}

#[test]
fn a_core_has_no_spare_row() {
    let one = whole(1);
    let weaker = leq(&[("buyer", "-1")], "-10");
    assert_eq!(
        judge(&wider(&weaker, [one, one, one, whole(0)])),
        Err(Error::Support)
    );
    let double = leq(&[("buyer", "-2")], "-120");
    let shared = |num, den| Fraction { num, den };
    assert_eq!(
        judge(&wider(&double, [shared(1, 2), one, one, shared(1, 4)])),
        Err(Error::Rank)
    );

    // `buyer + tax <= 100` becomes `tax <= 40`, so the buyer clause is not needed.
    let (mut case, mut found) = escrow();
    case.graph["constraints"][2]["expression"] = Json::parse(&leq(&[("tax", "1")], "40"));
    found.proof = Proof::Farkas(Dual {
        multipliers: v([whole(0), one, one]),
        rhs: whole(-10),
        strict: false,
    });
    assert_eq!(judge(&(case, found)), Err(Error::Support));
}

#[test]
fn a_core_that_vanishes_modulo_the_prime_is_still_minimal() {
    // `2^61 - 1` divides each coefficient or each denominator of the first column.
    let prime = "2305843009213693951";
    for coeff in [prime.to_owned(), format!("1/{prime}")] {
        let (mut case, mut found) = escrow();
        let rows = case.graph["constraints"].list();
        let minus = format!("-{coeff}");
        rows[0]["expression"] = Json::parse(&leq(&[("buyer", &minus)], "-60"));
        let cap = leq(&[("buyer", &coeff), ("tax", "1")], "100");
        rows[2]["expression"] = Json::parse(&cap);
        let Fraction { num, den } = match coeff.split_once('/') {
            Some(_) => whole(prime.parse().unwrap()),
            None => Fraction {
                num: 1,
                den: prime.parse().unwrap(),
            },
        };
        let buyer = |n: i128| {
            let x = if den == 1 {
                whole(n * num)
            } else {
                Fraction { num: n, den }
            };
            model(&[
                Value::Number(x),
                Value::Number(whole(if n == 60 { 40 } else { 50 })),
            ])
        };
        found.clause_drops[0].1 = buyer(50);
        found.clause_drops[1].1 = buyer(60);
        let full = Value::Number(if den == 1 {
            whole(60 * num)
        } else {
            Fraction { num: 60, den }
        });
        found.clause_drops[2].1 = model(&[full, Value::Number(whole(50))]);
        assert_eq!(judge(&(case, found)), Ok(()), "{coeff}");
    }
}

#[test]
fn a_core_is_ordered_and_backed() {
    let clauses = |all: &'static [u32]| {
        altered(escrow(), |c| {
            c.clauses = v(all.iter().map(|&x| ClauseId(x)))
        })
    };
    assert_eq!(clauses(&[1, 0, 2]), Err(Error::Support));
    assert_eq!(clauses(&[0, 1, 1, 2]), Err(Error::Support));
    assert_eq!(clauses(&[0, 1]), Err(Error::Support));
    assert_eq!(clauses(&[0]), Err(Error::Support));
    assert_eq!(clauses(&[0, 1, 2, 7]), Err(Error::Support));
}

/// Refute `n <= 0` and `n >= 1` below a chain of splits at `0, 1, .., depth - 1`.
fn chain(depth: usize) -> Proof {
    let leaf = |rows: [i128; 2], path: usize, rhs| {
        let mut all = vec![whole(rows[0]), whole(rows[1])];
        all.extend((1..path).map(|_| whole(0)));
        all.push(whole(2));
        Branch::Leaf(Dual {
            multipliers: v(all),
            rhs: whole(rhs),
            strict: false,
        })
    };
    let mut all = vec![leaf([0, 1], depth, -1)];
    for bound in 0..depth {
        let left = all.len() as u32 - 1;
        // `2n <= 1` and `n >= bound + 1`.
        all.push(leaf([1, 0], depth - bound, 1 - 2 * (bound as i128 + 1)));
        all.push(Branch::Split {
            var: Var(0),
            bound: bound as i128,
            left,
            right: left + 1,
        });
    }
    Proof::Split { postorder: v(all) }
}

#[test]
fn a_split_tree_has_at_most_sixteen_bounds_on_a_path() {
    for depth in [1, 2, 15, 16] {
        assert_eq!(
            altered(half(), |c| c.proof = chain(depth)),
            Ok(()),
            "{depth}"
        );
    }
    assert_eq!(altered(half(), |c| c.proof = chain(17)), Err(Error::Split));
}

#[test]
fn a_split_tree_visits_each_node_once() {
    let edit = |change: fn(&mut Vec<Branch>)| {
        altered(half(), |c| {
            let Proof::Split { postorder } = chain(2) else {
                unreachable!()
            };
            let mut all = postorder.into_vec();
            change(&mut all);
            c.proof = Proof::Split { postorder: v(all) };
        })
    };
    assert_eq!(edit(|_| {}), Ok(()));
    assert_eq!(edit(|x| x.swap(0, 1)), Err(Error::Mismatch));
    assert_eq!(edit(|x| drop(x.pop())), Err(Error::Split));
    assert_eq!(edit(|x| x.clear()), Err(Error::Split));
    assert_eq!(edit(|x| x.truncate(1)), Err(Error::Split));
    let root = |var, bound, left, right| Branch::Split {
        var: Var(var),
        bound,
        left,
        right,
    };
    // The last node is the root, and its children are nodes 2 and 3.
    for (left, right, reason) in [
        (4, 3, Error::Split),
        (2, 9, Error::Split),
        (3, 3, Error::Split),
        (0, 3, Error::Split),
    ] {
        let answer = altered(half(), |c| {
            c.proof = chain(2);
            if let Proof::Split { postorder } = &mut c.proof {
                postorder[4] = root(0, 1, left, right);
            }
        });
        assert_eq!(answer, Err(reason), "{left} {right}");
    }
    let bound = |var, bound| {
        altered(half(), |c| {
            if let Proof::Split { postorder } = &mut c.proof {
                postorder[2] = root(var, bound, 0, 1);
            }
        })
    };
    assert_eq!(bound(0, 1), Err(Error::Mismatch));
    assert_eq!(bound(0, i128::MAX), Err(Error::Split));
    assert_eq!(bound(0, i128::MIN), Err(Error::Mismatch));
    assert_eq!(bound(5, 0), Err(Error::Unbound));
}

#[test]
fn a_real_variable_has_no_split() {
    let answer = moved(half(), |c| {
        c.graph["variables"][0]["var_type"] = "Real".into();
        for at in 0..2 {
            c.graph["constraints"][at]["theory"] = "QF_LRA".into();
        }
    });
    assert_eq!(answer, Err(Error::Split));
}

fn steps(clash: &mut Clash) -> &mut V<Step> {
    match &mut clash.proof {
        Proof::Derive(steps) => steps,
        _ => panic!("not a derivation"),
    }
}

#[test]
fn a_derivation_follows_each_rule() {
    let edit = |change: fn(&mut Clash)| altered(unlocked(), change);
    let wrong = Err(Error::Derivation);
    assert_eq!(edit(|c| drop(steps(c).pop())), wrong);
    assert_eq!(edit(|c| *steps(c) = v([])), wrong);
    assert_eq!(edit(|c| steps(c)[4].rule = Rule::ObligationBan), wrong);
    assert_eq!(
        edit(|c| steps(c)[4].conclusion = Formula::Modal(ban(c))),
        wrong
    );
    assert_eq!(edit(|c| steps(c)[4].earlier = v([3])), wrong);
    assert_eq!(edit(|c| steps(c)[4].earlier = v([3, 3])), wrong);
    assert_eq!(edit(|c| steps(c)[4].earlier = v([1, 3])), wrong);
    assert_eq!(edit(|c| steps(c)[4].earlier = v([2, 4])), wrong);
    assert_eq!(edit(|c| steps(c)[2].earlier = v([1])), wrong);
    assert_eq!(edit(|c| steps(c)[2].rule = Rule::Congruence), wrong);
    assert_eq!(edit(|c| steps(c)[0].rule = steps(c)[1].rule), wrong);
    assert_eq!(edit(|c| steps(c)[3].conclusion = Formula::False), wrong);
    // The ban in place of the permission has the same actor and action.
    assert_eq!(
        edit(|c| steps(c)[2].conclusion = Formula::Modal(ban(c))),
        wrong
    );
    assert_eq!(edit(|c| c.columns = v([Var(0)])), Err(Error::Type));
}

fn ban(clash: &mut Clash) -> Modal {
    match &steps(clash)[3].conclusion {
        Formula::Modal(ban) => *ban,
        _ => panic!("step 3 is the ban"),
    }
}

#[test]
fn norms_on_different_actions_do_not_clash() {
    let answer = moved(unlocked(), |c| {
        c.graph["constraints"][1]["expression"]["action"] = "insure".into();
    });
    assert_eq!(answer, Err(Error::Derivation));
}

#[test]
fn an_active_override_ends_the_clash() {
    for (kind, source, target) in [
        ("notwithstanding", "cl_2_grant", "cl_1_ban"),
        ("supersedes", "cl_1_ban", "cl_2_grant"),
        ("except_as_provided", "cl_2_grant", "cl_1_ban"),
        ("subject_to", "cl_1_ban", "cl_2_grant"),
    ] {
        let list = overriding(kind, source, target);
        let answer = moved(unlocked(), |c| c.graph["overrides"] = list);
        assert_eq!(answer, Err(Error::Support), "{kind}");
    }
}

/// Add a clause that is not in force.
fn waive(case: &mut Case) {
    let mut clause = case.graph["clauses"][0].clone();
    clause["clause_id"] = "cl_4_waiver".into();
    clause["clause_kind"] = "definition".into();
    case.graph["clauses"].list().push(clause);
    case.graph["coverage"]["total_normative_clauses"] = 4.into();
    case.graph["coverage"]["formalized_clauses"] = 4.into();
    case.inventory = case.inventory.replace(']', ",\"cl_4_waiver\"]");
}

#[test]
fn an_inactive_override_defeats_nothing() {
    let extra = |active: bool| {
        moved(unlocked(), |c| {
            waive(c);
            c.graph["overrides"] = overriding("notwithstanding", "cl_4_waiver", "cl_1_ban");
            if active {
                c.policy["contexts"][0]["edges"][0]["active"] = Json::parse(&c.inventory);
            }
        })
    };
    assert_eq!(extra(false), Ok(()));
    assert_eq!(extra(true), Err(Error::Support));
}

#[test]
fn an_override_step_states_a_declared_override_of_its_premise() {
    // The grant overrides a waiver that is not in force, so the clash remains.
    let judge_step = |kind: &str, premise: u32, target: u32| {
        let (mut case, mut found) = unlocked();
        waive(&mut case);
        case.graph["overrides"] = overriding(kind, "cl_2_grant", "cl_4_waiver");
        case.pin();
        let instance = case.decode(&mut Host::default(), &mut fuel()).unwrap();
        let mut names = (0..).map(Symbol);
        let id = names.find(|&x| instance.name(x) == Ok("ovr_1")).unwrap();
        let stated = Formula::Overridden(id, ClauseId(1), ClauseId(target));
        found.proof = unlock(&case);
        let mut all = std::mem::replace(steps(&mut found), v([])).into_vec();
        all.insert(4, step(Rule::Override(id), &[premise], stated));
        *steps(&mut found) = v(all);
        judge(&(case, found))
    };
    assert_eq!(judge_step("notwithstanding", 1, 3), Ok(()));
    assert_eq!(judge_step("supersedes", 2, 3), Ok(()));
    assert_eq!(
        judge_step("except_as_provided", 1, 3),
        Err(Error::Derivation)
    );
    assert_eq!(judge_step("notwithstanding", 3, 3), Err(Error::Derivation));
    assert_eq!(judge_step("notwithstanding", 1, 0), Err(Error::Derivation));
}

#[test]
fn an_override_names_known_clauses() {
    let case = refused(unlocked(), |c| {
        c.graph["overrides"] = overriding("notwithstanding", "cl_2_grant", "cl_9_none");
    });
    assert_eq!(case, Error::Unbound);
}

#[test]
fn each_deletion_has_a_true_model() {
    let edit = |change: fn(&mut Clash)| altered(escrow(), change);
    let set = |at: usize, x: [i128; 2]| altered(escrow(), |c| c.clause_drops[at].1 = numbers(&x));
    // The model breaks a kept row, or it also satisfies the dropped clause.
    assert_eq!(set(0, [60, 50]), Err(Error::Deletion));
    assert_eq!(set(1, [60, 41]), Err(Error::Deletion));
    assert_eq!(set(2, [59, 50]), Err(Error::Deletion));
    assert_eq!(
        altered(escrow(), |c| c.clause_drops[0].1 = numbers(&[50])),
        Err(Error::Model)
    );
    assert_eq!(
        altered(escrow(), |c| c.clause_drops[0].1 = model(&[])),
        Err(Error::Model)
    );
    assert_eq!(edit(|c| drop(c.clause_drops.pop())), Err(Error::Deletion));
    assert_eq!(edit(|c| c.clause_drops.swap(0, 1)), Err(Error::Deletion));
    let sort = |x| altered(escrow(), |c| c.clause_drops[0].1 = model(&[x, x]));
    assert_eq!(sort(Value::Bool(true)), Err(Error::Type));
    // A split proof does not show that each row is needed.
    assert_eq!(
        altered(half(), |c| c.row_drops = v([])),
        Err(Error::Deletion)
    );
    assert_eq!(
        altered(half(), |c| c.row_drops[0].1 = numbers(&[0])),
        Err(Error::Deletion)
    );
    let third = Value::Number(Fraction { num: 1, den: 3 });
    assert_eq!(
        altered(half(), |c| c.row_drops[0].1 = model(&[third])),
        Err(Error::Type)
    );
}

/// `must ship` against `must not ship`, with no variable.
fn plain() -> (Case, Clash) {
    let case = Case::new(
        &[("cl_1_ban", "prohibition"), ("cl_2_duty", "obligation")],
        "[]",
        &[
            norm("c_1", "cl_1_ban", "prohibited", &[]),
            norm("c_2", "cl_2_duty", "obligatory", &[]),
        ],
        "[]",
    );
    let drops = vec![model(&[]), model(&[])];
    let found = clash(&[0, 1], &[0, 1], 0, refuse(&case), drops, vec![]);
    (case, found)
}

/// Let the ban in row 0 refuse the duty in row 1.
fn refuse(case: &Case) -> Proof {
    let instance = case.decode(&mut Host::default(), &mut fuel()).unwrap();
    let (ban, duty) = (atom(&instance, 0), atom(&instance, 1));
    assert_eq!((ban.op, duty.op), (Op::F, Op::O));
    Proof::Derive(v([
        step(Rule::Axiom(RowId(0)), &[], Formula::Modal(ban)),
        step(Rule::Axiom(RowId(1)), &[], Formula::Modal(duty)),
        step(Rule::ObligationBan, &[0, 1], Formula::False),
    ]))
}

#[test]
fn a_core_without_variables_has_empty_models() {
    let (mut case, mut found) = plain();
    case.graph["variables"] = Json::parse(r#"[{"name":"spare","var_type":"Int"}]"#);
    found.proof = refuse(&case);
    found.clause_drops[0].1 = numbers(&[7]);
    let mut host = Host::default();
    let instance = case.decode(&mut host, &mut fuel()).unwrap();
    let bundle = emit(&instance, &found, &mut fuel()).unwrap();
    assert_eq!(replay(&instance, &bundle, &mut host, &mut fuel()), Ok(()));
    let finding = Json::parse(std::str::from_utf8(&bundle.finding).unwrap());
    let checks = &finding["dropped_witness_checks"];
    for at in 0..2 {
        assert_eq!(checks[at]["witness_assignment"], Json::List(vec![]));
    }
}

#[test]
fn a_ban_ends_a_duty_only_when_it_covers_each_day() {
    // The duty can be met on 1 or 2 March.
    let windows = |ban: &str, after: bool| {
        let first = r#"{"row":"c_1","first_day":"2026-03-01","#;
        let ban = match ban {
            "part" => format!(r#"{first}"last_day":"2026-03-01","choices":["ship_1"]}},"#),
            "all" => {
                format!(r#"{first}"last_day":"2026-03-02","choices":["ship_1","ship_2"]}},"#)
            }
            // A ban without a window covers each day, and it reads the same variables.
            _ => String::new(),
        };
        let list = format!(
            r#"[{ban}{{"row":"c_2","first_day":"2026-03-01","last_day":"2026-03-02",
            "choices":["ship_1","ship_2"]}}]"#
        );
        let (mut case, mut found) = plain();
        case.graph["variables"] = Json::parse(
            r#"[{"name":"ship_1","var_type":"Bool"},{"name":"ship_2","var_type":"Bool"}]"#,
        );
        case.policy["contexts"][0]["windows"] = Json::parse(&list);
        let ships = |yes| model(&[Value::Bool(false), Value::Bool(yes)]);
        found.clause_drops[0].1 = ships(true);
        found.clause_drops[1].1 = ships(after);
        found.proof = refuse(&case);
        judge(&(case, found))
    };
    assert_eq!(windows("all", false), Ok(()));
    assert_eq!(windows("part", false), Err(Error::Derivation));
    assert_eq!(windows("open", false), Ok(()));
    // Without the duty, the ban still refuses a shipment on 2 March.
    assert_eq!(windows("all", true), Err(Error::Deletion));
    assert_eq!(windows("open", true), Err(Error::Deletion));
}

#[test]
fn a_path_follows_the_policy() {
    let path = |edges: &'static [u32]| {
        altered(escrow(), |c| {
            c.path = Path {
                edges: v(edges.iter().copied()),
            }
        })
    };
    assert_eq!(path(&[]), Err(Error::Transition));
    assert_eq!(path(&[1]), Err(Error::Transition));
    assert_eq!(path(&[0, 0]), Err(Error::Transition));
    assert_eq!(
        altered(escrow(), |c| c.context = ContextId(1)),
        Err(Error::Unbound)
    );

    let policy = |change: fn(&mut Json)| moved(escrow(), |c| change(&mut c.policy["contexts"][0]));
    assert_eq!(
        policy(|x| x["states"][1]["day"] = "2025-12-31".into()),
        Err(Error::Transition)
    );
    assert_eq!(
        policy(|x| x["targets"] = Json::List(vec![])),
        Err(Error::Syntax)
    );
    assert_eq!(
        policy(|x| x["targets"][0] = "initial".into()),
        Err(Error::Transition)
    );
    assert_eq!(
        policy(|x| x["edges"][0]["to"] = "nowhere".into()),
        Err(Error::Unbound)
    );
    assert_eq!(
        policy(|x| x["edges"][0]["to"] = "initial".into()),
        Err(Error::Transition)
    );
    // A clause that is not active at the target cannot be in the core.
    let fewer = policy(|x| drop(x["edges"][0]["active"].list().pop()));
    assert_eq!(fewer, Err(Error::Support));
    // Both days move before the date of the agreement.
    let both = policy(|x| {
        for at in 0..2 {
            x["states"][at]["day"] = "2025-12-31".into();
        }
    });
    assert_eq!(both, Err(Error::Transition));
}

/// The outcome of a context cannot depend on which open edge a caller takes.
#[test]
fn a_context_has_one_set_of_duties() {
    let vip = |fact: bool| {
        Json::parse(&format!(
            r#"[{{"lhs":"vip","rhs_literal":"{fact}","negated":false}}]"#
        ))
    };
    let run = |to: &str, fewer: bool, open: bool, at: usize| {
        let (mut case, mut found) = unlocked();
        let context = &mut case.policy["contexts"][0];
        let mut late = context["states"][1].clone();
        late["key"] = "late".into();
        late["valuation"] = Json::parse(r#"[{"var":"vip","bool_val":true}]"#);
        context["states"].list().push(late);
        context["targets"].list().push("late".into());
        let mut other = context["edges"][0].clone();
        other["to"] = to.into();
        if fewer {
            other["active"].list().pop();
        }
        if to == "late" {
            other["guards"] = vip(open);
        }
        context["edges"].list().insert(at, other);
        case.decode(&mut Host::default(), &mut fuel())?;
        found.proof = unlock(&case);
        judge(&(case, found))
    };
    for at in [0, 1] {
        for to in ["closing", "late"] {
            // The clash uses the first edge, which must still reach its own target.
            if (to, at) != ("late", 0) {
                assert_eq!(run(to, false, true, at), Ok(()));
            }
            assert_eq!(run(to, true, true, at), Err(Error::Transition));
        }
    }
    // A closed edge never decides what is in force.
    assert_eq!(run("late", true, false, 1), Ok(()));
}

#[test]
fn a_guard_holds_in_the_reached_state() {
    let guarded = |fact: bool| {
        moved(unlocked(), |c| {
            let context = &mut c.policy["contexts"][0];
            context["edges"][0]["guards"] =
                Json::parse(r#"[{"lhs":"vip","rhs_literal":"true","negated":false}]"#);
            context["states"][1]["valuation"] =
                Json::parse(&format!(r#"[{{"var":"vip","bool_val":{fact}}}]"#));
        })
    };
    assert_eq!(guarded(false), Err(Error::Transition));
    // The state fixes the fact, so no model without the VIP clause exists.
    assert_eq!(guarded(true), Err(Error::Model));
}

#[test]
fn a_model_satisfies_each_active_row() {
    let (case, found) = escrow();
    let instance = case.decode(&mut Host::default(), &mut fuel()).unwrap();
    let check = |keep: &[u32], values: &[i128]| {
        let keep: Vec<_> = keep.iter().map(|&x| ClauseId(x)).collect();
        let values = numbers(values);
        check_model(
            &instance,
            ContextId(0),
            &found.path,
            &keep,
            &values,
            &mut fuel(),
        )
    };
    assert_eq!(check(&[0, 1], &[60, 50]), Ok(()));
    assert_eq!(check(&[0, 1, 2], &[60, 50]), Err(Error::Model));
    assert_eq!(check(&[0, 1, 2], &[60, 40]), Err(Error::Model));
    assert_eq!(check(&[0, 1], &[60]), Err(Error::Model));
    assert_eq!(check(&[0, 9], &[60, 50]), Err(Error::Support));
}

fn refused(case: (Case, Clash), change: impl FnOnce(&mut Case)) -> Error {
    let mut case = case.0;
    change(&mut case);
    case.pin();
    let answer = case.decode(&mut Host::default(), &mut fuel());
    answer.expect_err("the graph is wrong")
}

#[test]
fn a_literal_has_the_sort_of_its_variable() {
    let vip = |literal: &str| {
        refused(unlocked(), |c| {
            c.graph["constraints"][2]["expression"]["rhs_literal"] = literal.into();
        })
    };
    for literal in ["True", "1", "yes", "", " true", "true\n"] {
        assert_eq!(vip(literal), Error::Type, "{literal:?}");
    }
    let real = refused(half(), |c| {
        c.graph["variables"][0]["var_type"] = "Real".into()
    });
    assert_eq!(real, Error::Type);
    let unknown = refused(half(), |c| c.graph["variables"][0]["name"] = "m".into());
    assert_eq!(unknown, Error::Unbound);
}

#[test]
fn an_inventory_is_independent_and_complete() {
    let change = |text: &'static str| refused(escrow(), |c| c.inventory = text.into());
    assert_eq!(change("[]"), Error::Inventory);
    assert_eq!(change(r#"["cl_1_buyer","cl_2_tax"]"#), Error::Inventory);
    assert_eq!(
        change(r#"["cl_1_buyer","cl_2_tax","cl_3_cap","cl_4"]"#),
        Error::Inventory
    );
    // The population cannot be the contract itself.
    let mut case = escrow().0;
    case.graph["coverage"]["population_digest_sha256"] = hex(CONTRACT).as_str().into();
    let answer = case.decode(&mut Host::default(), &mut fuel());
    assert_eq!(answer.expect_err("the digest differs"), Error::Inventory);
    let share = refused(escrow(), |c| {
        c.graph["coverage"]["formalized_clauses"] = 2.into()
    });
    assert_eq!(share, Error::Inventory);
    let silent = refused(escrow(), |c| drop(c.graph["constraints"].list().pop()));
    assert_eq!(silent, Error::Inventory);
}

#[test]
fn the_rfc_examples_keep_their_structural_findings() {
    let mut kinds = vec![];
    for mut case in examples() {
        let instance = case.decode(&mut Host::default(), &mut fuel()).unwrap();
        let bytes = graph(&instance, &[], &mut fuel()).unwrap();
        let written = Json::parse(std::str::from_utf8(&bytes).unwrap());
        assert_eq!(written["findings"], case.graph["findings"]);
        let findings = case.graph["findings"].list().iter();
        kinds.extend(findings.map(|x| x["kind"].text().to_owned()));
    }
    assert_eq!(kinds, ["shadowed_term", "dangling_override"]);
}

#[test]
fn a_gap_without_its_finding_is_refused() {
    let case = || (examples().remove(1), escrow().1);
    assert_eq!(
        refused(case(), |c| drop(c.graph["findings"].list().pop())),
        Error::Inventory
    );
    let other = refused(case(), |c| {
        c.graph["findings"][1]["dangling_target"] = "Exhibit C".into()
    });
    assert_eq!(other, Error::Inventory);
}

#[test]
fn a_shadowing_term_has_the_same_folded_name() {
    let named = |outer: &str, inner: &str| {
        let mut case = examples().remove(1);
        case.graph["defined_terms"][0]["canonical_term"] = outer.into();
        case.graph["defined_terms"][1]["canonical_term"] = inner.into();
        case.graph["findings"][0]["canonical_term"] = inner.into();
        case.pin();
        case.decode(&mut Host::default(), &mut fuel()).map(|_| ())
    };
    assert_eq!(named("Notice Period", "NOTICE period"), Ok(()));
    assert_eq!(named("Straße", "STRASSE"), Ok(()));
    assert_eq!(named("\u{c9}tat", "e\u{301}tat"), Ok(()));
    assert_eq!(named("Notice Period", "Notice Term"), Err(Error::Syntax));
}

/// A path in a clause names nodes, and it cannot bring in the term of a peer document.
#[test]
fn a_document_wide_term_stays_in_its_document() {
    let term = |kind: &str, home: &str, path: &str| {
        let mut case = escrow().0;
        let mut peer = case.graph["documents"][0].clone();
        peer["artifact_id"] = "peer.txt".into();
        peer["source_id"] = "peer.txt".into();
        case.graph["documents"].list().push(peer);
        case.graph["clauses"][1]["artifact_id"] = home.into();
        case.graph["clauses"][1]["scope_path"] = Json::parse(path);
        case.graph["defined_terms"] = Json::parse(&format!(
            r#"[{{"term_id":"term_a","canonical_term":"Rate","scope_kind":"{kind}",
            "scope_node_id":"doc","definition_clause_id":"cl_1_buyer"}}]"#
        ));
        case.graph["term_references"] = Json::parse(
            r#"[{"ref_id":"tref_a","clause_id":"cl_2_tax","surface_text":"Rate","resolved_term_id":"term_a"}]"#,
        );
        case.pin();
        case.decode(&mut Host::default(), &mut fuel()).map(|_| ())
    };
    let (own, peer) = ("agreement.txt", "peer.txt");
    let absent = Err(Error::Inventory);
    for path in [r#"["doc"]"#, r#"["art","doc"]"#, r#"["art"]"#] {
        assert_eq!(term("document_wide", own, path), Ok(()));
        assert_eq!(term("document_wide", peer, path), absent);
        // A narrower term applies where the path names its node.
        let named = if path.contains("doc") { Ok(()) } else { absent };
        assert_eq!(term("article_scoped", own, path), named);
        assert_eq!(term("section_scoped", own, path), named);
    }
}

fn linear(terms: &[(u32, i128)], rhs: i128) -> weavon_proof_check::norm::Linear {
    weavon_proof_check::norm::Linear {
        terms: v(terms.iter().map(|&(var, n)| (Var(var), n.into()))),
        rhs: rhs.into(),
        strict: false,
    }
}

#[test]
fn a_linear_proof_replays_without_a_case() {
    let sorts = [Sort::Real, Sort::Real, Sort::Bool, Sort::Int];
    let high = linear(&[(0, -1)], -60);
    let tax = linear(&[(1, -1)], -50);
    let cap = linear(&[(1, 1), (0, 1)], 100);
    let farkas = |weights: &[i128]| {
        Proof::Farkas(Dual {
            multipliers: v(weights.iter().map(|&n| Fraction::from(n))),
            rhs: (-10).into(),
            strict: false,
        })
    };
    let run = |rows: &[&weavon_proof_check::norm::Linear], columns: &[u32], proof, minimal| {
        let columns: Vec<_> = columns.iter().map(|&x| Var(x)).collect();
        check_linear(&sorts, rows, &columns, &proof, minimal, &mut fuel())
    };
    let core = [&high, &tax, &cap];
    for columns in [[0, 1], [1, 0]] {
        assert_eq!(run(&core, &columns, farkas(&[1, 1, 1]), true), Ok(()));
    }
    let wrong = run(&core, &[0, 1], farkas(&[1, 1, 2]), false);
    assert_eq!(wrong, Err(Error::Mismatch));
    // A spare row is true, and it is not part of a minimal core.
    let spare = [&high, &tax, &cap, &high];
    let weights = || farkas(&[1, 1, 1, 0]);
    assert_eq!(run(&spare, &[0, 1], weights(), false), Ok(()));
    assert_eq!(run(&spare, &[0, 1], weights(), true), Err(Error::Support));

    let ones = || farkas(&[1, 1, 1]);
    assert_eq!(run(&core, &[0], ones(), false), Err(Error::Unbound));
    assert_eq!(run(&core, &[0, 1, 9], ones(), false), Err(Error::Unbound));
    assert_eq!(run(&core, &[0, 1, 1], ones(), false), Err(Error::Type));
    assert_eq!(run(&core, &[0, 1, 2], ones(), false), Err(Error::Type));
    let twice = linear(&[(1, 1), (0, 1), (0, 1)], 100);
    let zero = linear(&[(1, 1), (0, 0)], 100);
    for row in [&twice, &zero] {
        let rows = [&high, &tax, row];
        assert_eq!(run(&rows, &[0, 1], ones(), false), Err(Error::Type));
    }
    let derived = Proof::Derive(v([]));
    assert_eq!(run(&core, &[0, 1], derived, false), Err(Error::Evidence));

    // `2n <= 1` and `2n >= 1` need an integer variable.
    for (var, answer) in [(3, Ok(())), (0, Err(Error::Split))] {
        let (low, high) = (linear(&[(var, 2)], 1), linear(&[(var, -2)], -1));
        let leaf = |weights: [i128; 3]| {
            Branch::Leaf(Dual {
                multipliers: v(weights.map(Fraction::from)),
                rhs: (-1).into(),
                strict: false,
            })
        };
        let split = Branch::Split {
            var: Var(var),
            bound: 0,
            left: 0,
            right: 1,
        };
        let postorder = v([leaf([0, 1, 2]), leaf([1, 0, 2]), split]);
        let proof = Proof::Split { postorder };
        assert_eq!(run(&[&low, &high], &[var], proof, true), answer);
    }
}

#[test]
fn a_written_coverage_block_is_accepted() {
    let write = |clauses: &str, inventory: &str| {
        let block = coverage(
            clauses.as_bytes(),
            inventory.as_bytes(),
            "independent.fixture",
            &mut fuel(),
        )?;
        Ok::<_, Error>(Json::parse(std::str::from_utf8(&block).unwrap()))
    };
    for mut case in examples() {
        let written = write(&case.graph["clauses"].write(), &case.inventory).unwrap();
        for key in ["formalized_clauses", "applicability"] {
            assert_eq!(written[key], case.graph["coverage"][key]);
        }
        case.graph["coverage"] = written;
        assert!(case.decode(&mut Host::default(), &mut fuel()).is_ok());
    }
    let clause = |at: usize, status: &str| {
        format!(
            r#"{{"clause_id":"cl_{at:03}","clause_kind":"obligation","formalization_status":"{status}"}}"#
        )
    };
    let share = |formalized: usize, total: usize| {
        let status = |at| match at {
            _ if at < formalized => "formalized",
            _ if at % 2 == 0 => "partially_formalized",
            _ => "out_of_fragment",
        };
        let clauses: Vec<_> = (0..total).map(|at| clause(at, status(at))).collect();
        let ids: Vec<_> = (0..total).map(|at| format!("\"cl_{at:03}\"")).collect();
        let list = |all: Vec<String>| format!("[{}]", all.join(","));
        let block = write(&list(clauses), &list(ids)).unwrap();
        assert_eq!(block["total_normative_clauses"].text(), total.to_string());
        block["formalized_share"].write()
    };
    for (formalized, total, expected) in [
        (0, 3, "0"),
        (3, 3, "1"),
        (4, 5, "0.8"),
        (1, 3, "0.3333333"),
        (2, 3, "0.6666667"),
        (1, 100, "0.01"),
        // Both ties go to the even digit.
        (1, 256, "0.0039062"),
        (3, 256, "0.0117188"),
        (0, 0, "0"),
    ] {
        assert_eq!(share(formalized, total), expected, "{formalized} {total}");
    }
    let one = format!("[{}]", clause(0, "formalized"));
    let refused = |clauses: &str, inventory| write(clauses, inventory).unwrap_err();
    assert_eq!(refused(&one, "[]"), Error::Inventory);
    assert_eq!(refused(&one, r#"["cl_000","cl_001"]"#), Error::Inventory);
    assert_eq!(refused(&one, r#"["cl_000","cl_000"]"#), Error::Syntax);
    let heading = one.replace("obligation", "structural_non_normative");
    assert_eq!(refused(&heading, r#"["cl_000"]"#), Error::Inventory);
}

#[test]
fn a_graph_holds_its_replayed_clash() {
    for (method, text) in graphs() {
        let graph = Json::parse(&text);
        let finding = &graph["findings"][0];
        assert_eq!(finding["kind"].text(), "norm_clash");
        assert_eq!(finding["refutation"]["kind"].text(), method);
        assert_eq!(graph.write(), text);
    }
}

#[test]
fn a_graph_that_already_claims_a_clash_is_refused() {
    let text = graphs().remove(0).1;
    let answer = refused(escrow(), |c| c.graph = Json::parse(&text));
    assert_eq!(answer, Error::Evidence);
}

#[test]
fn the_readme_shows_the_escrow_policy() {
    let readme = include_str!("../../README.md");
    let (_, rest) = readme.split_once("```json\n").unwrap();
    let (policy, _) = rest.split_once("```").unwrap();
    assert_eq!(Json::parse(policy), escrow().0.policy);
}
