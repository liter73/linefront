//! Чтение войск из файлов сценария.

mod common;

use common::{day, scenario_files, with_orders};
use lf_core::directive::{Item, Order};
use lf_core::id::{EquipmentId, FormationId, Id, PersonClassId, StateId};
use lf_core::num::{Amount, Share, allocate};
use lf_military::org::{CommandKind, OrderKind};
use lf_sim::scenario::{CommandSetup, ForcesSetup, Scenario};

fn scenario() -> Scenario {
    Scenario::from_files(&scenario_files("two-banks")).unwrap()
}

fn find(forces: &ForcesSetup, key: &str) -> FormationId {
    let mut rows = forces.organization.formations().iter();
    rows.find(|(_, formation)| formation.key == key)
        .unwrap_or_else(|| panic!("нет «{key}»"))
        .0
}

/// Меняет один файл образца и возвращает текст ошибки.
fn broken(file: &str, from: &str, to: &str) -> String {
    let mut files = scenario_files("two-banks");
    let text = String::from_utf8(files[file].clone()).unwrap();
    assert!(text.contains(from), "в {file} нет «{from}»");
    files.insert(file.to_owned(), text.replacen(from, to, 1).into_bytes());
    Scenario::from_files(&files).unwrap_err().to_string()
}

/// Стороны устроены по-разному: у западной три уровня, у восточной четыре.
#[test]
fn reads_two_different_armies() {
    let scenario = scenario();
    let forces = scenario.forces.as_ref().expect("в сценарии есть войска");
    assert_eq!(forces.organization.formations().len(), 26);
    let structure = forces.organization.structure(scenario.start);
    let lines: Vec<String> = structure
        .tree()
        .into_iter()
        .map(|(depth, id)| {
            let formation = &forces.organization.formations()[id];
            let kind = &forces.types[formation.kind].key;
            format!("{depth} {} {kind}", formation.key)
        })
        .collect();
    let expected = [
        "0 west.hq command",
        "1 west.c1 corps",
        "2 west.b11 brigade",
        "2 west.b12 brigade",
        "2 west.b13 brigade",
        "2 west.b14 brigade",
        // Бригада 2-го корпуса, которой сейчас руководит 1-й.
        "2 west.b21 brigade",
        "1 west.c2 corps",
        "2 west.b22 brigade",
        "2 west.b23 brigade",
        "2 west.b24 brigade",
        "0 east.hq district",
        "1 east.a1 army",
        "2 east.d1 division",
        "3 east.r11 regiment",
        "3 east.r12 regiment",
        "3 east.r13 regiment",
        "3 east.r33 regiment",
        "2 east.d2 division",
        "3 east.r21 regiment",
        "3 east.r22 regiment",
        "3 east.r23 regiment",
        "1 east.a2 army",
        "2 east.d3 division",
        "3 east.r31 regiment",
        "3 east.r32 regiment",
    ];
    assert_eq!(lines, expected);

    let id = |key: &str| find(forces, key);
    assert_eq!(structure.supplier(id("west.b21")), Some(id("west.c2")));
    assert_eq!(structure.supplier(id("west.b14")), Some(id("west.hq")));
    // Временная группа расходится 1 марта.
    let spring = forces.organization.structure(day("2000-03-01"));
    assert_eq!(spring.chief(id("east.r33")), Some(id("east.d3")));
    let links = forces.organization.links(id("east.r33"));
    assert_eq!(links[1].kind, CommandKind::Temporary);

    let formation = &forces.organization.formations()[id("west.c1")];
    assert_eq!(formation.name, "1-й корпус");
    assert_eq!(formation.state, StateId(0));
    let staff = forces.types[formation.kind].headquarters.as_ref().unwrap();
    assert_eq!((staff.capacity, staff.delay_days), (8, 2));
    assert!(staff.may.contains(&OrderKind::Replenish) && !staff.may.contains(&OrderKind::Disband));
    let brigade = &forces.organization.formations()[id("west.b11")];
    assert!(forces.types[brigade.kind].headquarters.is_none());

    assert_eq!(forces.armies.len(), 2);
    assert_eq!(forces.activity.len(), 10);
    let opening = &forces.opening[id("west.b23")];
    assert_eq!(opening.training, Share::parse("0.5").unwrap());
    assert_eq!(opening.cohesion, Share::parse("0.65").unwrap());
}

