use lf_core::condition::{Factor, Focus};
use lf_core::id::{EquipmentId, GoodId, PersonClassId};
use lf_core::num::{Amount, Share};
use lf_military::org::Establishment;
use lf_military::state::{
    Ability, Arrival, Change, Day, FormationState, StateRules, administration,
};
use lf_military::supply::{Equipment, Norms, Stock, Strength};
use proptest::prelude::*;

const OFFICER: usize = 0;
const SOLDIER: usize = 1;

fn rules() -> StateRules {
    StateRules {
        commanders: Some(PersonClassId(0)),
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
    }
}

fn norms() -> Norms {
    let class = |ready: u32, weight: &str| Equipment {
        key: String::new(),
        name: String::new(),
        ready: GoodId(ready),
        broken: GoodId(ready + 1),
        wear_rest: Share::ZERO,
        wear_active: Share::ZERO,
        repair_days: 10,
        weight: Share::parse(weight).unwrap(),
    };
    let stock = |good| Stock {
        good,
        days: 3,
        depot_days: 7,
    };
    Norms {
        equipment: [class(2, "0.75"), class(4, "0.25")].into_iter().collect(),
        stocks: [GoodId(0), GoodId(1)].map(stock).to_vec(),
        ..Norms::default()
    }
}

/// Штат: 100 офицеров, 900 солдат, 20 танков и 40 грузовиков.
fn staff() -> Establishment {
    Establishment {
        key: String::new(),
        name: String::new(),
        people: vec![(PersonClassId(0), 100), (PersonClassId(1), 900)],
        equipment: vec![(EquipmentId(0), 20), (EquipmentId(1), 40)],
    }
}

fn full() -> Strength {
    Strength {
        people: vec![100, 900],
        ready: vec![20, 40],
        broken: vec![0, 0],
    }
}

fn state(training: f64, cohesion: f64) -> FormationState {
    FormationState::new(2, 2, training, cohesion)
}

