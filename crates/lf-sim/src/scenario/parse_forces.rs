//! Чтение войск. Виды организаций, классы техники и нормы запаса описаны в `[forces]`
//! главного файла, остальное в таблицах.
//!
//! | Файл | Что в нём |
//! |---|---|
//! | `forces_establishments.csv` | штаты: столбец на каждую категорию людей и каждый класс техники |
//! | `forces_formations.csv` | подразделения: вид, штат, постоянный вышестоящий, чем заполнены |
//! | `forces_links.csv` | оперативное, обеспечивающее и временное подчинение |
//! | `forces_use.csv` | расход товаров в покое и при полном участии |
//! | `forces_reserves.csv` | люди и техника у штабов сверх их собственного штата |
//! | `forces_activity.csv` | участие в боевых действиях, пока его не считает модель |
//! | `forces_orders.csv` | распоряжения с датами, которые отдадут штабы |

use super::forces::{
    Activity, Army, CommandSetup, ForcesSetup, NewFormation, Opening, PlannedOrder, Transit,
};
use super::{AssetInfo, BookSetup};
use lf_core::book::{Account, AccountKind};
use lf_core::condition::{Factor, Focus};
use lf_core::date::SimDate;
use lf_core::directive::{Item, Order};
use lf_core::id::{
    EquipmentId, EstablishmentId, FormationId, GoodId, Id, OrgTypeId, PersonClassId, StateId, Table,
};
use lf_core::num::{Amount, NumError, People, Qty, Share, allocate};
use lf_military::command::CommandRules;
use lf_military::org::{
    CommandKind, Establishment, Formation, Headquarters, OrderKind, OrgType, Organization, Status,
};
use lf_military::state::{FormationState, StateRules};
use lf_military::supply::{Consumer, Equipment, Norms, Stock, Strength, Use};
use lf_world::table::{Loader, MAIN, Row, Sheet, TableError, file_error, keys, lookup};
use lf_world::{Role, State, World};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const ESTABLISHMENTS: &str = "forces_establishments.csv";
const FORMATIONS: &str = "forces_formations.csv";
const LINKS: &str = "forces_links.csv";
const USES: &str = "forces_use.csv";
const RESERVES: &str = "forces_reserves.csv";
const ACTIVITY: &str = "forces_activity.csv";
const ORDERS: &str = "forces_orders.csv";

/// Раздел `[forces]` главного файла.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ForcesEntry {
    repairers: Option<String>,
    #[serde(default)]
    leave: BTreeMap<String, f64>,
    #[serde(default)]
    recruits: BTreeMap<String, f64>,
    state: StateEntry,
    ability: AbilityEntry,
    /// Без этого раздела штабы ничего не узнают и не решают.
    command: Option<CommandEntry>,
    #[serde(default)]
    army: Vec<ArmyEntry>,
    #[serde(default)]
    org_type: Vec<OrgTypeEntry>,
    #[serde(default)]
    equipment: Vec<EquipmentEntry>,
    #[serde(default)]
    stock: Vec<StockEntry>,
}

/// Как меняется состояние подразделения, см. `StateRules`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateEntry {
    commanders: Option<String>,
    study_days: f64,
    peak_training: f64,
    bond_days: f64,
    peak_cohesion: f64,
    tire_days: f64,
    rest_days: f64,
    supply_days: f64,
    margin: f64,
}

/// Степени множителей способности.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AbilityEntry {
    people: f64,
    equipment: f64,
    supply: f64,
    training: f64,
    cohesion: f64,
    freshness: f64,
}

