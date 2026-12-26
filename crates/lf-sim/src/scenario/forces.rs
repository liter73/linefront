//! Войска в сценарии: структура, нормы и начальное состояние.

use super::Scenario;
use lf_core::book::{Account, AccountKind};
use lf_core::date::SimDate;
use lf_core::id::{
    EquipmentId, FormationId, GoodId, Id, OrgTypeId, PeopleAccountId, PersonClassId, StateId, Table,
};
use lf_core::num::Share;
use lf_military::org::{OrgType, Organization};
use lf_military::supply::{Consumer, Norms};
use serde::{Deserialize, Serialize};

/// Войска на начало мира. Люди, техника и запасы лежат в начальных остатках книг.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForcesSetup {
    pub types: Table<OrgTypeId, OrgType>,
    pub norms: Norms,
    pub armies: Vec<Army>,
    pub organization: Organization,
    pub opening: Table<FormationId, Opening>,
    pub activity: Vec<Activity>,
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

        let states = scenario.world.iter().map(|world| world.states.len()).sum();
        let accounts = &scenario.people.accounts;
        for army in armies {
            let home = accounts.get(army.home).map(|account| account.kind);
            let known = army.state.index() < states && home == Some(AccountKind::Boundary);
            check(known, "запись об армии")?;
        }
        check(organization.is_whole(), "структура войск")?;
        let count = organization.formations().len();
        for (_, formation) in organization.formations().iter() {
            let internal = |account: Option<&Account>| {
                account.is_some_and(|account| account.kind == AccountKind::Internal)
            };
            let known = formation.kind.index() < types.len()
                && formation.establishment.index() < norms.establishments.len()
                && armies.iter().any(|army| army.state == formation.state)
                && internal(scenario.goods.accounts.get(formation.goods))
                && internal(accounts.get(formation.people));
            check(known, &format!("подразделение «{}»", formation.key))?;
        }
        check(opening.len() == count, "начальное состояние подразделений")?;
        let known = activity.iter().all(|patch| patch.formation.index() < count);
        check(known, "таблица участия")
    }
}