fn quiet() -> Day {
    Day {
        activity: 0.0,
        arrived: vec![Arrival::default(); 2],
        fed: vec![(10, 10); 2],
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

fn ability(strength: &Strength, state: &FormationState) -> Ability {
    rules().ability(&norms(), &staff(), strength, state)
}

/// Проживает день и возвращает его слагаемые.
fn live(state: &mut FormationState, strength: &Strength, day: &Day) -> Change {
    let stayed = strength.people.iter().zip(&day.arrived);
    let before = Strength {
        people: stayed.map(|(count, new)| count - new.count).collect(),
        ..strength.clone()
    };
    let training = ability(&before, state)[Factor::Training];
    state.step(&rules(), &staff(), strength, day, training)
}

#[test]
fn newcomers_dilute_training() {
    let mut unit = state(0.8, 0.8);
    let strength = Strength {
        people: vec![0, 1250],
        ..full()
    };
    let mut day = quiet();
    day.activity = 1.0;
    day.arrived[SOLDIER] = Arrival {
        count: 250,
        training: 0.2,
        cohesion: 0.0,
    };
    live(&mut unit, &strength, &day);
    assert!(close(unit.training[SOLDIER], 0.68));
    assert!(close(unit.training[OFFICER], 0.8), "офицеры не изменились");

    // Остаётся только учёба: разрыв до 0,9 сокращается за день на 1,5 / 120.
    let change = live(&mut unit, &strength, &quiet());
    assert!(close(unit.training[SOLDIER], 0.68 + 0.22 * 1.5 / 120.0));
    assert!(close(change.training_people, 0.0));
}

/// Новички ещё не сработались с остальными, поэтому организованность падает на их долю в штате.
/// Люди сверх штата её не меняют: это резерв.
/// Срок службы может закончиться в день прихода: пришедших тогда больше, чем осталось.
#[test]
fn newcomers_who_leave_at_once_spoil_nothing() {
    for (present, arrived) in [(0, 1), (3, 5)] {
        let mut unit = state(0.8, 0.8);
        let strength = Strength {
            people: vec![0, present],
            ..full()
        };
        let mut day = quiet();
        day.activity = 1.0;
        day.arrived[SOLDIER] = Arrival {
            count: arrived,
            training: 0.2,
            cohesion: 0.0,
        };
        unit.step(&rules(), &staff(), &strength, &day, 0.8);
        assert!(close(unit.training[SOLDIER], 0.2), "{unit:?}");
        assert!((0.0..=0.9).contains(&unit.cohesion), "{unit:?}");
    }
}

#[test]
fn newcomers_loosen_the_unit() {
    let mut unit = state(0.8, 0.8);
    let mut day = quiet();
    day.arrived[SOLDIER].count = 250;
    let change = live(&mut unit, &full(), &day);
    assert!(close(change.cohesion_people, -0.8 * 0.25));
    let bond = (0.9 - 0.6) / 60.0;
    assert!(close(change.cohesion_bond, bond) && close(unit.cohesion, 0.6 + bond));

    let mut unit = state(0.8, 0.8);
    let reserve = Strength {
        people: vec![100, 1900],
        ..full()
    };
    day.arrived[SOLDIER].count = 1000;
    let change = live(&mut unit, &reserve, &day);
    assert!(close(change.cohesion_people, 0.0));
}

#[test]
fn rest_heals_and_load_tires() {
    let mut unit = state(0.8, 0.8);
    let mut fight = quiet();
    fight.activity = 1.0;
    for _ in 0..50 {
        live(&mut unit, &full(), &fight);
    }
    let tired = unit.load;
    assert!(
        (0.62..0.65).contains(&tired),
        "{tired}: через 50 дней 1 − 1/e"
    );
    assert!(close(unit.training[SOLDIER], 0.8), "в бою не учатся");

    // Без снабжения не отдыхают: обеспеченность упала до нуля за месяцы голода.
    let mut hungry = unit.clone();
    hungry.supply = vec![0.0, 1.0];
    let mut nothing = quiet();
    nothing.fed[0] = (0, 10);
    let change = live(&mut hungry, &full(), &nothing);
    assert!(close(hungry.load, tired) && change.rest == 0.0);

    let cohesion = unit.cohesion;
    let change = live(&mut unit, &full(), &quiet());
    assert!(unit.load < tired && change.rest > 0.0);
    // Вымотанные срабатываются медленнее ровно на долю усталости.
    let bond = (0.9 - cohesion) / 60.0 * (1.0 - tired);
    assert!(close(change.cohesion_bond, bond));
}

#[test]
fn skill_above_the_peak_is_kept() {
    let mut unit = state(0.95, 0.95);
    live(&mut unit, &full(), &quiet());
    assert!(close(unit.training[SOLDIER], 0.95) && close(unit.cohesion, 0.95));
}

/// Обеспеченность следует за снабжением с задержкой, общая равна худшей по товарам.
#[test]
fn supply_follows_what_was_eaten() {
    let mut unit = state(0.8, 0.8);
    let mut day = quiet();
    day.fed = vec![(5, 10), (0, 0)];
    live(&mut unit, &full(), &day);
    assert!(close(unit.supply[0], 1.0 - 0.5 / 14.0));
    assert!(
        close(unit.supply[1], 1.0),
        "ничего не понадобилось, значит всего хватило"
    );
    assert!(close(unit.supplied(), unit.supply[0]));
}

#[test]
fn the_weakest_factor_is_named() {
    let unit = state(0.8, 0.8);
    let whole = ability(&full(), &unit);
    let expected = libm::pow(0.8, 1.4);
    assert!((whole.value - expected).abs() < 1e-12);

    let half_people = Strength {
        people: vec![50, 450],
        ..full()
    };
    let half = ability(&half_people, &unit);
    assert_eq!(rules().limit(&half), Factor::People);
    assert!((half.value - whole.value / 2.0).abs() < 1e-12);

    let mut hungry = unit.clone();
    hungry.supply[1] = 0.5;
    let hungry = ability(&full(), &hungry);
    assert_eq!(rules().limit(&hungry), Factor::Supply);

    // Ограничивает то, что вернуло бы больше всего. Полный множитель вернуть ничего не может.
    let relieved = |ability: &Ability| Factor::ALL.map(|factor| rules().relieved(ability, factor));
    let [people, equipment, supply, ..] = relieved(&half);
    assert!(close(people, whole.value) && close(equipment, half.value) && people > supply);
    let mut starved = unit.clone();
    starved.supply[1] = 0.0;
    let starved = relieved(&ability(&full(), &starved));
    assert!(
        close(starved[Factor::Supply as usize], whole.value),
        "{starved:?}"
    );

    // Лишние солдаты не заменяют офицеров, лишние грузовики не заменяют танки.
    let lopsided = Strength {
        people: vec![0, 1000],
        ready: vec![0, 400],
        broken: vec![0, 0],
    };
    let lopsided = ability(&lopsided, &unit);
    assert!(close(lopsided[Factor::People], 0.9));
    assert!(close(lopsided[Factor::Equipment], 0.25));
}

#[test]
fn focus_goes_where_the_gain_is() {
    let choose = |strength: &Strength, unit: &FormationState| {
        rules().choose(&norms(), &staff(), strength, unit)
    };
    // Половина техники в ремонте.
    let broken = Strength {
        ready: vec![10, 20],
        broken: vec![10, 20],
        ..full()
    };
    let unit = state(0.8, 0.8);
    let (focus, factor, gain) = choose(&broken, &unit).unwrap();
    assert_eq!((focus, factor), (Focus::Repair, Factor::Equipment));
    assert!(
        close(gain, 2f64.sqrt() - 1.0),
        "готовность вырастет в √2 раз"
    );
    // Половины техники просто нет: чинить нечего.
    let missing = Strength {
        broken: vec![0, 0],
        ..broken
    };
    assert_eq!(choose(&missing, &unit), None, "учёба уже выбрана");
    let mut tired = unit.clone();
    tired.load = 0.6;
    let (focus, factor, _) = choose(&full(), &tired).unwrap();
    assert_eq!((focus, factor), (Focus::Rest, Factor::Freshness));
    // Небольшая разница дела не меняет, иначе оно менялось бы каждую неделю.
    let mut same = state(0.8, 0.8);
    same.load = 1.0 - libm::pow(0.8 / 0.9, 1.4) / 1.02;
    assert_eq!(choose(&full(), &same), None);
}

/// Срок восстановления виден из формул.
#[test]
fn recovery_takes_as_long_as_the_formulas_say() {
    let recovery = |strength: &Strength, unit: &FormationState| {
        rules().recovery(&norms(), &staff(), strength, unit)
    };
    let best = libm::pow(0.9, 1.4);
    let rested = state(0.9, 0.9);
    let (days, value) = recovery(&full(), &rested).unwrap();
    assert!(days == 0 && close(value, 0.9 * best), "{days} {value}");
    // Мешает только усталость: √(1 − L) = 0,9 при L = 0,19, а L = 0,6 · 0,925ᵗ.
    let mut tired = rested.clone();
    tired.load = 0.6;
    tired.focus = Focus::Rest;
    let (days, value) = recovery(&full(), &tired).unwrap();
    assert!(
        days == 15 && (value - 0.9 * best).abs() < 1e-6,
        "{days} {value}"
    );
    // Людей половина, и покой их не вернёт: срок тот же, а достижимая способность вдвое ниже.
    let half = Strength {
        people: vec![50, 450],
        ..full()
    };
    let (days, value) = recovery(&half, &tired).unwrap();
    assert!(
        days == 15 && (value - 0.45 * best).abs() < 1e-6,
        "{days} {value}"
    );
    // Вся техника в ремонте: √q = 0,9 при q = 0,81, а за день чинится 15 % остатка.
    let broken = Strength {
        ready: vec![0, 0],
        broken: vec![20, 40],
        ..full()
    };
    let mut repairing = rested.clone();
    repairing.focus = Focus::Repair;
    assert_eq!(recovery(&broken, &repairing).unwrap().0, 11);
    let mut hungry = tired;
    hungry.supply = vec![0.0, 1.0];
    assert_eq!(
        recovery(&full(), &hungry),
        None,
        "без снабжения сил не вернуть"
    );
}

#[test]
fn efforts_are_split_between_three_tasks() {
    let unit = state(0.8, 0.8);
    assert_eq!(unit.focus, Focus::Study);
    let efforts = Focus::ALL.map(|focus| unit.effort(focus));
    assert_eq!(
        efforts,
        [6, 3, 3],
        "в полтора раза быстрее и на четверть медленнее"
    );
    assert_eq!(efforts.iter().sum::<i64>(), 3 * FormationState::PACE);
}

#[test]
fn numbers_that_break_the_bounds_are_refused() {
    let refused = |change: fn(&mut StateRules)| {
        let mut rules = rules();
        change(&mut rules);
        rules.validate(2).unwrap_err()
    };
    assert_eq!(rules().validate(2), Ok(()));
    assert!(refused(|rules| rules.rest_days = 1.0).contains("rest_days"));
    assert!(refused(|rules| rules.tire_days = f64::NAN).contains("tire_days"));
    assert!(refused(|rules| rules.peak_training = 1.1).contains("peak_training"));
    assert!(refused(|rules| rules.margin = 0.9).contains("margin"));
    assert!(refused(|rules| rules.powers[0] = -1.0).contains("степень"));
    assert!(refused(|rules| rules.commanders = Some(PersonClassId(7))).contains("видам людей"));
    assert!(rules().validate(3).is_err());
}

#[test]
fn administration_needs_officers() {
    assert!(close(administration(80, 100, 0.0), 0.8));
    assert!(close(administration(300, 100, 0.0), 1.0));
    assert!(close(administration(100, 100, 1.0), 0.5));
    assert!(
        close(administration(0, 0, 0.0), 1.0),
        "офицеров по штату нет"
    );
}

#[test]
fn empty_formation_is_fine() {
    let nobody = Strength {
        people: vec![0, 0],
        ready: vec![0, 0],
        broken: vec![0, 0],
    };
    let mut unit = state(0.8, 0.8);
    let change = live(&mut unit, &nobody, &quiet());
    let empty = ability(&nobody, &unit);
    assert!(empty.value < 1e-9 && empty.value.is_finite());
    assert!(
        [change.training_people, change.cohesion_people]
            .iter()
            .all(|part| part.is_finite())
    );
    // Штат без техники ею не ограничен.
    let mut walkers = staff();
    walkers.equipment.clear();
    let ability = rules().ability(&norms(), &walkers, &full(), &unit);
    assert!(close(ability[Factor::Equipment], 1.0));

    // Первые люди пришли в пустое подразделение.
    let mut day = quiet();
    day.arrived[SOLDIER] = Arrival {
        count: 900,
        training: 0.2,
        cohesion: 0.0,
    };
    let first = Strength {
        people: vec![0, 900],
        ..nobody
    };
    live(&mut unit, &first, &day);
    assert!(unit.training[SOLDIER] < 0.22 && unit.cohesion < 0.02);
}

fn factors() -> impl Strategy<Value = [f64; 6]> {
    prop::array::uniform6(prop_oneof![Just(0.0), Just(1.0), 0.0f64..1.0])
}

proptest! {
    /// Вклады множителей точно складываются в изменение способности между любыми двумя днями.
    #[test]
    fn contributions_add_up(before in factors(), after in factors(), near in -1e-9f64..1e-9) {
        let rules = rules();
        let value = |factors: &[f64; 6]| rules.value(factors);
        let close_by = before.map(|factor: f64| (factor + near).clamp(0.0, 1.0));
        for after in [after, close_by, before] {
            let parts = rules.contributions(&before, &after);
            prop_assert!(parts.iter().all(|part| part.is_finite()));
            let gap = parts.iter().sum::<f64>() - (value(&after) - value(&before));
            prop_assert!(gap.abs() < 1e-9, "{gap}");
            for (part, (from, to)) in parts.iter().zip(before.iter().zip(&after)) {
                prop_assert!(part * (to - from) >= 0.0, "рост множителя не снижает способность");
            }
        }
    }

    /// Что бы ни случилось за день, величины остаются в своих границах, а слагаемые дают изменение.
    #[test]
    fn a_day_stays_in_bounds(
        (training, cohesion, load) in (0.0f64..=1.0, 0.0f64..=1.0, 0.0f64..=1.0),
        supply in prop::array::uniform2(0.0f64..=1.0),
        people in prop::array::uniform2(0i64..2000),
        arrived in prop::array::uniform2((0i64..2000, 0.0f64..=1.0)),
        fed in prop::array::uniform2((0i64..100, 0i64..100)),
        activity in 0.0f64..=1.0,
        focus in prop::sample::select(Focus::ALL.to_vec()),
    ) {
        let mut unit = FormationState {
            training: vec![training; 2],
            cohesion,
            load,
            supply: supply.to_vec(),
            focus,
        };
        let day = Day {
            activity,
            arrived: arrived
                .iter()
                .zip(people)
                .map(|((count, training), people)| Arrival {
                    count: (*count).min(people),
                    training: *training,
                    cohesion: 1.0 - *training,
                })
                .collect(),
            fed: fed.iter().map(|(used, need)| ((*used).min(*need), *need)).collect(),
        };
        // Вчерашний состав не важен: берём сегодняшний без пополнения.
        let before = Strength {
            people: people.iter().zip(&day.arrived).map(|(n, new)| n - new.count).collect(),
            ..full()
        };
        let strength = Strength { people: people.to_vec(), ..full() };
        let old = ability(&before, &unit);
        let change = live(&mut unit, &strength, &day);
        let new = ability(&strength, &unit);
        prop_assert!(new.factors.iter().all(|factor| (0.0..=1.0).contains(factor)));
        prop_assert!(unit.supply.iter().chain(&unit.training).all(|x| (0.0..=1.0).contains(x)));
        let gap = |factor: Factor, parts: f64| (new[factor] - old[factor] - parts).abs();
        prop_assert!(gap(Factor::Training, change.training_people + change.training_study) < 1e-12);
        prop_assert!(gap(Factor::Cohesion, change.cohesion_people + change.cohesion_bond) < 1e-12);
        prop_assert!(gap(Factor::Freshness, change.strain + change.rest) < 1e-12);
    }
}

/// Люди, которых перевели вместе, сохраняют часть организованности, а новички по одному нет.
#[test]
fn people_moved_together_keep_their_bond() {
    let together = |cohesion| {
        let mut unit = state(0.8, 0.8);
        let mut day = quiet();
        day.arrived[SOLDIER] = Arrival {
            count: 300,
            training: 0.8,
            cohesion,
        };
        live(&mut unit, &full(), &day)
    };
    // На 700 прежних приходится 300 пришедших.
    assert!(close(together(0.0).cohesion_people, 0.8 * 0.7 - 0.8));
    let expected = 0.8 * 0.7 + 0.5 * 0.3 - 0.8;
    assert!(close(together(0.5).cohesion_people, expected));

    // Новое подразделение целиком состоит из пришедших.
    let mut unit = state(0.0, 0.0);
    let mut day = quiet();
    for (arrival, count) in day.arrived.iter_mut().zip([100, 900]) {
        *arrival = Arrival {
            count,
            training: 0.6,
            cohesion: 0.5,
        };
    }
    let change = live(&mut unit, &full(), &day);
    assert!(close(change.cohesion_people, 0.5));
    assert!(close(change.training_people, 0.6));
}

/// Две группы, пришедшие в один день, считаются как одна со средними подготовкой и
/// организованностью.
#[test]
fn groups_join_by_their_size() {
    let group = |count, training, cohesion| Arrival {
        count,
        training,
        cohesion,
    };
    let mut all = Arrival::default();
    all.join(group(100, 0.2, 0.0));
    assert_eq!(all, group(100, 0.2, 0.0));
    all.join(group(300, 0.6, 0.4));
    assert!(all.count == 400 && close(all.training, 0.5) && close(all.cohesion, 0.3));
    all.join(Arrival::default());
    assert_eq!(all.count, 400);
}