/// Как командуют штабы, см. `CommandRules`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandEntry {
    error: f64,
    alarm: f64,
    gap: f64,
    floor: f64,
    tired: f64,
    rested: f64,
    hungry: f64,
    fed: f64,
    kept: f64,
    transfer_days: u32,
    patience_days: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArmyEntry {
    state: String,
    people: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrgTypeEntry {
    key: String,
    name: String,
    #[serde(default)]
    parents: Vec<String>,
    /// Заданы вместе: у организации либо есть штаб, либо нет.
    capacity: Option<u32>,
    delay_days: Option<u32>,
    may: Option<Vec<OrderKind>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EquipmentEntry {
    key: String,
    name: String,
    wear_rest: f64,
    wear_active: f64,
    repair_days: u32,
    weight: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StockEntry {
    good: String,
    days: u32,
    depot_days: u32,
}

pub(super) fn read(
    entry: ForcesEntry,
    world: Option<&World>,
    start: SimDate,
    goods: &mut BookSetup<GoodId>,
    people: &mut BookSetup<PersonClassId>,
    files: &mut Loader<'_>,
) -> Result<(ForcesSetup, Option<CommandSetup>), TableError> {
    files.numbers()?;
    let world = world.ok_or_else(|| fail("войска описаны, а стран и карты в сценарии нет"))?;
    let types = types(entry.org_type)?;
    let states = keys(&world.states, |state| &state.key);
    let armies = armies(entry.army, &states, people)?;
    let mut norms = Norms {
        equipment: equipment(entry.equipment, goods)?,
        ..Norms::default()
    };
    let classes = keys(&people.assets, |class| &class.key);
    let class = |key: &str| lookup("вид людей", key, &classes).map_err(fail);
    norms.repairers = entry.repairers.as_deref().map(class).transpose()?;
    for (key, value) in &entry.leave {
        norms.leave.push((class(key)?, share(*value, "leave")?));
    }
    let known = keys(&goods.assets, |good| &good.key);
    for entry in entry.stock {
        // Пополнение приходит на следующий день, поэтому выдать больше, чем лежит, склад не может.
        if entry.days < 1 || entry.depot_days < 2 {
            let good = &entry.good;
            return Err(fail(format!(
                "запас «{good}»: нужны days не меньше 1 и depot_days не меньше 2"
            )));
        }
        let good = lookup("товар", &entry.good, &known).map_err(fail)?;
        if norms.stocks.iter().any(|stock| stock.good == good) {
            return Err(fail(format!("запас «{}» описан дважды", entry.good)));
        }
        norms.stocks.push(Stock {
            good,
            days: entry.days,
            depot_days: entry.depot_days,
        });
    }
    let machines = keys(&norms.equipment, |class| &class.key);
    norms.uses = uses(files, &known, &machines, &norms.stocks)?;
    norms.establishments = establishments(files, &people.assets, &norms.equipment)?;
    let recruits = recruits(&entry.recruits, &people.assets, &norms.establishments)?;
    let rules = rules(entry.state, &entry.ability, recruits, &classes)?;
    let command = entry.command.map(command_rules).transpose()?;

    let mut reader = Reader {
        types,
        norms,
        armies,
        world,
        start,
        goods,
        people,
        organization: Organization::default(),
        opening: Table::default(),
        strengths: Vec::new(),
    };
    reader.formations(files, &states)?;
    let formations = keys(reader.organization.formations(), |formation| &formation.key);
    reader.links(files, &formations)?;
    reader.reserves(files, &formations, &classes, &machines)?;
    reader.stocks();
    let command = match command {
        Some(rules) => {
            let (orders, future) = reader.orders(files, formations.clone(), &classes, &machines)?;
            Some(CommandSetup {
                rules,
                transit: reader.transit(&future)?,
                orders,
            })
        }
        None => None,
    };
    let forces = ForcesSetup {
        activity: activity(files, &formations)?,
        types: reader.types,
        norms: reader.norms,
        rules,
        armies: reader.armies,
        organization: reader.organization,
        opening: reader.opening,
    };
    Ok((forces, command))
}

fn command_rules(entry: CommandEntry) -> Result<CommandRules, TableError> {
    let rules = CommandRules {
        error: entry.error,
        alarm: entry.alarm,
        gap: entry.gap,
        floor: entry.floor,
        tired: entry.tired,
        rested: entry.rested,
        hungry: entry.hungry,
        fed: entry.fed,
        kept: entry.kept,
        transfer_days: entry.transfer_days,
        patience_days: entry.patience_days,
    };
    rules
        .validate()
        .map_err(|message| fail(format!("[forces.command] {message}")))?;
    Ok(rules)
}

fn fail(message: impl Into<String>) -> TableError {
    file_error(MAIN, message)
}

/// Доля из главного файла.
fn share(value: f64, field: &str) -> Result<Share, TableError> {
    let one = Share::SCALE as f64;
    let raw = (value * one).round();
    if !(0.0..=1.0).contains(&value) {
        return Err(fail(format!("{field} = {value}: нужно число от 0 до 1")));
    }
    if raw / one != value {
        return Err(fail(format!(
            "{field} = {value}: допустимо не более 6 знаков после точки"
        )));
    }
    Ok(Share::from_raw(raw as i64))
}

/// Доля из таблицы.
fn row_share(row: &Row<'_>, column: &str) -> Result<Share, TableError> {
    let share: Share = row.amount(column)?;
    if (Share::ZERO..=Share::ONE).contains(&share) {
        Ok(share)
    } else {
        Err(row.error(format!("столбец «{column}»: нужно число от 0 до 1")))
    }
}

fn required<'a>(files: &mut Loader<'a>, file: &str, columns: &[&str]) -> Result<Sheet, TableError> {
    files
        .sheet(file, columns)?
        .ok_or_else(|| file_error(file, "файл не найден"))
}

fn types(entries: Vec<OrgTypeEntry>) -> Result<Table<OrgTypeId, OrgType>, TableError> {
    let mut known = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let id = OrgTypeId::from_index(index);
        if known.insert(entry.key.clone(), id).is_some() {
            return Err(fail(format!(
                "вид организации «{}» описан дважды",
                entry.key
            )));
        }
    }
    let read = |entry: OrgTypeEntry| {
        let headquarters = match (entry.capacity, entry.delay_days, entry.may) {
            (Some(capacity @ 1..), Some(delay_days @ 1..), Some(may)) => Some(Headquarters {
                capacity,
                delay_days,
                may,
            }),
            (None, None, None) => None,
            _ => {
                return Err(fail(format!(
                    "вид организации «{}»: для штаба нужны capacity и delay_days не меньше 1 и may",
                    entry.key
                )));
            }
        };
        let parent = |key: &String| lookup("вид организации", key, &known).map_err(fail);
        Ok(OrgType {
            parents: entry.parents.iter().map(parent).collect::<Result<_, _>>()?,
            key: entry.key,
            name: entry.name,
            headquarters,
        })
    };
    entries.into_iter().map(read).collect()
}

fn armies(
    entries: Vec<ArmyEntry>,
    states: &BTreeMap<String, StateId>,
    people: &BookSetup<PersonClassId>,
) -> Result<Vec<Army>, TableError> {
    let accounts = keys(&people.accounts, |account| &account.key);
    let mut seen = BTreeSet::new();
    let read = |entry: ArmyEntry| {
        if !seen.insert(entry.state.clone()) {
            let state = &entry.state;
            return Err(fail(format!("войска страны «{state}» описаны дважды")));
        }
        let home = lookup("счёт людей", &entry.people, &accounts).map_err(fail)?;
        if people.accounts[home].kind != AccountKind::Boundary {
            let key = &entry.people;
            return Err(fail(format!("счёт «{key}» должен быть граничным")));
        }
        Ok(Army {
            state: lookup("страна", &entry.state, states).map_err(fail)?,
            home,
        })
    };
    entries.into_iter().map(read).collect()
}

/// Исправная и неисправная техника становятся двумя видами товара.
fn equipment(
    entries: Vec<EquipmentEntry>,
    goods: &mut BookSetup<GoodId>,
) -> Result<Table<EquipmentId, Equipment>, TableError> {
    let read = |entry: EquipmentEntry| {
        let mut good = |key: String, name: String| {
            goods.assets.push(AssetInfo {
                key,
                name,
                unit: "шт.".to_owned(),
            })
        };
        Ok(Equipment {
            ready: good(entry.key.clone(), entry.name.clone()),
            broken: good(
                format!("{}.repair", entry.key),
                format!("{}, в ремонте", entry.name),
            ),
            wear_rest: share(entry.wear_rest, "wear_rest")?,
            wear_active: share(entry.wear_active, "wear_active")?,
            repair_days: entry.repair_days.max(1),
            weight: share(entry.weight, "weight")?,
            key: entry.key,
            name: entry.name,
        })
    };
    entries.into_iter().map(read).collect()
}

/// Подготовка новичков по видам людей. Она нужна каждой категории, которая есть в штатах.
fn recruits(
    entries: &BTreeMap<String, f64>,
    classes: &Table<PersonClassId, AssetInfo>,
    staff: &Table<EstablishmentId, Establishment>,
) -> Result<Vec<f64>, TableError> {
    let known = keys(classes, |class| &class.key);
    for key in entries.keys() {
        lookup("вид людей", key, &known).map_err(fail)?;
    }
    let value = |(id, class): (PersonClassId, &AssetInfo)| {
        let mut places = staff.iter().flat_map(|(_, staff)| &staff.people);
        let serves = places.any(|(class, _)| *class == id);
        let key = &class.key;
        match entries.get(key) {
            Some(value) => Ok(*value),
            None if serves => Err(fail(format!(
                "в [forces.recruits] нет подготовки новичков «{key}»"
            ))),
            None => Ok(0.0),
        }
    };
    classes.iter().map(value).collect()
}

fn rules(
    entry: StateEntry,
    ability: &AbilityEntry,
    recruits: Vec<f64>,
    classes: &BTreeMap<String, PersonClassId>,
) -> Result<StateRules, TableError> {
    let class = |key: String| lookup("вид людей", &key, classes).map_err(fail);
    let rules = StateRules {
        commanders: entry.commanders.map(class).transpose()?,
        recruits,
        study_days: entry.study_days,
        peak_training: entry.peak_training,
        bond_days: entry.bond_days,
        peak_cohesion: entry.peak_cohesion,
        tire_days: entry.tire_days,
        rest_days: entry.rest_days,
        supply_days: entry.supply_days,
        margin: entry.margin,
        powers: Factor::ALL.map(|factor| match factor {
            Factor::People => ability.people,
            Factor::Equipment => ability.equipment,
            Factor::Supply => ability.supply,
            Factor::Training => ability.training,
            Factor::Cohesion => ability.cohesion,
            Factor::Freshness => ability.freshness,
        }),
    };
    rules.validate(classes.len()).map_err(fail)?;
    Ok(rules)
}

fn uses(
    files: &mut Loader<'_>,
    goods: &BTreeMap<String, GoodId>,
    machines: &BTreeMap<String, EquipmentId>,
    stocks: &[Stock],
) -> Result<Vec<Use>, TableError> {
    let Some(sheet) = files.sheet(USES, &["good", "by", "rest", "active"])? else {
        return Ok(Vec::new());
    };
    let mut seen = Seen::default();
    let read = |row: Row<'_>| {
        let (what, by) = (row.required("good")?, row.required("by")?);
        seen.first("расход", &row, &format!("{what}, {by}"))?;
        let good = row.lookup("товар", what, goods)?;
        if !stocks.iter().any(|stock| stock.good == good) {
            return Err(row.error("для этого товара нет нормы запаса, добавьте [[forces.stock]]"));
        }
        let by = match by {
            "thousand" => Consumer::ThousandPeople,
            key => Consumer::Equipment(row.lookup("класс техники", key, machines)?),
        };
        let (rest, active): (Qty, Qty) = (row.amount("rest")?, row.amount("active")?);
        if rest < Qty::ZERO || active < Qty::ZERO {
            return Err(row.error("расход не может быть отрицательным"));
        }
        Ok(Use {
            good,
            by,
            rest,
            active,
        })
    };
    sheet.rows().map(read).collect()
}

