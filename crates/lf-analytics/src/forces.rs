//! Войска на любую посчитанную дату: кто кому подчинён, чем располагает и насколько готов.

use crate::{NoData, known};
use lf_core::book::{Asset, BookKind};
use lf_core::condition::{Factor, Focus};
use lf_core::date::SimDate;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{EquipmentId, FormationId, GoodId, Id, PersonClassId};
use lf_core::journal::{HoldingRef, Subject};
use lf_core::num::{Amount, Qty, Share};
use lf_military::command::Report;
pub use lf_military::org::Status;
use lf_military::org::{Establishment, Formation, Structure};
use lf_military::state::{Ability, FormationState};
use lf_military::supply::Strength;
use lf_sim::Forces;
use lf_store::{SaveFile, StoreError};

/// За столько дней считается обновление людей.
const RENEWAL: i32 = 90;

#[derive(Debug, thiserror::Error)]
pub enum ForcesError {
    #[error("в этом мире нет войск")]
    NoForces,
    #[error("«{name}» {date} не существует")]
    NoUnit { name: String, date: SimDate },
    #[error(transparent)]
    NoData(#[from] NoData),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Сколько штатных мест занято. Люди и машины сверх штата сюда не входят.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fill {
    pub have: i64,
    pub places: i64,
}

impl Fill {
    fn add(&mut self, other: Self) {
        self.have += other.have;
        self.places += other.places;
    }
}

/// Коротко об одном подразделении или обо всех, кем оно командует, вместе с ним.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub people: Fill,
    /// Исправная техника.
    pub machines: Fill,
    /// У нескольких подразделений средняя. Вес каждого равен числу мест в нём.
    pub ability: f64,
    /// Что ограничивает способность. У нескольких подразделений то, что ограничивает большинство.
    pub limit: Factor,
}

/// Строка дерева подчинения.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub id: FormationId,
    pub depth: usize,
    pub status: Status,
    pub own: Summary,
    pub branch: Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeopleRow {
    pub class: PersonClassId,
    /// Вместе с теми, кто сверх штата.
    pub have: i64,
    pub places: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EquipmentRow {
    pub class: EquipmentId,
    pub ready: i64,
    pub broken: i64,
    pub places: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StockRow {
    pub good: GoodId,
    pub amount: i64,
    /// На сколько дней хватит подразделению и всем, кого оно снабжает, при нынешнем участии. Нет,
    /// если товар не тратится.
    pub days: Option<f64>,
}

/// Как штаб справляется.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Office {
    /// Какую часть дневной работы он не сделал.
    pub overload: f64,
    /// Сколько дней самой старой сводке, по которой он судит о подчинённых.
    pub report_age: i64,
}

/// Подразделение в конце дня.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitView {
    pub id: FormationId,
    pub date: SimDate,
    pub status: Status,
    pub chief: Option<FormationId>,
    pub supplier: Option<FormationId>,
    pub juniors: Vec<FormationId>,
    pub own: Summary,
    pub branch: Summary,
    pub ability: Ability,
    pub limit: Factor,
    /// Какой была бы способность, будь каждый из множителей полным, в порядке `Factor::ALL`.
    pub relieved: [f64; 6],
    pub activity: f64,
    pub focus: Focus,
    pub people: Vec<PeopleRow>,
    pub equipment: Vec<EquipmentRow>,
    pub stocks: Vec<StockRow>,
    /// Сколько людей пришло за последние 90 дней: чем их больше, тем меньше сработавшихся.
    pub renewed: i64,
    /// Через сколько дней покоя и до какой доли вернётся способность, см. `StateRules::recovery`.
    pub recovery: Option<(u32, f64)>,
    /// Нет, если у подразделения нет штаба или мир создан до того, как штабы появились.
    pub office: Option<Office>,
}

/// Кто кому подчинён, сверху вниз, и чем располагает.
pub fn tree(file: &SaveFile, forces: &Forces, date: SimDate) -> Result<Vec<Row>, ForcesError> {
    Ok(Picture::read(file, forces, date)?.rows())
}

