use lf_core::date::SimDate;
use lf_core::id::{
    EstablishmentId, FormationId, OrgTypeId, PeopleAccountId, StateId, StockAccountId, Table,
};
use lf_military::org::{
    CommandKind, Formation, Headquarters, OrgError, OrgType, Organization, Status,
};
use proptest::prelude::*;

const TOP: OrgTypeId = OrgTypeId(0);
const CORPS: OrgTypeId = OrgTypeId(1);
const BRIGADE: OrgTypeId = OrgTypeId(2);

fn types() -> Table<OrgTypeId, OrgType> {
    let kind = |key: &str, parents: &[OrgTypeId], commands: bool| OrgType {
        key: key.to_owned(),
        name: key.to_owned(),
        parents: parents.to_vec(),
        headquarters: commands.then(|| Headquarters {
            capacity: 8,
            delay_days: 2,
            may: Vec::new(),
        }),
    };
    [
        kind("top", &[], true),
        // Корпус может временно руководить другим корпусом.
        kind("corps", &[TOP, CORPS], true),
        kind("brigade", &[CORPS, TOP], false),
    ]
    .into_iter()
    .collect()
}

fn day(number: i32) -> SimDate {
    SimDate::from_days(number)
}

fn unit(key: &str, kind: OrgTypeId, state: u32) -> Formation {
    Formation {
        key: key.to_owned(),
        name: key.to_owned(),
        state: StateId(state),
        kind,
        establishment: EstablishmentId(0),
        status: Status::Active,
        formed: None,
        disbanded: None,
        origin: Vec::new(),
        people: PeopleAccountId(0),
        goods: StockAccountId(0),
    }
}

struct Army {
    types: Table<OrgTypeId, OrgType>,
    org: Organization,
}

impl Army {
    /// Командование, корпуса «a» и «b», бригады «1» и «2» в корпусе «a».
    fn sample() -> (Self, [FormationId; 5]) {
        let mut army = Self {
            types: types(),
            org: Organization::default(),
        };
        let top = army.add("top", TOP, None);
        let a = army.add("a", CORPS, Some(top));
        let b = army.add("b", CORPS, Some(top));
        let first = army.add("1", BRIGADE, Some(a));
        let second = army.add("2", BRIGADE, Some(a));
        (army, [top, a, b, first, second])
    }

    fn add(&mut self, key: &str, kind: OrgTypeId, senior: Option<FormationId>) -> FormationId {
        let seniors: Vec<_> = senior
            .map(|id| (CommandKind::Administrative, id))
            .into_iter()
            .collect();
        self.org
            .create(&self.types, unit(key, kind, 0), &seniors, day(0))
            .unwrap()
    }

    /// Дерево на дату: глубина и ключ.
    fn tree(&self, date: i32) -> Vec<(usize, &str)> {
        let structure = self.org.structure(day(date));
        structure
            .tree()
            .into_iter()
            .map(|(depth, id)| (depth, self.org.formations()[id].key.as_str()))
            .collect()
    }

    fn reassign(
        &mut self,
        junior: FormationId,
        kind: CommandKind,
        senior: Option<FormationId>,
        date: i32,
    ) -> Result<(), OrgError> {
        self.org
            .reassign(&self.types, junior, kind, senior, day(date))
    }
}