fn establishments(
    files: &mut Loader<'_>,
    classes: &Table<PersonClassId, AssetInfo>,
    machines: &Table<EquipmentId, Equipment>,
) -> Result<Table<EstablishmentId, Establishment>, TableError> {
    let mut columns = vec!["key", "name"];
    columns.extend(classes.iter().map(|(_, class)| class.key.as_str()));
    columns.extend(machines.iter().map(|(_, class)| class.key.as_str()));
    let sheet = required(files, ESTABLISHMENTS, &columns)?;
    let mut seen = Seen::default();
    let read = |row: Row<'_>| {
        let count = |key: &String| Ok(i64::from(row.whole(key)?.unwrap_or(0)));
        let key = seen.first("штат", &row, row.required("key")?)?;
        let mut people = Vec::new();
        for (id, class) in classes.iter() {
            people.push((id, count(&class.key)?));
        }
        let mut equipment = Vec::new();
        for (id, class) in machines.iter() {
            equipment.push((id, count(&class.key)?));
        }
        people.retain(|(_, count)| *count > 0);
        equipment.retain(|(_, count)| *count > 0);
        if people.is_empty() {
            return Err(row.error(format!("в штате «{key}» нет людей")));
        }
        Ok(Establishment {
            key,
            name: row.required("name")?.to_owned(),
            people,
            equipment,
        })
    };
    sheet.rows().map(read).collect()
}

