//! Малый мир с войсками: два вида припасов, два класса техники, две категории людей.

use super::{account, day, empty, info};
use lf_core::book::PostingKind;
use lf_core::geo::{GeoPoint, Side, Theatre};
use lf_core::id::{
    EquipmentId, FormationId, GoodId, Id, OrgTypeId, PeopleAccountId, PersonClassId, StateId, Table,
};
use lf_core::num::{Amount, People, Qty, Share};
use lf_military::org::{CommandKind, Establishment, Formation, OrgType, Status};
use lf_military::state::StateRules;
use lf_military::supply::{Consumer, Equipment, Stock, Use};
use lf_sim::flow::{FlowDef, Per};
use lf_sim::scenario::{Activity, Army, ForcesSetup, Opening, Scenario};
use lf_world::{Role, State, World};

/// Два вида припасов, два класса техники (исправная и неисправная), две категории людей.
pub const SUPPLIES: [GoodId; 2] = [GoodId(0), GoodId(1)];
pub const MACHINES: [[GoodId; 2]; 2] = [[GoodId(2), GoodId(3)], [GoodId(4), GoodId(5)]];
pub const CLASSES: [PersonClassId; 2] = [PersonClassId(0), PersonClassId(1)];
/// Граничный счёт обеих книг.
pub const OUTSIDE: u32 = 0;

#[derive(Debug, Clone)]
pub struct Unit {
    /// Кто снабжает: номер среди предыдущих. Если такого нет, снабжает только ввоз.
    pub supplier: usize,
    pub places: [i64; 2],
    pub people: [i64; 2],
    pub machines: [[i64; 2]; 2],
    pub stock: [i64; 2],
    /// Ввоз в день: припасы двух видов и люди.
    pub import: [i64; 3],
    /// Первый день, длина и уровень участия.
    pub fight: (i32, i32, i64),
}

#[derive(Debug, Clone)]
pub struct Rules {
    /// Расход в покое и при полном участии: люди и оба класса техники, по видам припасов.
    pub uses: [[i64; 2]; 6],
    pub days: [(u32, u32); 2],
    /// Поломки в покое, при полном участии и срок ремонта.
    pub wear: [(i64, i64, u32); 2],
    pub leave: [i64; 2],
    pub repairers: Option<usize>,
}

fn flow<A: lf_core::book::Asset>(to: A::Account, asset: A, amount: i64) -> FlowDef<A> {
    FlowDef {
        key: format!("in-{}-{}", to.index(), asset.index()),
        name: String::new(),
        kind: PostingKind::Import,
        from: A::Account::from_index(OUTSIDE as usize),
        to: Some(to),
        asset,
        amount: A::Amount::from_raw(amount),
        per: Per::Day,
        starts: None,
        stops: Some(day("2000-01-15")),
        priority: 0,
        jitter: 100,
    }
}

/// Карта без местности: войскам нужны только страны.
pub fn flat(states: Table<StateId, State>) -> World {
    World {
        theatre: Theatre {
            center: GeoPoint {
                lat_e7: 0,
                lon_e7: 0,
            },
            tiles_x: 1,
            tiles_y: 1,
        },
        river_ease: 1.0,
        states,
        sites: Default::default(),
        links: Default::default(),
        shapes: Vec::new(),
        speeds: Default::default(),
        relief: None,
    }
}