/// Начальные остатки в книгах равны штату, умноженному на долю, до последнего человека.
#[test]
fn opening_matches_shares() {
    let scenario = scenario();
    let forces = scenario.forces.as_ref().unwrap();
    let people = scenario.people.open_book().unwrap();
    let goods = scenario.goods.open_book().unwrap();
    let brigade = &forces.organization.formations()[find(forces, "west.b12")];

    // 85 % от 4 000 человек, поделённые между категориями в той же пропорции.
    let expected = allocate(3400, &[350, 750, 2900]).unwrap();
    let found: Vec<i64> = (0..4)
        .map(|class| people.balance(brigade.people, PersonClassId(class)).raw())
        .collect();
    assert_eq!(found, [expected[0], expected[1], expected[2], 0]);
    assert_eq!(found.iter().sum::<i64>(), 3400);

    // 80 % от 31 танка: 25 машин, из них одна уже в ремонте.
    let count = |equipment: u32| {
        let class = &forces.norms.equipment[EquipmentId(equipment)];
        [class.ready, class.broken].map(|good| goods.balance(brigade.goods, good).raw())
    };
    assert_eq!(count(0), [24_000, 1_000]);
    assert_eq!(count(1), [86_000, 2_000]);

    // У штаба кроме собственного штата лежит резерв.
    let top = &forces.organization.formations()[find(forces, "west.hq")];
    let contract = people.balance(top.people, PersonClassId(2)).raw();
    assert_eq!(contract, 150 + 900);
    let tanks = goods.balance(top.goods, forces.norms.equipment[EquipmentId(0)].ready);
    assert_eq!(tanks.raw(), 20_000);

    // Запас бригады: 5 дней по 2 т на тысячу человек.
    let food = forces.norms.stocks[0].good;
    assert_eq!(goods.balance(brigade.goods, food).raw(), 3400 * 2 * 5);
    for (account, asset, amount) in &scenario.goods.opening {
        assert!(amount.raw() >= 0, "{account:?} {asset:?}");
    }
}

#[test]
fn forces_survive_the_save_section() {
    let scenario = scenario();
    let section = scenario.to_section();
    assert_eq!(section.version, 4);
    assert_eq!(Scenario::from_section(&section).unwrap(), scenario);
    let numbers = scenario
        .provenance
        .iter()
        .find(|entry| entry.table == "scenario.toml");
    assert!(numbers.is_some(), "у чисел главного файла есть источник");

    // Файл до войск получает две пустые части: войска и командование.
    let plain = Scenario::from_files(&scenario_files("core-ledger")).unwrap();
    assert!(plain.forces.is_none() && plain.command.is_none());
    let bytes = plain.to_section().bytes;
    let old = bytes.strip_suffix(&[0, 0]).unwrap();
    let forces = Scenario::upgrade_from_2(old).unwrap();
    assert_eq!(Scenario::upgrade_from_3(&forces).unwrap(), bytes);
}

