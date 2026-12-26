use lf_core::date::SimDate;
use lf_core::id::{
    EquipmentId, EstablishmentId, FormationId, GoodId, OrgTypeId, PeopleAccountId, StateId,
    StockAccountId,
};
use lf_core::num::{Amount, Qty, Share};
use lf_military::org::{CommandKind, Formation, OrgType, Organization, Status, Structure};
use lf_military::supply::{Consumer, Equipment, Norms, Stock, Strength, Target, Use};

const FOOD: GoodId = GoodId(0);
const FUEL: GoodId = GoodId(1);
const TANK: EquipmentId = EquipmentId(0);

fn norms() -> Norms {
    let amount = |text: &str| Qty::parse(text).unwrap();
    let share = |text: &str| Share::parse(text).unwrap();
    Norms {
        equipment: [Equipment {
            key: "tank".to_owned(),
            name: "Танки".to_owned(),
            ready: GoodId(2),
            broken: GoodId(3),
            wear_rest: share("0.002"),
            wear_active: share("0.02"),
            repair_days: 10,
            weight: Share::ONE,
        }]
        .into_iter()
        .collect(),
        uses: vec![
            Use {
                good: FOOD,
                by: Consumer::ThousandPeople,
                rest: amount("2"),
                active: amount("2"),
            },
            Use {
                good: FUEL,
                by: Consumer::Equipment(TANK),
                rest: amount("0.01"),
                active: amount("0.3"),
            },
            Use {
                good: FUEL,
                by: Consumer::ThousandPeople,
                rest: amount("0"),
                active: amount("0.5"),
            },
        ],
        stocks: vec![
            Stock {
                good: FOOD,
                days: 5,
                depot_days: 10,
            },
            Stock {
                good: FUEL,
                days: 4,
                depot_days: 15,
            },
        ],
        ..Norms::default()
    }
}

fn strength(people: i64, tanks: i64) -> Strength {
    Strength {
        people: vec![people],
        ready: vec![tanks],
        broken: vec![0],
    }
}

fn formation() -> Formation {
    Formation {
        key: String::new(),
        name: String::new(),
        state: StateId(0),
        kind: OrgTypeId(0),
        establishment: EstablishmentId(0),
        status: Status::Active,
        formed: None,
        disbanded: None,
        origin: Vec::new(),
        people: PeopleAccountId(0),
        goods: StockAccountId(0),
    }
}

/// Подразделения, у каждого из которых назван снабжающий.
fn structure(suppliers: &[Option<u32>]) -> Structure {
    let types = [OrgType {
        key: "any".to_owned(),
        name: "любой".to_owned(),
        parents: Vec::new(),
        headquarters: None,
    }]
    .into_iter()
    .collect();
    let mut org = Organization::default();
    let day = SimDate::from_days(0);
    for supplier in suppliers {
        let senior = supplier.map(|id| (CommandKind::Support, FormationId(id)));
        let seniors: Vec<_> = senior.into_iter().collect();
        org.create(&types, formation(), &seniors, day).unwrap();
    }
    org.structure(day)
}

/// Расход одного подразделения за день, в наименьших долях товара.
fn daily(people: i64, tanks: i64, activity: &str) -> Vec<f64> {
    let activity = Share::parse(activity).unwrap();
    let alone = structure(&[None]);
    let demand = norms().demand(&alone, &[strength(people, tanks)], |_| activity);
    let scaled = demand.own[FormationId(0)].iter();
    scaled
        .map(|need| *need as f64 / Norms::SCALE as f64)
        .collect()
}

#[test]
fn daily_need_follows_people_machines_and_activity() {
    assert_eq!(daily(4000, 30, "0"), [8000.0, 300.0]);
    // 30 танков по 0,3 т и 4 000 человек по 0,5 т на тысячу.
    assert_eq!(daily(4000, 30, "1"), [8000.0, 11_000.0]);
    assert_eq!(daily(4000, 30, "0.5"), [8000.0, 5650.0]);
    assert_eq!(daily(1, 0, "1"), [2.0, 0.5], "доли не теряются");
    assert_eq!(daily(0, 0, "1"), [0.0, 0.0]);
}

/// Штаб держит запас для всех, кого снабжает, в том числе через другие штабы.
#[test]
fn target_covers_everyone_below() {
    let structure = structure(&[None, Some(0), Some(1), Some(1)]);
    let strengths = [
        strength(500, 0),
        strength(1000, 0),
        strength(4000, 30),
        strength(3000, 0),
    ];
    let norms = norms();
    let full = norms.demand(&structure, &strengths, |_| Share::ONE);
    let targets = norms.targets(&full, strengths.len());
    // Продовольствие: 2 т на тысячу человек в день, 5 дней себе и 10 дней подчинённым.
    let food = |id: u32| targets[FormationId(id)][0];
    let target = |own: i64, below: i64| Target {
        own: own * 2 * 5,
        depot: below * 2 * 10,
    };
    assert_eq!(food(0), target(500, 8000));
    assert_eq!(food(1), target(1000, 7000));
    assert_eq!(food(2), target(4000, 0));
    assert_eq!(food(3), target(3000, 0));
    assert_eq!(targets[FormationId(2)][1].total(), 11_000 * 4);
}

/// Участие одного подразделения увеличивает расход у него и у всех, кто его снабжает.
#[test]
fn demand_adds_up_along_the_chain() {
    let structure = structure(&[None, Some(0), Some(1)]);
    let strengths = [strength(500, 0), strength(1000, 0), strength(4000, 30)];
    let active = |id| {
        if id == FormationId(2) {
            Share::ONE
        } else {
            Share::ZERO
        }
    };
    let demand = norms().demand(&structure, &strengths, active);
    let fuel = |id: u32| demand.total(FormationId(id), 1);
    assert_eq!([fuel(0), fuel(1), fuel(2)], [11_000, 11_000, 11_000]);
    let food = |id: u32| demand.total(FormationId(id), 0);
    assert_eq!([food(0), food(1), food(2)], [11_000, 10_000, 8000]);
}