fn activity(
    files: &mut Loader<'_>,
    formations: &BTreeMap<String, FormationId>,
) -> Result<Vec<Activity>, TableError> {
    let Some(sheet) = files.sheet(ACTIVITY, &["formation", "from", "until", "level"])? else {
        return Ok(Vec::new());
    };
    let mut patches: Vec<(u64, Activity)> = Vec::new();
    for row in sheet.rows() {
        let date = |column: &str| {
            let empty = || row.error(format!("столбец «{column}» не заполнен"));
            row.date(column)?.ok_or_else(empty)
        };
        let formation = row.lookup("ключ подразделения", row.required("formation")?, formations)?;
        let (from, until) = (date("from")?, date("until")?);
        if until < from {
            return Err(row.error(format!("последний день {until} раньше первого {from}")));
        }
        let overlaps = |(_, other): &&(u64, Activity)| {
            other.formation == formation && other.from <= until && from <= other.until
        };
        if let Some((line, _)) = patches.iter().find(overlaps) {
            let text = format!("участие на часть этих дней уже задано в строке {line}");
            return Err(row.error(text));
        }
        let level = row_share(&row, "level")?;
        patches.push((
            row.line,
            Activity {
                formation,
                from,
                until,
                level,
            },
        ));
    }
    Ok(patches.into_iter().map(|(_, patch)| patch).collect())
}

/// Ключи, которые уже встретились в таблице.
#[derive(Default)]
struct Seen(BTreeMap<String, u64>);

impl Seen {
    fn first(&mut self, what: &str, row: &Row<'_>, key: &str) -> Result<String, TableError> {
        match self.0.insert(key.to_owned(), row.line) {
            Some(line) => Err(row.error(format!("{what} «{key}» уже есть в строке {line}"))),
            None => Ok(key.to_owned()),
        }
    }
}

/// Собирает структуру и начальные остатки.
struct Reader<'a> {
    types: Table<OrgTypeId, OrgType>,
    norms: Norms,
    armies: Vec<Army>,
    world: &'a World,
    start: SimDate,
    goods: &'a mut BookSetup<GoodId>,
    people: &'a mut BookSetup<PersonClassId>,
    organization: Organization,
    opening: Table<FormationId, Opening>,
    /// Сколько людей и исправных машин оказалось на счетах.
    strengths: Vec<Strength>,
}