#[test]
fn structure_on_any_date() {
    let (mut army, [top, a, b, first, second]) = Army::sample();
    army.reassign(first, CommandKind::Administrative, Some(b), 10)
        .unwrap();
    army.reassign(second, CommandKind::Operational, Some(b), 20)
        .unwrap();
    let third = Formation {
        formed: Some(day(30)),
        ..unit("3", BRIGADE, 0)
    };
    let seniors = [(CommandKind::Administrative, a)];
    army.org
        .create(&army.types, third, &seniors, day(30))
        .unwrap();

    let before = [(0, "top"), (1, "a"), (2, "1"), (2, "2"), (1, "b")];
    let moved = [(0, "top"), (1, "a"), (2, "2"), (1, "b"), (2, "1")];
    let lent = [(0, "top"), (1, "a"), (1, "b"), (2, "1"), (2, "2")];
    let grown = [(0, "top"), (1, "a"), (2, "3"), (1, "b"), (2, "1"), (2, "2")];
    for (date, expected) in [
        (0, &before[..]),
        (9, &before),
        (10, &moved),
        (19, &moved),
        (20, &lent),
        (29, &lent),
        (30, &grown),
    ] {
        assert_eq!(army.tree(date), expected, "день {date}");
    }

    // Передача в оперативное подчинение не меняет того, кто снабжает.
    let structure = army.org.structure(day(20));
    assert_eq!(structure.chief(second), Some(b));
    assert_eq!(structure.supplier(second), Some(a));
    assert_eq!(structure.supplier(top), None);
    assert_eq!(structure.juniors(b), [first, second]);

    let history = army.org.links(first);
    let dates: Vec<_> = history
        .iter()
        .map(|l| (l.senior, l.from, l.until))
        .collect();
    assert_eq!(
        dates,
        [(a, day(0), Some(day(10))), (b, day(10), None)],
        "прежняя связь закрыта датой, а не удалена"
    );
}

#[test]
fn support_changes_the_supplier_only() {
    let (mut army, [_, a, b, first, _]) = Army::sample();
    army.reassign(first, CommandKind::Support, Some(b), 5)
        .unwrap();
    let structure = army.org.structure(day(5));
    assert_eq!(structure.chief(first), Some(a));
    assert_eq!(structure.supplier(first), Some(b));
    army.reassign(first, CommandKind::Support, None, 8).unwrap();
    assert_eq!(army.org.structure(day(8)).supplier(first), Some(a));
}

#[test]
fn no_cycles_and_one_senior() {
    let (mut army, [top, a, b, first, second]) = Army::sample();
    let untouched = army.org.clone();
    army.reassign(b, CommandKind::Operational, Some(a), 5)
        .unwrap();
    let error = army
        .reassign(a, CommandKind::Operational, Some(b), 6)
        .unwrap_err();
    assert!(matches!(error, OrgError::Cycle { .. }), "{error}");
    let text = error.to_string();
    assert!(text.contains("«a»") && text.contains("«b»"), "{text}");
    army.reassign(b, CommandKind::Operational, None, 5).unwrap();
    assert_eq!(
        army.org, untouched,
        "связь, которая не действовала ни дня, исчезает"
    );

    // Круг через два уровня: командование под корпусом, который подчинён ему же.
    let error = army
        .reassign(top, CommandKind::Support, Some(first), 5)
        .unwrap_err();
    assert!(matches!(error, OrgError::Cycle { .. }), "{error}");

    let error = army
        .reassign(first, CommandKind::Operational, Some(second), 5)
        .unwrap_err();
    assert!(matches!(error, OrgError::WrongSenior { .. }), "{error}");

    let twice = [
        (CommandKind::Administrative, a),
        (CommandKind::Administrative, b),
    ];
    let error = army
        .org
        .create(&army.types, unit("4", BRIGADE, 0), &twice, day(5))
        .unwrap_err();
    assert!(matches!(error, OrgError::TwoSeniors { .. }), "{error}");

    let seniors = [(CommandKind::Administrative, a)];
    let error = army
        .org
        .create(&army.types, unit("4", BRIGADE, 1), &seniors, day(5))
        .unwrap_err();
    assert!(matches!(error, OrgError::OtherState { .. }), "{error}");
    assert_eq!(army.org, untouched, "отказ ничего не меняет");
}

