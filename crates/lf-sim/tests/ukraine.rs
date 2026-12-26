//! Настоящая карта: мир открывается вечером 23 февраля 2022 года, и линия стоит, пока на карте нет
//! войск. Сама карта проверяется отдельно, в `tools/map/check.py`.

mod common;

use common::{day, scenario_files};
use lf_core::geo::Side;
use lf_core::id::{Id, StateId};
use lf_sim::Simulation;
use lf_sim::scenario::Scenario;

#[test]
fn opens_on_the_right_day() {
    let scenario = Scenario::from_files(&scenario_files("ukraine-2022")).unwrap();
    let world = scenario.world.as_ref().unwrap();
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    assert_eq!(sim.date(), day("2022-02-23"));

    let state = |key: &str| world.states.iter().find(|(_, s)| s.key == key).unwrap().0;
    let [ukraine, russia, belarus] = ["ukraine", "russia", "belarus"].map(state);
    let space = sim.space().unwrap();
    let start = space.areas().clone();
    let of = |id: StateId| start.by_state[id.index()];
    // Площадь по контурам: 42 569 км². Клетки воды внутри неё закрыты, поэтому выходит меньше.
    let held = of(ukraine).minus;
    assert!((42_000.0..42_600.0).contains(&held), "занято {held} км²");
    // Граница, у которой ещё никто не воюет, проходит ровно по границе стран.
    for neighbour in [russia, belarus] {
        let foreign = of(neighbour).plus;
        assert!(foreign < 0.5, "чужих {foreign} км²");
    }

    // Города по обе стороны линии от Харькова до Крыма.
    let holder = |key: &str| {
        let site = world.sites.iter().find(|(_, site)| site.key == key);
        let (id, _) = site.unwrap_or_else(|| panic!("нет объекта {key}"));
        let control = space.control(id).unwrap();
        assert!(!control.contested, "{key} спорный");
        control.holder
    };
    for (ours, theirs) in [
        ("ua.city.kharkiv", "ru.city.belgorod"),
        ("ua.city.shchastia", "ua.city.luhansk"),
        ("ua.city.popasna", "ua.city.alchevsk"),
        ("ua.city.avdiivka", "ua.city.donetsk"),
        ("ua.city.volnovakha", "ua.city.dokuchaievsk"),
        ("ua.city.henichesk", "ua.city.armyansk"),
        ("ua.city.kherson", "ua.city.simferopol"),
    ] {
        assert_eq!(holder(ours), Side::Plus, "{ours}");
        assert_eq!(holder(theirs), Side::Minus, "{theirs}");
    }

    let picture = space.picture().clone();
    let first = sim.step().unwrap();
    assert_eq!(first.date, day("2022-02-24"));
    for _ in 1..30 {
        assert!(sim.step().unwrap().events.is_empty());
    }
    let space = sim.space().unwrap();
    assert_eq!(space.areas(), &start);
    assert_eq!(space.picture(), &picture);
}