impl Reader<'_> {
    fn formations(
        &mut self,
        files: &mut Loader<'_>,
        states: &BTreeMap<String, StateId>,
    ) -> Result<(), TableError> {
        let columns = [
            "key",
            "name",
            "state",
            "kind",
            "establishment",
            "senior",
            "people",
            "equipment",
            "training",
            "cohesion",
        ];
        let sheet = required(files, FORMATIONS, &columns)?;
        let types = keys(&self.types, |kind| &kind.key);
        let establishments = keys(&self.norms.establishments, |staff| &staff.key);
        let mut seen = Seen::default();
        let mut known = BTreeMap::new();
        for row in sheet.rows() {
            let key = seen.first("подразделение", &row, row.required("key")?)?;
            let name = row.required("name")?.to_owned();
            let state = row.lookup("ключ страны", row.required("state")?, states)?;
            if !matches!(self.world.states[state].role, Role::Side(_)) {
                let key = &self.world.states[state].key;
                return Err(row.error(format!(
                    "«{key}» не воюет, войск у этой страны быть не может"
                )));
            }
            if !self.armies.iter().any(|army| army.state == state) {
                let key = &self.world.states[state].key;
                return Err(row.error(format!("для страны «{key}» нет записи [[forces.army]]")));
            }
            let kind = row.lookup("вид организации", row.required("kind")?, &types)?;
            let staff = row.required("establishment")?;
            let establishment = row.lookup("штат", staff, &establishments)?;
            let account = Account {
                key: key.clone(),
                name: name.clone(),
                kind: AccountKind::Internal,
            };
            let formation = Formation {
                key: key.clone(),
                name,
                state,
                kind,
                establishment,
                status: Status::Active,
                formed: None,
                disbanded: None,
                origin: Vec::new(),
                people: self.people.accounts.push(account.clone()),
                goods: self.goods.accounts.push(account),
            };
            let shares = (row_share(&row, "people")?, row_share(&row, "equipment")?);
            self.fill(&formation, shares)
                .map_err(|error| row.error(error.to_string()))?;
            let id = self
                .organization
                .create(&self.types, formation, &[], self.start)
                .map_err(|error| row.error(error.to_string()))?;
            self.opening.push(Opening {
                training: row_share(&row, "training")?,
                cohesion: row_share(&row, "cohesion")?,
            });
            known.insert(key, id);
        }
        // Вышестоящий может стоять в таблице и ниже подчинённого.
        for (index, row) in sheet.rows().enumerate() {
            if let Some(senior) = row.optional("senior") {
                let senior = row.lookup("ключ подразделения", senior, &known)?;
                let junior = FormationId::from_index(index);
                let kind = CommandKind::Administrative;
                self.organization
                    .reassign(&self.types, junior, kind, Some(senior), self.start)
                    .map_err(|error| row.error(error.to_string()))?;
            }
        }
        Ok(())
    }

    /// Заполняет счета подразделения: доля штата людей и доля штатной техники.
    fn fill(
        &mut self,
        formation: &Formation,
        (people, equipment): (Share, Share),
    ) -> Result<(), NumError> {
        let staff = &self.norms.establishments[formation.establishment];
        let part = |count: i64, share: Share| {
            let one = i128::from(Share::SCALE);
            let scaled = i128::from(count) * i128::from(share.raw());
            i64::try_from((scaled + one / 2) / one).map_err(|_| NumError::Overflow)
        };
        let places: Vec<i64> = staff.people.iter().map(|(_, count)| *count).collect();
        let total = part(places.iter().sum(), people)?;
        let mut strength = Strength {
            people: vec![0; self.people.assets.len()],
            ready: vec![0; self.norms.equipment.len()],
            broken: vec![0; self.norms.equipment.len()],
        };
        // Пока главное дело не выбрано, подразделение учится, и ремонт идёт медленнее обычного.
        let pace = FormationState::new(0, 0, 0.0, 0.0).effort(Focus::Repair);
        for ((class, _), count) in staff.people.iter().zip(allocate(total, &places)?) {
            strength.people[class.index()] = count;
            self.people
                .opening
                .push((formation.people, *class, People::from_raw(count)));
        }
        for (id, count) in &staff.equipment {
            let class = &self.norms.equipment[*id];
            let count = part(*count, equipment)?;
            // Мир начинается с обычной для мирного времени доли машин в ремонте.
            let days = i64::from(class.repair_days) * FormationState::PACE;
            let busy = i128::from(class.wear_rest.raw()) * i128::from(days);
            let all = busy + i128::from(Share::SCALE * pace);
            let broken = (i128::from(count) * busy + all / 2) / all;
            let broken = i64::try_from(broken).map_err(|_| NumError::Overflow)?;
            strength.ready[id.index()] = count - broken;
            strength.broken[id.index()] = broken;
            for (good, count) in [(class.ready, count - broken), (class.broken, broken)] {
                self.goods
                    .opening
                    .push((formation.goods, good, Qty::whole(count)?));
            }
        }
        self.strengths.push(strength);
        Ok(())
    }

    fn links(
        &mut self,
        files: &mut Loader<'_>,
        formations: &BTreeMap<String, FormationId>,
    ) -> Result<(), TableError> {
        let Some(sheet) = files.sheet(LINKS, &["junior", "kind", "senior", "until"])? else {
            return Ok(());
        };
        for row in sheet.rows() {
            let find =
                |column: &str| row.lookup("ключ подразделения", row.required(column)?, formations);
            let (junior, senior) = (find("junior")?, find("senior")?);
            let kind = match row.required("kind")? {
                "operational" => CommandKind::Operational,
                "support" => CommandKind::Support,
                "temporary" => CommandKind::Temporary,
                other => {
                    return Err(row.error(format!(
                        "вид подчинения «{other}» неизвестен, допустимы operational, support и \
                         temporary; постоянный вышестоящий указан в {FORMATIONS}"
                    )));
                }
            };
            let done = match (kind, row.date("until")?) {
                (CommandKind::Temporary, Some(until)) => {
                    self.organization
                        .group(&self.types, senior, &[junior], self.start, until)
                }
                (CommandKind::Temporary, None) => {
                    return Err(row.error("для временного подчинения заполните столбец «until»"));
                }
                (_, Some(_)) => {
                    return Err(row.error("столбец «until» нужен только временному подчинению"));
                }
                (kind, None) => {
                    let senior = Some(senior);
                    self.organization
                        .reassign(&self.types, junior, kind, senior, self.start)
                }
            };
            done.map_err(|error| row.error(error.to_string()))?;
        }
        Ok(())
    }

    fn reserves(
        &mut self,
        files: &mut Loader<'_>,
        formations: &BTreeMap<String, FormationId>,
        classes: &BTreeMap<String, PersonClassId>,
        machines: &BTreeMap<String, EquipmentId>,
    ) -> Result<(), TableError> {
        let Some(sheet) = files.sheet(RESERVES, &["formation", "item", "count"])? else {
            return Ok(());
        };
        let items = items(classes, machines);
        for row in sheet.rows() {
            let holder =
                row.lookup("ключ подразделения", row.required("formation")?, formations)?;
            let item = row.lookup("вид людей или техники", row.required("item")?, &items)?;
            let count = row.whole("count")?.unwrap_or(0);
            let count = i64::from(count);
            let formation = &self.organization.formations()[holder];
            let strength = &mut self.strengths[holder.index()];
            let added = match item {
                Item::People(class) => {
                    strength.people[class.index()] += count;
                    let amount = People::from_raw(count);
                    add(&mut self.people.opening, formation.people, class, amount)
                }
                Item::Equipment(id) => {
                    strength.ready[id.index()] += count;
                    let class = &self.norms.equipment[id];
                    let opening = &mut self.goods.opening;
                    // У каждой исправной машины есть место среди неисправных: там она окажется
                    // после поломки.
                    add(opening, formation.goods, class.broken, Qty::ZERO)
                        .and_then(|()| Qty::whole(count))
                        .and_then(|amount| add(opening, formation.goods, class.ready, amount))
                }
            };
            added.map_err(|error| row.error(error.to_string()))?;
        }
        Ok(())
    }

    /// Мир начинается с полными запасами.
    fn stocks(&mut self) {
        let structure = self.organization.structure(self.start);
        let full = |_| Share::ONE;
        let full = self.norms.demand(&structure, &self.strengths, full);
        let targets = self.norms.targets(&full, self.strengths.len());
        for (id, formation) in self.organization.formations().iter() {
            for (stock, target) in self.norms.stocks.iter().zip(&targets[id]) {
                let amount = Qty::from_raw(target.total());
                self.goods
                    .opening
                    .push((formation.goods, stock.good, amount));
            }
        }
    }

    /// Счета людей и техники в дороге. Дорога и штабы могут держать всё, что есть в штатах их
    /// страны: штаб собирает резерв и для подчинённых. `future` — структура после всех распоряжений
    /// сценария.
    fn transit(&mut self, future: &Organization) -> Result<Vec<Transit>, TableError> {
        let mut roads = Vec::new();
        for army in self.armies.clone() {
            let state = &self.world.states[army.state];
            let account = Account {
                key: road_key(state),
                name: format!("{}: в пути", state.name),
                kind: AccountKind::Internal,
            };
            let road = Transit {
                people: self.people.accounts.push(account.clone()),
                goods: self.goods.accounts.push(account),
            };
            let staff = of_state(future, army.state);
            let staff = staff.map(|row| &self.norms.establishments[row.establishment]);
            let staff: Vec<&Establishment> = staff.collect();
            let classes = staff.iter().flat_map(|staff| &staff.people);
            let classes: BTreeSet<PersonClassId> = classes.map(|(class, _)| *class).collect();
            let machines = staff.iter().flat_map(|staff| &staff.equipment);
            let machines: BTreeSet<EquipmentId> = machines.map(|(class, _)| *class).collect();
            let headquarters = |row: &&Formation| self.types[row.kind].headquarters.is_some();
            let holders = of_state(&self.organization, army.state).filter(headquarters);
            let mut holders: Vec<_> = holders.map(|row| (row.people, row.goods)).collect();
            holders.push((road.people, road.goods));
            let machines = machines.iter().map(|class| &self.norms.equipment[*class]);
            let mut goods: Vec<GoodId> = machines.flat_map(|m| [m.ready, m.broken]).collect();
            goods.extend(self.norms.stocks.iter().map(|stock| stock.good));
            for (people, stock) in holders {
                for class in &classes {
                    add(&mut self.people.opening, people, *class, People::ZERO)
                        .map_err(|error| fail(error.to_string()))?;
                }
                for good in &goods {
                    add(&mut self.goods.opening, stock, *good, Qty::ZERO)
                        .map_err(|error| fail(error.to_string()))?;
                }
            }
            roads.push(road);
        }
        Ok(roads)
    }

    /// Распоряжения сценария и структура, которая из них получится. Чтобы ошибка в структуре
    /// нашлась сразу, а не через полгода счёта, они выполняются на её копии.
    fn orders(
        &self,
        files: &mut Loader<'_>,
        mut formations: BTreeMap<String, FormationId>,
        classes: &BTreeMap<String, PersonClassId>,
        machines: &BTreeMap<String, EquipmentId>,
    ) -> Result<(Vec<PlannedOrder>, Organization), TableError> {
        let columns = [
            "date",
            "issuer",
            "recipient",
            "order",
            "target",
            "until",
            "items",
            "name",
            "kind",
            "establishment",
            "origin",
        ];
        let mut organization = self.organization.clone();
        let Some(sheet) = files.sheet(ORDERS, &columns)? else {
            return Ok((Vec::new(), organization));
        };
        let words = OrderWords {
            types: keys(&self.types, |kind| &kind.key),
            establishments: keys(&self.norms.establishments, |staff| &staff.key),
            items: items(classes, machines),
        };
        let mut orders: Vec<PlannedOrder> = Vec::new();
        for row in sheet.rows() {
            let order = words.read(&row, &mut formations)?;
            if let Some(new) = order.creates.as_ref().filter(|new| self.is_taken(&new.key)) {
                let message = format!("ключ «{}» уже занят другим счётом", new.key);
                return Err(row.error(message));
            }
            let last = orders.last().map_or(self.start, |order| order.date);
            if order.date < last || order.date <= self.start {
                return Err(row.error(format!(
                    "дата {} не позже начала мира или раньше предыдущей строки",
                    order.date
                )));
            }
            self.rehearse(&mut organization, &order)
                .map_err(|message| row.error(message))?;
            orders.push(order);
        }
        Ok((orders, organization))
    }

    /// Есть ли счёт с таким ключом. У нового подразделения будут свои счета, и их ищут по ключу.
    fn is_taken(&self, key: &str) -> bool {
        let people = self.people.accounts.iter().map(|(_, account)| account);
        let goods = self.goods.accounts.iter().map(|(_, account)| account);
        let mut roads = self
            .armies
            .iter()
            .map(|army| &self.world.states[army.state]);
        people.chain(goods).any(|account| account.key == key)
            || roads.any(|state| road_key(state) == key)
    }

    /// Выполняет распоряжение на копии структуры в день, когда оно дойдёт.
    fn rehearse(&self, organization: &mut Organization, plan: &PlannedOrder) -> Result<(), String> {
        let key = |organization: &Organization, id: FormationId| {
            organization.formations()[id].key.clone()
        };
        let kind = self.types[organization.formations()[plan.issuer].kind].clone();
        let headquarters = kind
            .headquarters
            .filter(|staff| staff.may.contains(&plan.order.kind()));
        let Some(headquarters) = headquarters else {
            let issuer = key(organization, plan.issuer);
            return Err(format!(
                "«{issuer}» ({}) не вправе отдать такое распоряжение, см. may",
                kind.name
            ));
        };
        let date = plan.date.add_days(headquarters.delay_days as i32);
        let recipient = plan.recipient;
        if !organization.is_alive(recipient, date) {
            let key = key(organization, recipient);
            return Err(format!(
                "«{key}» на {date} не существует или расформировывается"
            ));
        }
        let itself = matches!(plan.order, Order::Form { .. } | Order::Group { .. });
        if recipient == plan.issuer && !itself {
            let key = key(organization, recipient);
            return Err(format!("«{key}» не может приказать это самому себе"));
        }
        if let Order::HandOver { to, .. } | Order::Disband { into: to } = plan.order {
            let state = |id: FormationId| organization.formations()[id].state;
            let key = key(organization, to);
            if to == recipient {
                return Err(format!("«{key}» не может передать что-то самому себе"));
            }
            if state(to) != state(recipient) {
                return Err(format!("«{key}» принадлежит другой стране"));
            }
        }
        let structure = organization.structure(date);
        if recipient != plan.issuer && !structure.chiefs(recipient).any(|id| id == plan.issuer) {
            let (issuer, recipient) =
                (key(organization, plan.issuer), key(organization, recipient));
            return Err(format!("«{issuer}» на {date} не командует «{recipient}»"));
        }
        let types = &self.types;
        let text = |error: lf_military::org::OrgError| error.to_string();
        match &plan.order {
            Order::Form { .. } => {
                let new = plan
                    .creates
                    .as_ref()
                    .expect("у «сформировать» есть описание");
                let above = &organization.formations()[recipient];
                let formation = new.formation(above, date);
                let senior = [(CommandKind::Administrative, recipient)];
                organization
                    .create(types, formation, &senior, date)
                    .map_err(text)?;
            }
            Order::Reassign { kind, senior } => organization
                .reassign(types, recipient, *kind, Some(*senior), date)
                .map_err(text)?,
            Order::Group { members, until } => organization
                .group(types, recipient, members, date, *until)
                .map_err(text)?,
            Order::Disband { .. } => {
                organization.begin_disband(recipient, date).map_err(text)?;
                organization.finish_disband(recipient, date).map_err(text)?;
            }
            Order::Replenish { .. } | Order::HandOver { .. } | Order::Restore | Order::Priority => {
            }
        }
        for id in plan.order.others() {
            if !organization.is_alive(*id, date) {
                let key = key(organization, *id);
                return Err(format!(
                    "«{key}» на {date} не существует или расформировывается"
                ));
            }
        }
        Ok(())
    }
}