/// Временная связь скрывает круг, который появится, когда она закончится.
#[test]
fn a_cycle_that_appears_later_is_refused_now() {
    let (mut army, [_, a, b, ..]) = Army::sample();
    let c = army.add("c", CORPS, None);
    army.reassign(a, CommandKind::Operational, Some(b), 1)
        .unwrap();
    army.org
        .group(&army.types, c, &[a], day(2), day(40))
        .unwrap();
    // До 40-го дня «a» под «c», а потом снова под «b».
    let error = army
        .reassign(b, CommandKind::Operational, Some(a), 10)
        .unwrap_err();
    assert!(matches!(error, OrgError::Cycle { .. }), "{error}");
}

/// Круг проходит не через первое изменённое подразделение, а рядом с ним.
#[test]
fn a_cycle_beside_the_path_is_refused() {
    let (mut army, [_, a, b, ..]) = Army::sample();
    let under_b = army.add("c", CORPS, Some(b));
    let error = army
        .org
        .group(&army.types, under_b, &[a, b], day(2), day(40))
        .unwrap_err();
    assert!(matches!(error, OrgError::Cycle { .. }), "{error}");
}

#[test]
fn temporary_group_ends_itself() {
    let (mut army, [top, _, b, first, second]) = Army::sample();
    let third = army.add("3", BRIGADE, Some(top));
    let members = [first, second, third];
    let (from, until) = (day(100), day(160));
    army.org
        .group(&army.types, b, &members, from, until)
        .unwrap();
    let chiefs = |date: i32| {
        let structure = army.org.structure(day(date));
        members.map(|id| structure.chief(id))
    };
    let usual = chiefs(99);
    assert_ne!(usual, [Some(b); 3]);
    assert_eq!(chiefs(100), [Some(b); 3]);
    assert_eq!(chiefs(159), [Some(b); 3]);
    assert_eq!(chiefs(160), usual);

    let busy = army
        .org
        .group(&army.types, top, &[first], day(120), day(130))
        .unwrap_err();
    assert!(matches!(busy, OrgError::TwoSeniors { .. }), "{busy}");
    let empty = army
        .org
        .group(&army.types, top, &[first], day(200), day(200))
        .unwrap_err();
    assert!(matches!(empty, OrgError::EmptyPeriod { .. }), "{empty}");
}

#[test]
fn merge_and_split_keep_history() {
    let (mut army, [_, a, _, first, second]) = Army::sample();
    let refused = army.org.begin_disband(a, day(49)).unwrap_err();
    assert!(matches!(refused, OrgError::HasJuniors { .. }), "{refused}");

    let merged = Formation {
        status: Status::Forming,
        formed: Some(day(50)),
        origin: vec![first, second],
        ..unit("12", BRIGADE, 0)
    };
    let seniors = [(CommandKind::Administrative, a)];
    let merged = army
        .org
        .create(&army.types, merged, &seniors, day(50))
        .unwrap();
    for id in [first, second] {
        army.org.begin_disband(id, day(50)).unwrap();
        assert_eq!(army.org.formations()[id].status, Status::Disbanding);
        army.org.finish_disband(id, day(52)).unwrap();
    }
    assert_eq!(army.org.formations().len(), 6, "строки не удаляются");
    for id in [first, second] {
        let old = &army.org.formations()[id];
        assert_eq!(old.status, Status::Disbanded);
        assert_eq!(old.disbanded, Some(day(52)));
        assert_eq!(army.org.successors(id), [merged]);
        assert!(!army.org.exists(id, day(52)) && army.org.exists(id, day(51)));
    }
    assert!(!army.org.exists(merged, day(49)));
    assert_eq!(army.org.structure(day(52)).juniors(a), [merged]);
    let late = army.reassign(first, CommandKind::Administrative, Some(a), 60);
    assert!(matches!(late, Err(OrgError::Gone { .. })));

    let parts = ["12a", "12b"].map(|key| {
        let part = Formation {
            formed: Some(day(70)),
            origin: vec![merged],
            ..unit(key, BRIGADE, 0)
        };
        army.org
            .create(&army.types, part, &seniors, day(70))
            .unwrap()
    });
    assert_eq!(army.org.successors(merged), parts);
}