pub fn unit(
    file: &SaveFile,
    forces: &Forces,
    id: FormationId,
    date: SimDate,
) -> Result<UnitView, ForcesError> {
    let picture = Picture::read(file, forces, date)?;
    let rows = picture.rows();
    let Some(row) = rows.iter().find(|row| row.id == id) else {
        let name = forces.organization().formations()[id].name.clone();
        return Err(ForcesError::NoUnit { name, date });
    };
    let (norms, unit) = (forces.norms(), &picture.units[id.index()]);
    let staff = picture.staff(id);

    let places = |class: PersonClassId| {
        let mut rows = staff.people.iter();
        rows.find(|(other, _)| *other == class)
            .map_or(0, |(_, places)| *places)
    };
    let people = unit
        .strength
        .people
        .iter()
        .enumerate()
        .map(|(index, have)| {
            let class = PersonClassId::from_index(index);
            PeopleRow {
                class,
                have: *have,
                places: places(class),
            }
        });
    let equipment = norms.equipment.iter().map(|(class, _)| {
        let mut rows = staff.equipment.iter();
        let places = rows.find(|(other, _)| *other == class);
        EquipmentRow {
            class,
            ready: unit.strength.ready[class.index()],
            broken: unit.strength.broken[class.index()],
            places: places.map_or(0, |(_, places)| *places),
        }
    });
    let strengths: Vec<Strength> = picture.units.iter().map(|u| u.strength.clone()).collect();
    let level = |id: FormationId| picture.units[id.index()].activity;
    let demand = norms.demand(&picture.structure, &strengths, level);
    let stocks = norms.stocks.iter().zip(&unit.stocks).enumerate();
    let stocks = stocks.map(|(index, (stock, amount))| {
        let need = demand.total(id, index);
        StockRow {
            good: stock.good,
            amount: *amount,
            days: (need > 0).then(|| *amount as f64 / need as f64),
        }
    });
    let arrived = SeriesKey {
        subject: Subject::Formation(id),
        metric: Metric::Arrived,
    };
    let renewed = file.series(arrived, date.add_days(1 - RENEWAL), date)?;
    let recovery = forces
        .rules()
        .recovery(norms, staff, &unit.strength, &unit.state());
    let subject = Subject::Formation(id);
    let office = [Metric::Overload, Metric::ReportAge];
    let office = file.values(office.map(|metric| SeriesKey { subject, metric }), date)?;
    let office = match office[..] {
        [Some(overload), Some(report_age)] => Some(Office {
            overload: fraction(overload),
            report_age,
        }),
        _ => None,
    };
    Ok(UnitView {
        id,
        date,
        status: unit.status,
        chief: picture.structure.chief(id),
        supplier: picture.structure.supplier(id),
        juniors: picture.structure.juniors(id).to_vec(),
        own: row.own,
        branch: row.branch,
        ability: unit.ability,
        limit: row.own.limit,
        relieved: Factor::ALL.map(|factor| forces.rules().relieved(&unit.ability, factor)),
        activity: fraction(unit.activity.raw()),
        focus: unit.focus,
        people: people
            .filter(|row| row.have > 0 || row.places > 0)
            .collect(),
        equipment: equipment
            .filter(|row| row.ready + row.broken + row.places > 0)
            .collect(),
        stocks: stocks.collect(),
        renewed: renewed.iter().map(|(_, count)| count).sum(),
        recovery,
        office,
    })
}

/// Все подразделения в конце одного дня.
pub(crate) struct Picture<'a> {
    forces: &'a Forces,
    pub structure: Structure,
    pub units: Vec<Unit>,
}

/// То, что о подразделении записано в рядах.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unit {
    pub strength: Strength,
    pub stocks: Vec<i64>,
    pub ability: Ability,
    pub activity: Share,
    pub focus: Focus,
    pub status: Status,
}