/// Ключ счёта, на котором лежит то, что в пути.
fn road_key(state: &State) -> String {
    format!("{}.transit", state.key)
}

/// Слова, которые встречаются в таблице распоряжений.
struct OrderWords {
    types: BTreeMap<String, OrgTypeId>,
    establishments: BTreeMap<String, EstablishmentId>,
    items: BTreeMap<String, Item>,
}

impl OrderWords {
    /// Читает строку. Новое подразделение сразу попадает в `formations`: следующие строки могут на
    /// него ссылаться.
    fn read(
        &self,
        row: &Row<'_>,
        formations: &mut BTreeMap<String, FormationId>,
    ) -> Result<PlannedOrder, TableError> {
        const KINDS: [(&str, &[&str]); 8] = [
            ("replenish", &["items"]),
            ("hand_over", &["target", "items"]),
            ("restore", &[]),
            ("priority", &[]),
            ("reassign", &["target", "kind"]),
            (
                "form",
                &["target", "name", "kind", "establishment", "origin"],
            ),
            ("disband", &["target"]),
            ("group", &["target", "until"]),
        ];
        let known: BTreeMap<String, usize> = (KINDS.iter().enumerate())
            .map(|(index, (word, _))| ((*word).to_owned(), index))
            .collect();
        let (word, columns) = KINDS[row.lookup("распоряжение", row.required("order")?, &known)?];
        let all = KINDS.iter().flat_map(|(_, columns)| *columns);
        let mut extra = all.filter(|column| !columns.contains(column));
        if let Some(column) = extra.find(|column| row.optional(column).is_some()) {
            return Err(row.error(format!("распоряжению «{word}» столбец «{column}» не нужен")));
        }
        let date = |column: &str| {
            let empty = || row.error(format!("столбец «{column}» не заполнен"));
            row.date(column)?.ok_or_else(empty)
        };
        let find = |key: &str| row.lookup("ключ подразделения", key, formations);
        let target = || find(row.required("target")?);
        let list = |column: &str| -> Result<Vec<FormationId>, TableError> {
            let keys = row.optional(column).unwrap_or_default();
            keys.split_whitespace().map(find).collect()
        };
        let mut creates = None;
        let order = match word {
            "replenish" => Order::Replenish {
                items: self.items(row)?,
            },
            "hand_over" => Order::HandOver {
                to: target()?,
                items: self.items(row)?,
            },
            "restore" => Order::Restore,
            "priority" => Order::Priority,
            "reassign" => Order::Reassign {
                senior: target()?,
                kind: link_kind(row, row.required("kind")?)?,
            },
            "form" => {
                let key = row.required("target")?.to_owned();
                if formations.contains_key(&key) {
                    return Err(row.error(format!("подразделение «{key}» уже есть")));
                }
                let staff = row.required("establishment")?;
                creates = Some(NewFormation {
                    name: row.required("name")?.to_owned(),
                    kind: row.lookup("вид организации", row.required("kind")?, &self.types)?,
                    establishment: row.lookup("штат", staff, &self.establishments)?,
                    origin: list("origin")?,
                    key,
                });
                Order::Form {
                    formation: FormationId::from_index(formations.len()),
                }
            }
            "disband" => Order::Disband { into: target()? },
            _ => {
                let members = list("target")?;
                if members.is_empty() {
                    return Err(row.error("столбец «target» не заполнен"));
                }
                Order::Group {
                    members,
                    until: date("until")?,
                }
            }
        };
        let plan = PlannedOrder {
            date: date("date")?,
            issuer: find(row.required("issuer")?)?,
            recipient: find(row.required("recipient")?)?,
            order,
            creates,
        };
        if let Some(new) = &plan.creates {
            formations.insert(new.key.clone(), FormationId::from_index(formations.len()));
        }
        Ok(plan)
    }