#[derive(Debug, Clone)]
enum Change {
    Create(u32, u32),
    Reassign(u32, u8, Option<u32>),
    Group(u32, Vec<u32>, i32),
    Disband(u32),
}

fn change() -> impl Strategy<Value = Change> {
    let any = 0u32..40;
    prop_oneof![
        3 => (0u32..3, any.clone()).prop_map(|(kind, senior)| Change::Create(kind, senior)),
        5 => (any.clone(), 0u8..4, proptest::option::weighted(0.8, any.clone()))
            .prop_map(|(junior, kind, senior)| Change::Reassign(junior, kind, senior)),
        2 => (any.clone(), proptest::collection::vec(any.clone(), 1..4), 1i32..40)
            .prop_map(|(senior, members, days)| Change::Group(senior, members, days)),
        2 => any.prop_map(Change::Disband),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn random_reorganisations(changes in proptest::collection::vec((change(), 0i32..5), 30)) {
        let types = types();
        let mut org = Organization::default();
        let mut now = day(0);
        let mut accepted = 0;
        for (change, pause) in changes {
            now = now.add_days(pause);
            let count = org.formations().len() as u32;
            let pick = |number: u32| FormationId(number % count.max(1));
            let before = org.clone();
            let result = match change {
                Change::Create(kind, senior) => {
                    let seniors = [(CommandKind::Administrative, pick(senior))];
                    let seniors = if count == 0 { &[][..] } else { &seniors };
                    let formation = Formation {
                        formed: Some(now),
                        ..unit("x", OrgTypeId(kind), 0)
                    };
                    org.create(&types, formation, seniors, now).map(|_| ())
                }
                _ if count == 0 => continue,
                Change::Reassign(junior, kind, senior) => {
                    let kind = CommandKind::ALL[usize::from(kind)];
                    org.reassign(&types, pick(junior), kind, senior.map(pick), now)
                }
                Change::Group(senior, members, days) => {
                    let members: Vec<_> = members.into_iter().map(pick).collect();
                    org.group(&types, pick(senior), &members, now, now.add_days(days))
                }
                Change::Disband(id) => org
                    .begin_disband(pick(id), now)
                    .and_then(|()| org.finish_disband(pick(id), now)),
            };
            if result.is_err() {
                prop_assert_eq!(&org, &before, "отказ ничего не меняет");
                continue;
            }
            accepted += 1;
            // Связи с концом в будущем меняют структуру сами, поэтому смотрим и вперёд.
            for ahead in 0..45 {
                check(&org, now.add_days(ahead))?;
            }
        }
        prop_assert!(accepted > 0);
    }
}

fn check(org: &Organization, date: SimDate) -> Result<(), TestCaseError> {
    let structure = org.structure(date);
    for (id, formation) in org.formations().iter() {
        for kind in CommandKind::ALL {
            let links = org.links(id).iter();
            let active = links.filter(|link| link.kind == kind && link.active_on(date));
            let count = active.count();
            prop_assert!(count <= 1, "два вышестоящих одного вида");
            let gone = formation.disbanded.is_some_and(|end| end <= date);
            prop_assert!(!gone || count == 0, "у расформированного есть связь");
        }
        for senior in [structure.chief(id), structure.supplier(id)] {
            prop_assert!(senior.is_none_or(|senior| org.exists(senior, date)));
        }
        type Up<'a> = &'a dyn Fn(FormationId) -> Option<FormationId>;
        let ups: [Up<'_>; 2] = [&|id| structure.chief(id), &|id| structure.supplier(id)];
        for up in ups {
            let mut at = id;
            for step in 0.. {
                let Some(next) = up(at) else { break };
                prop_assert!(step < org.formations().len(), "замкнутый круг");
                at = next;
            }
        }
    }
    let shown = structure.tree().len();
    let alive = org.formations().iter();
    let alive = alive.filter(|(id, _)| org.exists(*id, date)).count();
    prop_assert_eq!(shown, alive, "в дереве все, кто существует");
    Ok(())
}