impl Unit {
    /// Состояние, восстановленное по рядам. Подготовка у всех видов людей считается средней.
    fn state(&self) -> FormationState {
        let ability = &self.ability;
        let (classes, goods) = (self.strength.people.len(), self.stocks.len());
        let (training, cohesion) = (ability[Factor::Training], ability[Factor::Cohesion]);
        let mut state = FormationState::new(classes, goods, training, cohesion);
        state.load = 1.0 - ability[Factor::Freshness];
        state.supply.fill(ability[Factor::Supply]);
        state.focus = self.focus;
        state
    }
}

impl<'a> Picture<'a> {
    pub fn read(file: &SaveFile, forces: &'a Forces, date: SimDate) -> Result<Self, ForcesError> {
        known::<ForcesError>(file, date)?;
        let formations = forces.organization().formations();
        let ids: Vec<FormationId> = formations.iter().map(|(id, _)| id).collect();
        Ok(Self {
            forces,
            structure: forces.organization().structure(date),
            units: units(file, forces, &ids, date)?,
        })
    }

    fn staff(&self, id: FormationId) -> &Establishment {
        let formation = &self.forces.organization().formations()[id];
        &self.forces.norms().establishments[formation.establishment]
    }

    fn rows(&self) -> Vec<Row> {
        let tree = self.structure.tree();
        let mut totals: Vec<Total> = Vec::with_capacity(tree.len());
        let mut rows: Vec<(FormationId, usize, Summary)> = Vec::with_capacity(tree.len());
        // Строки всех вышестоящих и своя.
        let mut path = Vec::new();
        for (depth, id) in tree {
            let own = self.summary(id);
            path.truncate(depth);
            path.push(rows.len());
            rows.push((id, depth, own));
            totals.push(Total::default());
            for index in &path {
                totals[*index].add(&own);
            }
        }
        let rows = rows.into_iter().zip(totals);
        rows.map(|((id, depth, own), total)| Row {
            id,
            depth,
            status: self.units[id.index()].status,
            own,
            branch: total.summary(own),
        })
        .collect()
    }

    fn summary(&self, id: FormationId) -> Summary {
        let (staff, unit) = (self.staff(id), &self.units[id.index()]);
        let strength = &unit.strength;
        let people = staff.people.iter().map(|(class, places)| Fill {
            have: strength.people[class.index()].min(*places),
            places: *places,
        });
        let machines = staff.equipment.iter().map(|(class, places)| Fill {
            have: strength.ready[class.index()].min(*places),
            places: *places,
        });
        Summary {
            people: sum(people),
            machines: sum(machines),
            ability: unit.ability.value,
            limit: self.forces.rules().limit(&unit.ability),
        }
    }
}

/// Сумма по ветке подчинения.
#[derive(Default)]
struct Total {
    people: Fill,
    machines: Fill,
    ability: f64,
    /// Сколько мест в подразделениях, которые ограничивает каждый множитель.
    limits: [i64; 6],
}

impl Total {
    fn add(&mut self, unit: &Summary) {
        self.people.add(unit.people);
        self.machines.add(unit.machines);
        self.ability += unit.ability * unit.people.places as f64;
        self.limits[unit.limit as usize] += unit.people.places;
    }

    fn summary(&self, own: Summary) -> Summary {
        if self.people.places == own.people.places {
            return own;
        }
        let places = |factor: &Factor| self.limits[*factor as usize];
        // При равенстве побеждает первый.
        let limit = Factor::ALL.into_iter().rev().max_by_key(places);
        Summary {
            people: self.people,
            machines: self.machines,
            ability: self.ability / self.people.places as f64,
            limit: limit.expect("множителей шесть"),
        }
    }
}

fn sum(parts: impl Iterator<Item = Fill>) -> Fill {
    let mut total = Fill::default();
    parts.for_each(|part| total.add(part));
    total
}

fn fraction(millionths: i64) -> f64 {
    millionths as f64 / Share::SCALE as f64
}

