//! Войска в сценарии: структура, нормы и начальное состояние.

use super::{BookSetup, Scenario};
use lf_core::book::{Account, AccountKind, Asset, BookKind, PostingKind};
use lf_core::date::SimDate;
use lf_core::directive::{Item, Order};
use lf_core::id::{
    EquipmentId, EstablishmentId, FormationId, GoodId, Id, OrgTypeId, PeopleAccountId,
    PersonClassId, StateId, StockAccountId, Table,
};
use lf_core::num::Share;
use lf_military::command::CommandRules;
use lf_military::org::{Formation, OrgType, Organization, Status};
use lf_military::state::StateRules;
use lf_military::supply::{Consumer, Norms};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Войска на начало мира. Люди, техника и запасы лежат в начальных остатках книг.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForcesSetup {
    pub types: Table<OrgTypeId, OrgType>,
    pub norms: Norms,
    pub rules: StateRules,
    pub armies: Vec<Army>,
    pub organization: Organization,
    pub opening: Table<FormationId, Opening>,
    pub activity: Vec<Activity>,
}

/// Как командуют штабы.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandSetup {
    pub rules: CommandRules,
    /// Счета людей и техники в дороге, по одному на армию, в порядке `ForcesSetup::armies`.
    pub transit: Vec<Transit>,
    /// Распоряжения, которые задал сценарий, по порядку дат.
    pub orders: Vec<PlannedOrder>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transit {
    pub people: PeopleAccountId,
    pub goods: StockAccountId,
}

/// Распоряжение, которое штаб отдаст в назначенный день.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedOrder {
    pub date: SimDate,
    pub issuer: FormationId,
    pub recipient: FormationId,
    pub order: Order,
    /// Кого создаёт распоряжение «сформировать». Новые подразделения получают номера по порядку
    /// строк, следующие за номерами тех, кто есть с начала мира.
    pub creates: Option<NewFormation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFormation {
    pub key: String,
    pub name: String,
    pub kind: OrgTypeId,
    pub establishment: EstablishmentId,
    /// Из кого создано при слиянии или разделении.
    pub origin: Vec<FormationId>,
}

impl NewFormation {
    /// Запись о подразделении, которое появится в день `date` под началом `senior`. Счета у него
    /// пока чужие: свои открывают там, где есть книги.
    pub(crate) fn formation(&self, senior: &Formation, date: SimDate) -> Formation {
        Formation {
            key: self.key.clone(),
            name: self.name.clone(),
            state: senior.state,
            kind: self.kind,
            establishment: self.establishment,
            status: Status::Forming,
            formed: Some(date),
            disbanded: None,
            origin: self.origin.clone(),
            people: senior.people,
            goods: senior.goods,
        }
    }
}

impl CommandSetup {
    /// Проверяет ссылки: раздел мог прийти из испорченного файла.
    pub(super) fn validate(&self, scenario: &Scenario) -> Result<(), String> {
        let Some(forces) = &scenario.forces else {
            return Err("командование описано, а войск нет".to_owned());
        };
        self.rules.validate()?;
        let lost = "командование ссылается на то, чего в сценарии нет";
        let check = |known: bool| known.then_some(()).ok_or_else(|| lost.to_owned());

        let (goods, people) = (&scenario.goods, &scenario.people);
        let internal = |account: Option<&Account>| {
            account.is_some_and(|account| account.kind == AccountKind::Internal)
        };
        let known = |transit: &Transit| {
            internal(people.accounts.get(transit.people))
                && internal(goods.accounts.get(transit.goods))
        };
        check(self.transit.len() == forces.armies.len() && self.transit.iter().all(known))?;
        let mut roads = self.transit.iter();
        if roads.any(|road| touches(goods, road.goods) || touches(people, road.people)) {
            return Err("поток не может менять счёт людей или техники в дороге".to_owned());
        }

        let mut count = forces.organization.formations().len();
        let item = |item: &Item| match item {
            Item::People(id) => id.index() < people.assets.len(),
            Item::Equipment(id) => id.index() < forces.norms.equipment.len(),
        };
        let mut last = scenario.start;
        for planned in &self.orders {
            let formation = |id: &FormationId| id.index() < count;
            let staff = |id: EstablishmentId| id.index() < forces.norms.establishments.len();
            let new = planned.creates.iter().all(|new| {
                new.kind.index() < forces.types.len()
                    && staff(new.establishment)
                    && new.origin.iter().all(formation)
            });
            check(new && formation(&planned.issuer) && formation(&planned.recipient))?;
            // Новое подразделение получает следующий номер.
            let creates =
                matches!(&planned.order, Order::Form { formation } if formation.index() == count);
            check(creates == planned.creates.is_some())?;
            count += usize::from(creates);
            let others = planned.order.others().iter();
            check(others.clone().all(|id| id.index() < count))?;
            let items = planned.order.items();
            check(items.iter().all(|(id, count)| item(id) && *count > 0))?;
            let kinds: BTreeSet<Item> = items.iter().map(|(id, _)| *id).collect();
            check(kinds.len() == items.len())?;
            check(planned.date > scenario.start && planned.date >= last)?;
            last = planned.date;

            let leaves = matches!(planned.order, Order::Disband { .. });
            let leaving = forces.organization.formations().get(planned.recipient);
            if let Some(leaving) = leaving.filter(|_| leaves)
                && (touches(goods, leaving.goods) || touches(people, leaving.people))
            {
                // Ввоз продолжал бы идти на счёт того, кого уже нет.
                let key = &leaving.key;
                return Err(format!("«{key}» получает ввоз, его нельзя расформировать"));
            }
        }
        Ok(())
    }
}