#[test]
fn mistakes_name_the_line() {
    let units = "forces_formations.csv";
    let cases = [
        (
            broken(
                units,
                "west,corps,west.corps,west.hq",
                "west,corp,west.corps,west.hq",
            ),
            ["forces_formations.csv, строка 3", "возможно, «corps»"],
        ),
        (
            broken(
                units,
                "west,command,west.command,,",
                "west,command,west.command,west.c1,",
            ),
            ["forces_formations.csv, строка 2", "не может подчиняться"],
        ),
        (
            broken(units, "west.c1,0.9,0.85", "west.c1,1.5,0.85"),
            ["forces_formations.csv, строка 4", "от 0 до 1"],
        ),
        (
            broken(units, "west.b12,12-я", "west.b11,12-я"),
            ["forces_formations.csv, строка 5", "уже есть в строке 4"],
        ),
        (
            broken(
                units,
                "бригада,west,brigade,west.mech,west.c1",
                "бригада,neutral,brigade,west.mech,west.c1",
            ),
            ["forces_formations.csv, строка 4", "«neutral» не воюет"],
        ),
        (
            broken(
                units,
                "бригада,west,brigade,west.mech,west.c1",
                "бригада,west,brigade,west.mech,west.b12",
            ),
            ["forces_formations.csv, строка 4", "не может подчиняться"],
        ),
        (
            broken("forces_establishments.csv", "350,750,2900,,", ",,,,"),
            ["forces_establishments.csv, строка 4", "нет людей"],
        ),
        (
            broken(
                "forces_links.csv",
                "temporary,east.d1,2000-03-01",
                "temporary,east.d1,",
            ),
            ["forces_links.csv, строка 4", "until"],
        ),
        (
            broken(
                "forces_links.csv",
                "west.b21,operational,west.c1",
                "west.b21,operational,east.d1",
            ),
            ["forces_links.csv, строка 2", "разным странам"],
        ),
        (
            broken("forces_reserves.csv", "west.hq,tank", "west.hq,tonk"),
            ["forces_reserves.csv, строка 5", "возможно, «tank»"],
        ),
        (
            broken("forces_use.csv", "fuel,gun", "ful,gun"),
            ["forces_use.csv, строка 5", "возможно, «fuel»"],
        ),
        (
            broken("forces_use.csv", "fuel,carrier", "fuel,tank"),
            [
                "forces_use.csv, строка 4",
                "«fuel, tank» уже есть в строке 3",
            ],
        ),
        (
            broken("scenario.toml", "good = \"ammo\"", "good = \"fuel\""),
            ["scenario.toml", "запас «fuel» описан дважды"],
        ),
        (
            broken(
                "scenario.toml",
                "state = \"east\"\npeople",
                "state = \"west\"\npeople",
            ),
            ["scenario.toml", "войска страны «west» описаны дважды"],
        ),
        (
            broken(
                "forces_activity.csv",
                "west.b22,2000-05-01,2000-12-31",
                "west.b22,2000-05-01,2000-04-30",
            ),
            ["forces_activity.csv, строка 6", "раньше"],
        ),
        (
            broken(
                "forces_activity.csv",
                "west.b12,2000-01-11",
                "west.b11,2000-03-01",
            ),
            ["forces_activity.csv, строка 3", "в строке 2"],
        ),
        (
            broken(
                "scenario.toml",
                "parents = [\"corps\", \"command\"]",
                "parents = [\"corpse\"]",
            ),
            ["scenario.toml", "возможно, «corps»"],
        ),
        (
            broken("scenario.toml", "weight = 0.35", "weight = 3.5"),
            ["scenario.toml", "от 0 до 1"],
        ),
        (
            broken(
                "scenario.toml",
                "file = \"scenario.toml\"",
                "file = \"scenario.txt\"",
            ),
            ["scenario.toml", "не указано происхождение"],
        ),
        (
            broken(
                "people_accounts.csv",
                "Население Запада,boundary",
                "Население Запада,internal",
            ),
            ["scenario.toml", "граничным"],
        ),
        (
            broken(
                "forces_links.csv",
                "west.b14,support,west.hq",
                "west.hq,support,west.b21",
            ),
            ["forces_links.csv, строка 3", "замкнётся в круг"],
        ),
        (
            broken("scenario.toml", "conscript = 0.2\n", ""),
            ["scenario.toml", "нет подготовки новичков «conscript»"],
        ),
        (
            broken("scenario.toml", "tire_days = 50", "tire_days = 1"),
            ["scenario.toml", "tire_days = 1: нужно от 2 до 10 000 дней"],
        ),
        (
            broken(
                "scenario.toml",
                "commanders = \"officer\"",
                "commanders = \"officers\"",
            ),
            ["scenario.toml", "возможно, «officer»"],
        ),
    ];
    for (error, parts) in cases {
        for part in parts {
            assert!(error.contains(part), "в «{error}» нет «{part}»");
        }
    }
}