/// Сводка о подразделении и обо всех, кем оно командует в день `date`, на вечер накануне. В отличие
/// от сводок, которые получает штаб, она точная.
pub(crate) fn exact_report(
    file: &SaveFile,
    forces: &Forces,
    id: FormationId,
    date: SimDate,
) -> Result<Report, ForcesError> {
    let structure = forces.organization().structure(date);
    let mut ids = vec![id];
    let mut next = 0;
    while let Some(id) = ids.get(next) {
        ids.extend(structure.juniors(*id).to_vec());
        next += 1;
    }
    let evening = date.add_days(-1);
    known::<ForcesError>(file, evening)?;
    let units = units(file, forces, &ids, evening)?;
    let formations = forces.organization().formations();
    let reports = ids.iter().zip(&units).map(|(id, unit)| {
        let staff = forces
            .norms()
            .staff(formations[*id].establishment, unit.status);
        Report::of(*id, evening, staff, &unit.strength, &unit.state())
    });
    let mut reports: Vec<Report> = reports.collect();
    let own = reports.remove(0);
    Ok(own.with(&reports))
}

/// Читает ряды подразделений за один день. Чего нет в рядах, того не было и в мире.
pub(crate) fn units(
    file: &SaveFile,
    forces: &Forces,
    ids: &[FormationId],
    date: SimDate,
) -> Result<Vec<Unit>, StoreError> {
    let norms = forces.norms();
    let classes = forces.rules().recruits.len();
    let formations = forces.organization().formations();
    let keys = ids
        .iter()
        .flat_map(|id| keys(forces, *id, &formations[*id]));
    let mut values = file.values(keys, date)?.into_iter();
    let mut found = || values.next().flatten();
    let machines = |thousandths: i64| Qty::from_raw(thousandths).units();
    let mut read = |_: &FormationId| {
        let mut next = || found().unwrap_or(0);
        let people = (0..classes).map(|_| next()).collect();
        let ready = norms.equipment.iter().map(|_| machines(next())).collect();
        let broken = norms.equipment.iter().map(|_| machines(next())).collect();
        let stocks = norms.stocks.iter().map(|_| next()).collect();
        let ability = Ability {
            value: fraction(next()),
            factors: Factor::ALL.map(|_| fraction(next())),
        };
        let activity = Share::from_raw(next());
        let focus = usize::try_from(next()).ok();
        let focus = focus.and_then(|number| Focus::ALL.get(number).copied());
        // В мире без командования подразделения всегда действуют, и такого ряда нет.
        let status = found().and_then(|number| usize::try_from(number).ok());
        let status = status.and_then(|number| Status::ALL.get(number).copied());
        Unit {
            strength: Strength {
                people,
                ready,
                broken,
            },
            stocks,
            ability,
            activity,
            focus: focus.unwrap_or_default(),
            status: status.unwrap_or(Status::Active),
        }
    };
    Ok(ids.iter().map(&mut read).collect())
}

/// Ряды подразделения в том порядке, в котором их читает `units`.
fn keys(forces: &Forces, id: FormationId, formation: &Formation) -> Vec<SeriesKey> {
    let norms = forces.norms();
    let goods = |good: GoodId| SeriesKey {
        subject: Subject::Holding(HoldingRef {
            book: GoodId::BOOK,
            account: formation.goods.0,
            asset: good.0,
        }),
        metric: Metric::Balance,
    };
    let classes = 0..forces.rules().recruits.len() as u32;
    let people = classes.map(|class| SeriesKey {
        subject: Subject::Holding(HoldingRef {
            book: BookKind::People,
            account: formation.people.0,
            asset: class,
        }),
        metric: Metric::Balance,
    });
    let equipment = || norms.equipment.iter().map(|(_, class)| class);
    let own = [Metric::Ability]
        .into_iter()
        .chain(Factor::ALL.map(Metric::Factor));
    let own = own.chain([Metric::Activity, Metric::Focus, Metric::Status]);
    let subject = Subject::Formation(id);
    people
        .chain(equipment().map(|class| goods(class.ready)))
        .chain(equipment().map(|class| goods(class.broken)))
        .chain(norms.stocks.iter().map(|stock| goods(stock.good)))
        .chain(own.map(|metric| SeriesKey { subject, metric }))
        .collect()
}