/// Меняет ли этот счёт какой-нибудь поток.
fn touches<A: Asset>(setup: &BookSetup<A>, account: A::Account) -> bool {
    let mut flows = setup.flows.iter();
    flows.any(|(_, flow)| flow.from == account || flow.to == Some(account))
}

/// Войска одной страны.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Army {
    pub state: StateId,
    /// Граничный счёт, на который уходят уволенные.
    pub home: PeopleAccountId,
}

/// Состояние подразделения на начало мира.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    pub training: Share,
    pub cohesion: Share,
}

/// Участие подразделения в боевых действиях с дня `from` по день `until` включительно.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub formation: FormationId,
    pub from: SimDate,
    pub until: SimDate,
    pub level: Share,
}

impl ForcesSetup {
    /// Проверяет ссылки: раздел мог прийти из испорченного файла.
    pub(super) fn validate(&self, scenario: &Scenario) -> Result<(), String> {
        let Self {
            types,
            norms,
            rules,
            armies,
            organization,
            opening,
            activity,
        } = self;
        let check = |known: bool, what: &str| {
            let error = || format!("{what} ссылается на то, чего в сценарии нет");
            known.then_some(()).ok_or_else(error)
        };
        let good = |id: GoodId| id.index() < scenario.goods.assets.len();
        let class = |id: PersonClassId| id.index() < scenario.people.assets.len();
        let machine = |id: EquipmentId| id.index() < norms.equipment.len();
        for (_, kind) in types.iter() {
            let known = kind.parents.iter().all(|id| id.index() < types.len());
            check(known, &format!("вид организации «{}»", kind.key))?;
        }
        for (_, equipment) in norms.equipment.iter() {
            let known = good(equipment.ready) && good(equipment.broken);
            check(known, &format!("класс техники «{}»", equipment.key))?;
        }
        for (_, staff) in norms.establishments.iter() {
            let known = staff.people.iter().all(|(id, _)| class(*id))
                && staff.equipment.iter().all(|(id, _)| machine(*id));
            check(known, &format!("штат «{}»", staff.key))?;
        }
        let stocked = |id: GoodId| norms.stocks.iter().any(|stock| stock.good == id);
        let consumer = |by: Consumer| match by {
            Consumer::ThousandPeople => true,
            Consumer::Equipment(id) => machine(id),
        };
        let mut uses = norms.uses.iter();
        let known = uses.all(|norm| stocked(norm.good) && consumer(norm.by));
        check(known, "норма расхода")?;
        check(
            norms.stocks.iter().all(|stock| good(stock.good)),
            "норма запаса",
        )?;
        let leave = norms.leave.iter().map(|(id, _)| *id);
        check(leave.chain(norms.repairers).all(class), "норма увольнения")?;
        rules.validate(scenario.people.assets.len())?;

        let states = scenario.world.iter().map(|world| world.states.len()).sum();
        let accounts = &scenario.people.accounts;
        for army in armies {
            let home = accounts.get(army.home).map(|account| account.kind);
            let known = army.state.index() < states && home == Some(AccountKind::Boundary);
            check(known, "запись об армии")?;
        }
        self.check(organization, &scenario.goods.accounts, accounts)?;
        let count = organization.formations().len();
        check(opening.len() == count, "начальное состояние подразделений")?;
        let known = activity.iter().all(|patch| patch.formation.index() < count);
        check(known, "таблица участия")?;
        let formations = || organization.formations().iter().map(|(_, row)| row);
        only_import(&scenario.goods, formations().map(|row| row.goods))?;
        only_import(&scenario.people, formations().map(|row| row.people))
    }

    /// Проверяет ссылки структуры войск, начальной или прочитанной из сохранения.
    pub(crate) fn check(
        &self,
        organization: &Organization,
        goods: &Table<StockAccountId, Account>,
        people: &Table<PeopleAccountId, Account>,
    ) -> Result<(), String> {
        if !organization.is_whole() {
            return Err("структура войск ссылается на то, чего в ней нет".to_owned());
        }
        let internal = |account: Option<&Account>| {
            account.is_some_and(|account| account.kind == AccountKind::Internal)
        };
        let mut taken = BTreeSet::new();
        for (_, formation) in organization.formations().iter() {
            let known = formation.kind.index() < self.types.len()
                && formation.establishment.index() < self.norms.establishments.len()
                && self.armies.iter().any(|army| army.state == formation.state)
                && internal(goods.get(formation.goods))
                && internal(people.get(formation.people));
            let own = taken.insert((formation.goods.index(), BookKind::Goods))
                && taken.insert((formation.people.index(), BookKind::People));
            if !known || !own {
                let key = &formation.key;
                return Err(format!(
                    "подразделение «{key}» ссылается на то, чего в сценарии нет, или на чужой счёт"
                ));
            }
        }
        Ok(())
    }
}

/// Со счетов подразделений берут только сами войска, а поток может лишь ввозить на них.
fn only_import<A: Asset>(
    setup: &BookSetup<A>,
    accounts: impl Iterator<Item = A::Account>,
) -> Result<(), String> {
    let accounts: BTreeSet<A::Account> = accounts.collect();
    for (_, flow) in setup.flows.iter() {
        let ends = [Some(flow.from), flow.to].into_iter().flatten();
        let mut held = ends.filter(|account| accounts.contains(account));
        if let (Some(account), true) = (held.next(), flow.kind != PostingKind::Import) {
            let (key, holder) = (&flow.key, &setup.accounts[account].key);
            return Err(format!(
                "поток «{key}» меняет счёт подразделения «{holder}»: на него можно только ввозить, \
                 а выдачу и расход считают сами войска"
            ));
        }
    }
    Ok(())
}