/// Новое подразделение получает номер сразу, поэтому следующие строки могут на него ссылаться.
#[test]
fn reads_planned_orders() {
    let mut files = scenario_files("two-banks");
    with_orders(
        &mut files,
        "2000-02-01,west.hq,west.c1,replenish,,,contract 500; tank 5,,,,\n\
         2000-02-01,west.hq,west.c2,form,west.b25,,,25-я бригада,brigade,west.mech,west.b22 west.b23\n\
         2000-02-03,west.hq,west.b22,disband,west.b25,,,,,,\n\
         2000-03-01,east.hq,east.d3,group,east.r11 east.r12,2000-04-01,,,,,\n\
         2000-03-02,west.hq,west.b21,reassign,west.c1,,,,administrative,,",
    );
    let scenario = Scenario::from_files(&files).unwrap();
    let forces = scenario.forces.as_ref().unwrap();
    let command = scenario.command.as_ref().unwrap();
    let id = |key: &str| find(forces, key);
    let new = FormationId(26);
    let orders: Vec<_> = command.orders.iter().map(|plan| &plan.order).collect();
    assert_eq!(
        orders,
        [
            &Order::Replenish {
                items: vec![
                    (Item::People(PersonClassId(2)), 500),
                    (Item::Equipment(EquipmentId(0)), 5),
                ],
            },
            &Order::Form { formation: new },
            &Order::Disband { into: new },
            &Order::Group {
                members: vec![id("east.r11"), id("east.r12")],
                until: day("2000-04-01"),
            },
            &Order::Reassign {
                kind: CommandKind::Administrative,
                senior: id("west.c1"),
            },
        ]
    );
    let plan = &command.orders[1];
    assert_eq!(
        (plan.issuer, plan.recipient),
        (id("west.hq"), id("west.c2"))
    );
    let created = plan.creates.as_ref().unwrap();
    assert_eq!(created.origin, [id("west.b22"), id("west.b23")]);
    assert_eq!(
        Scenario::from_section(&scenario.to_section()).unwrap(),
        scenario
    );

    // У каждой страны есть счета людей и техники в дороге, пока пустые.
    assert_eq!(command.transit.len(), 2);
    let road = &scenario.goods.accounts[command.transit[0].goods];
    assert_eq!(road.name, "Западная республика: в пути");
    let people = scenario.people.open_book().unwrap();
    let holdings = people.holdings(command.transit[1].people);
    assert!(holdings.len() == 4 && holdings.iter().all(|(_, count)| count.raw() == 0));
}

/// Новому подразделению могут понадобиться те, кого у страны раньше не было. Дорога и штабы
/// показывают и их остаток.
#[test]
fn the_road_carries_whatever_a_new_formation_needs() {
    let mut files = scenario_files("two-banks");
    let order = "2000-02-01,west.hq,west.c2,form,west.r1,,,Полк с призывниками,brigade,east.rifle,";
    with_orders(&mut files, order);
    let scenario = Scenario::from_files(&files).unwrap();
    let road = scenario.command.as_ref().unwrap().transit[0].people;
    let headquarters = find(scenario.forces.as_ref().unwrap(), "west.hq");
    let forces = scenario.forces.as_ref().unwrap();
    let reserve = forces.organization.formations()[headquarters].people;
    let conscripts = PersonClassId(3);
    for account in [road, reserve] {
        let mut rows = scenario.people.opening.iter();
        let row = rows.find(|(place, class, _)| (*place, *class) == (account, conscripts));
        assert!(row.is_some_and(|(.., count)| count.raw() == 0));
    }
}