pub fn build(rules: &Rules, units: &[Unit]) -> Scenario {
    let mut scenario = empty("2000-01-01");
    let country = |(key, side): (&str, Side)| State {
        key: key.to_owned(),
        name: key.to_owned(),
        role: Role::Side(side),
    };
    let countries = [("plus", Side::Plus), ("minus", Side::Minus)];
    scenario.world = Some(flat(countries.into_iter().map(country).collect()));
    let goods = [
        "food",
        "fuel",
        "tank",
        "tank.repair",
        "truck",
        "truck.repair",
    ];
    scenario.goods.assets = goods.into_iter().map(info).collect();
    scenario.people.assets = ["officer", "soldier"].into_iter().map(info).collect();
    scenario.goods.accounts.push(account("world"));
    scenario.people.accounts.push(account("world"));

    let raw = Share::from_raw;
    let equipment = MACHINES.iter().zip(rules.wear);
    let equipment = equipment.map(|([ready, broken], (rest, active, days))| Equipment {
        key: goods[ready.index()].to_owned(),
        name: String::new(),
        ready: *ready,
        broken: *broken,
        wear_rest: raw(rest),
        wear_active: raw(active),
        repair_days: days,
        weight: Share::ONE,
    });
    let consumers = [
        Consumer::ThousandPeople,
        Consumer::Equipment(EquipmentId(0)),
        Consumer::Equipment(EquipmentId(1)),
    ];
    let uses = consumers.into_iter().enumerate().flat_map(|(row, by)| {
        SUPPLIES.map(|good| {
            let [rest, active] = rules.uses[row * 2 + good.index()];
            Use {
                good,
                by,
                rest: Qty::from_raw(rest),
                active: Qty::from_raw(active),
            }
        })
    });
    let stocks = SUPPLIES.into_iter().zip(rules.days);
    let stocks = stocks.map(|(good, (days, depot_days))| Stock {
        good,
        days,
        depot_days,
    });
    let army = |state| Army {
        state,
        home: PeopleAccountId(OUTSIDE),
    };
    let mut forces = ForcesSetup {
        types: Default::default(),
        norms: Default::default(),
        rules: StateRules {
            commanders: Some(CLASSES[0]),
            recruits: vec![0.6, 0.2],
            study_days: 120.0,
            peak_training: 0.9,
            bond_days: 60.0,
            peak_cohesion: 0.9,
            tire_days: 50.0,
            rest_days: 20.0,
            supply_days: 14.0,
            margin: 1.05,
            powers: [1.0, 0.5, 0.7, 0.7, 0.7, 0.5],
        },
        armies: [StateId(0), StateId(1)].map(army).to_vec(),
        organization: Default::default(),
        opening: Default::default(),
        activity: Vec::new(),
    };
    forces.types.push(OrgType {
        key: "unit".to_owned(),
        name: "unit".to_owned(),
        parents: vec![OrgTypeId(0)],
        headquarters: None,
    });
    forces.norms.equipment = equipment.collect();
    forces.norms.uses = uses.collect();
    forces.norms.stocks = stocks.collect();
    forces.norms.leave = CLASSES.into_iter().zip(rules.leave.map(raw)).collect();
    forces.norms.repairers = rules.repairers.map(PersonClassId::from_index);
    for (index, unit) in units.iter().enumerate() {
        add(&mut scenario, &mut forces, index, unit);
    }
    scenario.forces = Some(forces);
    scenario
}

fn add(scenario: &mut Scenario, forces: &mut ForcesSetup, index: usize, unit: &Unit) {
    let start = scenario.start;
    let key = format!("u{index}");
    let goods = scenario.goods.accounts.push(account(&key));
    let people = scenario.people.accounts.push(account(&key));
    // Техники по штату столько, сколько есть вместе с неисправной.
    let machines = unit.machines.iter().enumerate();
    let machines = machines.map(|(class, [ready, broken])| (class, ready + broken));
    let machines = machines.filter(|(_, count)| *count > 0);
    let establishment = forces.norms.establishments.push(Establishment {
        key: key.clone(),
        name: String::new(),
        people: CLASSES.into_iter().zip(unit.places).collect(),
        equipment: machines
            .map(|(class, count)| (EquipmentId::from_index(class), count))
            .collect(),
    });
    let senior = (unit.supplier < index).then(|| FormationId::from_index(unit.supplier));
    let state = match senior {
        Some(id) => forces.organization.formations()[id].state,
        None => StateId::from_index(index % 2),
    };
    let formation = Formation {
        key,
        name: String::new(),
        state,
        kind: OrgTypeId(0),
        establishment,
        status: Status::Active,
        formed: None,
        disbanded: None,
        origin: Vec::new(),
        people,
        goods,
    };
    let seniors: Vec<_> = senior
        .map(|id| (CommandKind::Support, id))
        .into_iter()
        .collect();
    let id = forces
        .organization
        .create(&forces.types, formation, &seniors, start)
        .unwrap();
    forces.opening.push(Opening {
        training: Share::ONE,
        cohesion: Share::ONE,
    });
    let (first, length, level) = unit.fight;
    forces.activity.push(Activity {
        formation: id,
        from: start.add_days(first),
        until: start.add_days(first + length),
        level: Share::from_raw(level),
    });

    for (class, count) in CLASSES.into_iter().zip(unit.people) {
        let row = (people, class, People::from_raw(count));
        scenario.people.opening.push(row);
    }
    for (good, amount) in SUPPLIES.into_iter().zip(unit.stock) {
        scenario
            .goods
            .opening
            .push((goods, good, Qty::from_raw(amount)));
    }
    for (good, count) in MACHINES
        .as_flattened()
        .iter()
        .zip(unit.machines.as_flattened())
    {
        let count = Qty::whole(*count).unwrap();
        scenario.goods.opening.push((goods, *good, count));
    }
    let [food, fuel, recruits] = unit.import;
    for (good, amount) in SUPPLIES.into_iter().zip([food, fuel]) {
        if amount > 0 {
            scenario.goods.flows.push(flow(goods, good, amount));
        }
    }
    if recruits > 0 {
        let flow = flow(people, CLASSES[1], recruits);
        scenario.people.flows.push(flow);
    }
}