    /// Список вида «contract 200; tank 5».
    fn items(&self, row: &Row<'_>) -> Result<Vec<(Item, i64)>, TableError> {
        let mut items: Vec<(Item, i64)> = Vec::new();
        for part in row.required("items")?.split(';') {
            let words: Vec<&str> = part.split_whitespace().collect();
            let count = |text: &str| text.parse::<u32>().ok().filter(|count| *count > 0);
            let (key, count) = match words[..] {
                [key, count_text] if count(count_text).is_some() => (key, count(count_text)),
                _ => (part, None),
            };
            let Some(count) = count else {
                let text = format!(
                    "«{}»: нужен вид и число, например «contract 200; tank 5»",
                    key.trim()
                );
                return Err(row.error(text));
            };
            let item = row.lookup("вид людей или техники", key, &self.items)?;
            if items.iter().any(|(other, _)| *other == item) {
                return Err(row.error(format!("«{key}» указан дважды")));
            }
            items.push((item, i64::from(count)));
        }
        Ok(items)
    }
}

/// Вид подчинения, который можно изменить распоряжением.
fn link_kind(row: &Row<'_>, word: &str) -> Result<CommandKind, TableError> {
    match word {
        "administrative" => Ok(CommandKind::Administrative),
        "operational" => Ok(CommandKind::Operational),
        "support" => Ok(CommandKind::Support),
        other => Err(row.error(format!(
            "вид подчинения «{other}» неизвестен, допустимы administrative, operational и support"
        ))),
    }
}

/// Люди и машины по ключам их видов.
fn items(
    classes: &BTreeMap<String, PersonClassId>,
    machines: &BTreeMap<String, EquipmentId>,
) -> BTreeMap<String, Item> {
    let people = classes.iter().map(|(key, id)| (key, Item::People(*id)));
    let equipment = machines.iter().map(|(key, id)| (key, Item::Equipment(*id)));
    let all = people.chain(equipment);
    all.map(|(key, item)| (key.clone(), item)).collect()
}

fn of_state(organization: &Organization, state: StateId) -> impl Iterator<Item = &Formation> {
    let all = organization.formations().iter();
    all.map(|(_, formation)| formation)
        .filter(move |formation| formation.state == state)
}

/// Прибавляет к начальному остатку, если он уже есть.
fn add<K: Copy + PartialEq, A: Copy + PartialEq, N: Amount>(
    opening: &mut Vec<(K, A, N)>,
    account: K,
    asset: A,
    amount: N,
) -> Result<(), NumError> {
    let same = |row: &&mut (K, A, N)| (row.0, row.1) == (account, asset);
    match opening.iter_mut().find(same) {
        Some(row) => row.2 = row.2.checked_add(amount)?,
        None => opening.push((account, asset, amount)),
    }
    Ok(())
}