#[test]
fn mistakes_in_orders_name_the_line() {
    let error = |rows: &str| {
        let mut files = scenario_files("two-banks");
        with_orders(&mut files, rows);
        let scenario = Scenario::from_files(&files);
        scenario.map(drop).unwrap_err().to_string()
    };
    let cases = [
        (
            "2000-02-01,west.hq,west.c1,replenich,,,tank 5,,,,",
            "возможно, «replenish»",
        ),
        (
            "2000-02-01,west.hq,west.c1,restore,,,tank 5,,,,",
            "столбец «items» не нужен",
        ),
        (
            "2000-02-01,west.hq,west.c1,replenish,,,tank,,,,",
            "нужен вид и число",
        ),
        (
            "2000-02-01,west.hq,west.c1,replenish,,,tank 0,,,,",
            "нужен вид и число",
        ),
        (
            "2000-02-01,west.hq,west.c1,replenish,,,tank 1; tank 2,,,,",
            "указан дважды",
        ),
        (
            "2000-02-01,west.hq,west.c1,replenish,,,tonk 1,,,,",
            "возможно, «tank»",
        ),
        (
            "2000-02-01,west.c1,west.b11,disband,west.b12,,,,,,",
            "не вправе",
        ),
        ("2000-02-01,west.b11,west.b11,restore,,,,,,,", "не вправе"),
        (
            "2000-02-01,west.c2,west.b21,restore,,,,,,,",
            "«west.c2» на 2000-02-03 не командует",
        ),
        (
            "2000-01-01,west.hq,west.c1,restore,,,,,,,",
            "не позже начала мира",
        ),
        (
            "2000-02-01,west.hq,west.c2,disband,west.c1,,,,,,",
            "пока ему подчинено",
        ),
        (
            "2000-02-01,west.hq,west.b22,disband,west.b22,,,,,,",
            "«west.b22» не может передать что-то самому себе",
        ),
        (
            "2000-02-01,west.hq,west.hq,restore,,,,,,,",
            "«west.hq» не может приказать это самому себе",
        ),
        (
            "2000-02-01,west.hq,west.b22,hand_over,west.b22,,tank 1,,,,",
            "«west.b22» не может передать что-то самому себе",
        ),
        (
            "2000-02-01,west.hq,west.b22,hand_over,east.r11,,tank 1,,,,",
            "«east.r11» принадлежит другой стране",
        ),
        (
            "2000-02-01,west.hq,west.b22,disband,east.r11,,,,,,",
            "«east.r11» принадлежит другой стране",
        ),
        (
            "2000-02-01,west.hq,west.c2,form,west.b11,,,Новая,brigade,west.mech,",
            "«west.b11» уже есть",
        ),
        (
            "2000-02-01,west.hq,west.c2,form,west.supplier,,,Новая,brigade,west.mech,",
            "ключ «west.supplier» уже занят другим счётом",
        ),
        (
            "2000-02-01,west.hq,west.c2,form,west.transit,,,Новая,brigade,west.mech,",
            "ключ «west.transit» уже занят другим счётом",
        ),
        (
            "2000-02-01,west.hq,west.c2,form,west.new,,,Новая,corps,west.corps,",
            "не может подчиняться",
        ),
        (
            "2000-02-01,east.hq,east.d3,group,east.r11,,,,,,",
            "столбец «until» не заполнен",
        ),
        (
            "2000-02-01,east.hq,east.d3,group,,2000-03-01,,,,,",
            "столбец «target» не заполнен",
        ),
        (
            "2000-02-01,west.hq,west.b22,reassign,west.c1,,,,temporary,,",
            "вид подчинения «temporary» неизвестен",
        ),
    ];
    for (row, part) in cases {
        let error = error(row);
        let line = "forces_orders.csv, строка 2";
        assert!(
            error.contains(line) && error.contains(part),
            "в «{error}» нет «{part}»"
        );
    }
    let first = "2000-02-05,west.hq,west.b22,disband,west.b23,,,,,,";
    for (row, part) in [
        (
            "2000-02-04,west.hq,west.c1,restore,,,,,,,",
            "раньше предыдущей строки",
        ),
        (
            "2000-02-05,west.hq,west.b22,restore,,,,,,,",
            "«west.b22» на 2000-02-06 не существует",
        ),
        (
            "2000-02-05,west.hq,west.b24,hand_over,west.b22,,tank 1,,,,",
            "«west.b22» на 2000-02-06 не существует",
        ),
    ] {
        let error = error(&format!("{first}\n{row}"));
        let line = "forces_orders.csv, строка 3";
        assert!(
            error.contains(line) && error.contains(part),
            "в «{error}» нет «{part}»"
        );
    }

    // Ввоз продолжал бы идти на счёт того, кого уже нет.
    let mut files = scenario_files("two-banks");
    let flows = String::from_utf8(files["people_flows.csv"].clone()).unwrap();
    let flows = flows.replacen("west.hq,officer", "west.b22,officer", 1);
    files.insert("people_flows.csv".to_owned(), flows.into_bytes());
    with_orders(&mut files, first);
    let error = Scenario::from_files(&files).map(drop).unwrap_err();
    let error = error.to_string();
    assert!(error.contains("«west.b22» получает ввоз"), "{error}");
}

