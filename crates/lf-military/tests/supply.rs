use lf_core::date::SimDate;
use lf_core::id::{
    EquipmentId, EstablishmentId, FormationId, GoodId, OrgTypeId, PeopleAccountId, StateId,
    StockAccountId,
};
use lf_core::num::{Amount, Qty, Share};
use lf_military::org::{CommandKind, Formation, OrgType, Organization, Status};
use lf_military::supply::{Consumer, Equipment, Norms, Stock, Strength, Use};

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
        people,
        ready: vec![tanks],
    }
}

/// Норма за день, в наименьших долях товара.
fn daily(people: i64, tanks: i64, activity: &str) -> Vec<f64> {
    let activity = Share::parse(activity).unwrap();
    let scaled = norms().daily(&strength(people, tanks), activity);
    scaled
        .into_iter()
        .map(|need| need as f64 / Norms::SCALE as f64)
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
    let mut add = |senior: Option<FormationId>| {
        let formation = Formation {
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
        };
        let seniors: Vec<_> = senior
            .map(|id| (CommandKind::Support, id))
            .into_iter()
            .collect();
        org.create(&types, formation, &seniors, day).unwrap()
    };
    let top = add(None);
    let corps = add(Some(top));
    add(Some(corps));
    add(Some(corps));
    let strengths = [
        strength(500, 0),
        strength(1000, 0),
        strength(4000, 30),
        strength(3000, 0),
    ];
    let targets = norms().targets(&org.structure(day), &strengths);
    // Продовольствие: 2 т на тысячу человек в день.
    let food: Vec<i64> = targets.iter().map(|row| row[0]).collect();
    let depot = |own: i64, below: i64| own * 2 * 5 + below * 2 * 10;
    assert_eq!(
        food,
        [
            depot(500, 8000),
            depot(1000, 7000),
            4000 * 2 * 5,
            3000 * 2 * 5
        ]
    );
    assert_eq!(targets[2][1], 11_000 * 4);
}