/// Файл сохранения мог быть испорчен: ссылка на то, чего нет, находится до расчёта.
#[test]
fn a_broken_section_is_refused() {
    let change = |spoil: fn(&mut ForcesSetup)| {
        let mut scenario = scenario();
        spoil(scenario.forces.as_mut().unwrap());
        Scenario::from_section(&scenario.to_section())
            .unwrap_err()
            .to_string()
    };
    let far = |index: usize| FormationId::from_index(index);
    let errors = [
        change(|forces| forces.norms.uses[0].good.0 = 99),
        change(|forces| forces.armies.clear()),
        change(|forces| forces.rules.tire_days = f64::NAN),
        change(|forces| forces.rules.recruits.clear()),
        change(|forces| {
            forces.opening = forces.opening.rows()[1..].iter().cloned().collect();
        }),
    ];
    for error in errors {
        assert!(error.contains("войска"), "{error}");
    }
    let mut spoiled = scenario();
    spoiled.forces.as_mut().unwrap().activity[0].formation = far(26);
    let error = Scenario::from_section(&spoiled.to_section()).unwrap_err();
    assert!(error.to_string().contains("войска"), "{error}");

    let change = |spoil: fn(&mut CommandSetup)| {
        let mut files = scenario_files("two-banks");
        let row = "2000-02-01,west.hq,west.c2,form,west.b25,,,Новая,brigade,west.mech,west.b22";
        with_orders(&mut files, row);
        let mut scenario = Scenario::from_files(&files).unwrap();
        spoil(scenario.command.as_mut().unwrap());
        let scenario = Scenario::from_section(&scenario.to_section());
        scenario.map(drop).unwrap_err().to_string()
    };
    let lost = "командование ссылается на то, чего в сценарии нет";
    let cases = [
        (
            change(|command| command.rules.floor = f64::NAN),
            "floor = NaN",
        ),
        (change(|command| command.transit.truncate(1)), lost),
        (change(|command| command.transit[0].goods.0 = 0), lost),
        (
            change(|command| command.orders[0].issuer = FormationId(26)),
            lost,
        ),
        (
            change(|command| command.orders[0].order = Order::Restore),
            lost,
        ),
        (
            change(|command| {
                let items = vec![(Item::People(PersonClassId(0)), 1); 2];
                let order = &mut command.orders[0];
                (order.order, order.creates) = (Order::Replenish { items }, None);
            }),
            lost,
        ),
        (
            change(|command| {
                let formation = FormationId(27);
                command.orders[0].order = Order::Form { formation };
            }),
            lost,
        ),
        (
            change(|command| command.orders[0].date = day("2000-01-01")),
            lost,
        ),
        (
            change(|command| command.orders[0].creates.as_mut().unwrap().origin[0].0 = 26),
            lost,
        ),
    ];
    for (error, part) in cases {
        assert!(error.contains(part), "в «{error}» нет «{part}»");
    }
}
