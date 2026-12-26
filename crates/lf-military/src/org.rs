//! Структура войск: какие бывают организации, что им положено по штату и кто кому подчинён.
//!
//! Связь подчинения никогда не меняется: старая закрывается датой, новая открывается. Поэтому
//! структуру можно восстановить на любую дату.

use lf_core::date::SimDate;
use lf_core::id::{
    EquipmentId, EstablishmentId, FormationId, Id, OrgTypeId, PeopleAccountId, PersonClassId,
    StateId, StockAccountId, Table,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Что штаб может приказать. Сценарий перечисляет для каждого вида штаба, что ему разрешено.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderKind {
    /// Пополнить людьми и техникой из резерва.
    Replenish,
    /// Отдать часть людей или техники соседу.
    HandOver,
    /// Вывести на восстановление.
    Restore,
    /// Снабжать раньше остальных.
    Priority,
    /// Переподчинить.
    Reassign,
    /// Сформировать новое подразделение.
    Form,
    Disband,
    /// Временно объединить под одним штабом.
    Group,
}

/// Что умеет штаб.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Headquarters {
    /// Сколько сводок и распоряжений обрабатывает за день.
    pub capacity: u32,
    /// Сколько дней до него идёт сводка.
    pub delay_days: u32,
    pub may: Vec<OrderKind>,
}

/// Вид организации. Уровни задаёт сценарий, поэтому стороны могут быть устроены по-разному.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgType {
    pub key: String,
    pub name: String,
    /// Кому такая организация может быть подчинена.
    pub parents: Vec<OrgTypeId>,
    /// Без штаба организация никем не командует.
    pub headquarters: Option<Headquarters>,
}

/// Штат: сколько чего положено.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Establishment {
    pub key: String,
    pub name: String,
    pub people: Vec<(PersonClassId, i64)>,
    pub equipment: Vec<(EquipmentId, i64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Status {
    Forming,
    Active,
    Restoring,
    Disbanding,
    Disbanded,
}

/// Подразделение. Людей и технику оно держит на своих счетах в книгах, здесь их нет.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formation {
    pub key: String,
    pub name: String,
    pub state: StateId,
    pub kind: OrgTypeId,
    pub establishment: EstablishmentId,
    pub status: Status,
    /// Первый день. Пусто, если подразделение старше мира.
    pub formed: Option<SimDate>,
    /// Первый день, когда его уже нет.
    pub disbanded: Option<SimDate>,
    /// Из кого создано при слиянии или разделении.
    pub origin: Vec<FormationId>,
    pub people: PeopleAccountId,
    pub goods: StockAccountId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    /// Постоянное: чьё это подразделение.
    Administrative,
    /// Кто руководит сейчас.
    Operational,
    /// Кто снабжает, если не постоянный вышестоящий.
    Support,
    /// Группа на срок.
    Temporary,
}

impl CommandKind {
    pub const ALL: [Self; 4] = [
        Self::Administrative,
        Self::Operational,
        Self::Support,
        Self::Temporary,
    ];
    /// Кто командует: первый из этих видов, который есть.
    const COMMAND: &'static [Self] = &[Self::Temporary, Self::Operational, Self::Administrative];
    /// Кто снабжает.
    const SUPPLY: &'static [Self] = &[Self::Support, Self::Administrative];
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Administrative => "административный",
            Self::Operational => "оперативный",
            Self::Support => "обеспечивающий",
            Self::Temporary => "временный",
        })
    }
}

/// Связь подчинения одного подразделения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandLink {
    pub senior: FormationId,
    pub kind: CommandKind,
    pub from: SimDate,
    /// Первый день без связи.
    pub until: Option<SimDate>,
}

impl CommandLink {
    pub fn active_on(&self, date: SimDate) -> bool {
        self.from <= date && self.lasts_after(date)
    }

    /// Связь действует в этот день или начнётся позже.
    fn lasts_after(&self, date: SimDate) -> bool {
        self.until.is_none_or(|until| date < until)
    }
}

/// Почему структуру нельзя изменить. В тексте ключи подразделений.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OrgError {
    #[error("«{junior}» нельзя подчинить «{senior}»: подчинение замкнётся в круг")]
    Cycle { junior: String, senior: String },
    #[error("«{junior}» ({junior_kind}) не может подчиняться «{senior}» ({senior_kind})")]
    WrongSenior {
        junior: String,
        junior_kind: String,
        senior: String,
        senior_kind: String,
    },
    #[error("у «{junior}» уже есть {kind} вышестоящий «{senior}»")]
    TwoSeniors {
        junior: String,
        kind: CommandKind,
        senior: String,
    },
    #[error("«{junior}» и «{senior}» принадлежат разным странам")]
    OtherState { junior: String, senior: String },
    #[error("«{key}» нельзя расформировать, пока ему подчинено «{junior}»")]
    HasJuniors { key: String, junior: String },
    #[error("«{key}» на {date} не существует или расформировывается")]
    Gone { key: String, date: SimDate },
    #[error("срок с {from} до {until} пуст")]
    EmptyPeriod { from: SimDate, until: SimDate },
}

/// Все подразделения и связи, в том числе прошлые.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Organization {
    formations: Table<FormationId, Formation>,
    /// Связи каждого подразделения с вышестоящими, по порядку появления.
    links: Vec<Vec<CommandLink>>,
}

impl Organization {
    pub fn formations(&self) -> &Table<FormationId, Formation> {
        &self.formations
    }

    /// Связи подразделения с вышестоящими, в том числе закончившиеся.
    pub fn links(&self, id: FormationId) -> &[CommandLink] {
        &self.links[id.index()]
    }

    /// Все ссылки внутри структуры ведут на существующие подразделения. У структуры, прочитанной
    /// из файла, это нужно проверить до первого обращения.
    pub fn is_whole(&self) -> bool {
        let known = |id: &FormationId| id.index() < self.formations.len();
        let origins = self.formations.iter().flat_map(|(_, row)| &row.origin);
        let seniors = self.links.iter().flatten().map(|link| &link.senior);
        self.links.len() == self.formations.len() && origins.chain(seniors).all(known)
    }

    pub fn exists(&self, id: FormationId, date: SimDate) -> bool {
        let formation = &self.formations[id];
        formation.formed.is_none_or(|first| first <= date)
            && formation.disbanded.is_none_or(|end| date < end)
    }

    /// Кто создан из этого подразделения.
    pub fn successors(&self, id: FormationId) -> Vec<FormationId> {
        let rows = self.formations.iter();
        rows.filter(|(_, formation)| formation.origin.contains(&id))
            .map(|(successor, _)| successor)
            .collect()
    }

    /// Кто кому подчинён в день `date`.
    pub fn structure(&self, date: SimDate) -> Structure {
        let count = self.formations.len();
        let mut structure = Structure {
            present: Vec::with_capacity(count),
            chief: Vec::with_capacity(count),
            supplier: Vec::with_capacity(count),
            juniors: vec![Vec::new(); count],
            supplied: vec![Vec::new(); count],
        };
        for (id, _) in self.formations.iter() {
            let chief = self.senior(id, CommandKind::COMMAND, date);
            if let Some(chief) = chief {
                structure.juniors[chief.index()].push(id);
            }
            structure.present.push(self.exists(id, date));
            structure.chief.push(chief);
            let supplier = self.senior(id, CommandKind::SUPPLY, date);
            if let Some(supplier) = supplier {
                structure.supplied[supplier.index()].push(id);
            }
            structure.supplier.push(supplier);
        }
        structure
    }

    /// Вносит подразделение и подчиняет его с дня `date`.
    pub fn create(
        &mut self,
        types: &Table<OrgTypeId, OrgType>,
        formation: Formation,
        seniors: &[(CommandKind, FormationId)],
        date: SimDate,
    ) -> Result<FormationId, OrgError> {
        for (index, (kind, senior)) in seniors.iter().enumerate() {
            self.check_pair(types, &formation, *kind, *senior, date)?;
            let earlier = seniors[..index].iter().find(|(other, _)| other == kind);
            if let Some((_, first)) = earlier {
                return Err(OrgError::TwoSeniors {
                    junior: formation.key,
                    kind: *kind,
                    senior: self.key(*first),
                });
            }
        }
        // У нового подразделения ещё нет подчинённых, замкнуть круг ему нечем.
        let link = |(kind, senior): &(CommandKind, FormationId)| CommandLink {
            senior: *senior,
            kind: *kind,
            from: date,
            until: None,
        };
        self.links.push(seniors.iter().map(link).collect());
        Ok(self.formations.push(formation))
    }

    /// Меняет вышестоящего одного вида с дня `date`. Без нового вышестоящего связь просто
    /// заканчивается.
    pub fn reassign(
        &mut self,
        types: &Table<OrgTypeId, OrgType>,
        junior: FormationId,
        kind: CommandKind,
        senior: Option<FormationId>,
        date: SimDate,
    ) -> Result<(), OrgError> {
        self.check_alive(junior, date)?;
        let mut links = self.links[junior.index()].clone();
        close(&mut links, date, |link| link.kind == kind);
        if let Some(senior) = senior {
            self.check_pair(types, &self.formations[junior], kind, senior, date)?;
            self.check_free(junior, &links, kind, date, None)?;
            links.push(CommandLink {
                senior,
                kind,
                from: date,
                until: None,
            });
        }
        self.replace(vec![(junior, links)], date)
    }

    /// Временно подчиняет подразделения одному штабу: с дня `from` и до дня `until`, в который они
    /// уже свободны.
    pub fn group(
        &mut self,
        types: &Table<OrgTypeId, OrgType>,
        senior: FormationId,
        members: &[FormationId],
        from: SimDate,
        until: SimDate,
    ) -> Result<(), OrgError> {
        if until <= from {
            return Err(OrgError::EmptyPeriod { from, until });
        }
        let kind = CommandKind::Temporary;
        let mut changed: Vec<(FormationId, Vec<CommandLink>)> = Vec::with_capacity(members.len());
        for member in members.iter().copied().collect::<BTreeSet<_>>() {
            self.check_alive(member, from)?;
            self.check_pair(types, &self.formations[member], kind, senior, from)?;
            let mut links = self.links[member.index()].clone();
            self.check_free(member, &links, kind, from, Some(until))?;
            links.push(CommandLink {
                senior,
                kind,
                from,
                until: Some(until),
            });
            changed.push((member, links));
        }
        self.replace(changed, from)
    }

    /// Начинает расформирование: подразделение ещё сдаёт людей и технику, но подчинить ему или
    /// переподчинить его уже нельзя.
    pub fn begin_disband(&mut self, id: FormationId, date: SimDate) -> Result<(), OrgError> {
        self.check_alive(id, date)?;
        self.check_no_juniors(id, date)?;
        self.formations[id].status = Status::Disbanding;
        Ok(())
    }

    /// Заканчивает расформирование. Запись и связи остаются в истории.
    pub fn finish_disband(&mut self, id: FormationId, date: SimDate) -> Result<(), OrgError> {
        if !self.exists(id, date) {
            return Err(self.gone(id, date));
        }
        self.check_no_juniors(id, date)?;
        close(&mut self.links[id.index()], date, |_| true);
        let formation = &mut self.formations[id];
        formation.status = Status::Disbanded;
        formation.disbanded = Some(date);
        Ok(())
    }

    pub fn set_status(&mut self, id: FormationId, status: Status) {
        self.formations[id].status = status;
    }

    fn senior(&self, id: FormationId, kinds: &[CommandKind], date: SimDate) -> Option<FormationId> {
        let links = &self.links[id.index()];
        let find = |kind| {
            let mut links = links.iter();
            links.find(|link| link.kind == kind && link.active_on(date))
        };
        kinds
            .iter()
            .find_map(|kind| find(*kind))
            .map(|link| link.senior)
    }

    fn check_alive(&self, id: FormationId, date: SimDate) -> Result<(), OrgError> {
        let status = self.formations[id].status;
        if self.exists(id, date) && !matches!(status, Status::Disbanding | Status::Disbanded) {
            Ok(())
        } else {
            Err(self.gone(id, date))
        }
    }

    fn check_pair(
        &self,
        types: &Table<OrgTypeId, OrgType>,
        junior: &Formation,
        kind: CommandKind,
        senior: FormationId,
        date: SimDate,
    ) -> Result<(), OrgError> {
        self.check_alive(senior, date)?;
        let above = &self.formations[senior];
        if above.state != junior.state {
            return Err(OrgError::OtherState {
                junior: junior.key.clone(),
                senior: above.key.clone(),
            });
        }
        let (below_type, above_type) = (&types[junior.kind], &types[above.kind]);
        let commands =
            above_type.headquarters.is_some() && below_type.parents.contains(&above.kind);
        // Снабжать может и тот, кто не командует.
        if commands || kind == CommandKind::Support {
            return Ok(());
        }
        Err(OrgError::WrongSenior {
            junior: junior.key.clone(),
            junior_kind: below_type.name.clone(),
            senior: above.key.clone(),
            senior_kind: above_type.name.clone(),
        })
    }

    /// Проверяет, что за срок с `from` до `until` у подразделения нет другой связи этого вида.
    fn check_free(
        &self,
        junior: FormationId,
        links: &[CommandLink],
        kind: CommandKind,
        from: SimDate,
        until: Option<SimDate>,
    ) -> Result<(), OrgError> {
        let overlaps = |link: &&CommandLink| {
            link.kind == kind
                && link.lasts_after(from)
                && until.is_none_or(|until| link.from < until)
        };
        match links.iter().find(overlaps) {
            Some(link) => Err(OrgError::TwoSeniors {
                junior: self.key(junior),
                kind,
                senior: self.key(link.senior),
            }),
            None => Ok(()),
        }
    }

    fn check_no_juniors(&self, id: FormationId, date: SimDate) -> Result<(), OrgError> {
        let depends = |links: &Vec<CommandLink>| {
            let mut links = links.iter();
            links.any(|link| link.senior == id && link.lasts_after(date))
        };
        match self.links.iter().position(depends) {
            Some(junior) => Err(OrgError::HasJuniors {
                key: self.key(id),
                junior: self.key(FormationId::from_index(junior)),
            }),
            None => Ok(()),
        }
    }

    /// Заменяет связи нескольких подразделений или не меняет ничего, если вышел бы круг.
    fn replace(
        &mut self,
        changed: Vec<(FormationId, Vec<CommandLink>)>,
        date: SimDate,
    ) -> Result<(), OrgError> {
        let ids: Vec<FormationId> = changed.iter().map(|(id, _)| *id).collect();
        let mut swap = changed;
        for (id, links) in &mut swap {
            std::mem::swap(&mut self.links[id.index()], links);
        }
        let verdict = self.check_circles(&ids, date);
        if verdict.is_err() {
            for (id, links) in &mut swap {
                std::mem::swap(&mut self.links[id.index()], links);
            }
        }
        verdict
    }

    /// Идёт от изменённых подразделений вверх, по командованию и по снабжению. Круг может появиться
    /// и позже, когда закончится или начнётся другая связь, поэтому проверяются и эти дни.
    fn check_circles(&self, changed: &[FormationId], date: SimDate) -> Result<(), OrgError> {
        let links = self.links.iter().flatten();
        let mut dates: BTreeSet<SimDate> = links
            .flat_map(|link| [Some(link.from), link.until])
            .flatten()
            .filter(|day| *day > date)
            .collect();
        dates.insert(date);
        for date in dates {
            for kinds in [CommandKind::COMMAND, CommandKind::SUPPLY] {
                for id in changed {
                    let Some(first) = self.senior(*id, kinds, date) else {
                        continue;
                    };
                    // Круг может пройти и в стороне, через другое изменённое подразделение,
                    // поэтому шагов вверх не больше, чем всех подразделений.
                    let up = |senior: &FormationId| self.senior(*senior, kinds, date);
                    let path = std::iter::successors(Some(first), up);
                    if path.take(self.formations.len()).count() == self.formations.len() {
                        return Err(OrgError::Cycle {
                            junior: self.key(*id),
                            senior: self.key(first),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn key(&self, id: FormationId) -> String {
        self.formations[id].key.clone()
    }

    fn gone(&self, id: FormationId, date: SimDate) -> OrgError {
        let key = self.key(id);
        OrgError::Gone { key, date }
    }
}

/// Закрывает действующие и будущие связи днём `date`. Связь, которая не успела подействовать,
/// исчезает.
fn close(links: &mut Vec<CommandLink>, date: SimDate, which: impl Fn(&CommandLink) -> bool) {
    links.retain(|link| !which(link) || link.from < date);
    for link in links.iter_mut().filter(|link| which(link)) {
        if link.lasts_after(date) {
            link.until = Some(date);
        }
    }
}

/// Подчинение в один день.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Structure {
    present: Vec<bool>,
    chief: Vec<Option<FormationId>>,
    supplier: Vec<Option<FormationId>>,
    juniors: Vec<Vec<FormationId>>,
    supplied: Vec<Vec<FormationId>>,
}

impl Structure {
    /// Кто командует: временный вышестоящий, если он есть, иначе оперативный, иначе постоянный.
    pub fn chief(&self, id: FormationId) -> Option<FormationId> {
        self.chief[id.index()]
    }

    /// Кто снабжает: обеспечивающий вышестоящий, если он есть, иначе постоянный.
    pub fn supplier(&self, id: FormationId) -> Option<FormationId> {
        self.supplier[id.index()]
    }

    /// Кем командует.
    pub fn juniors(&self, id: FormationId) -> &[FormationId] {
        &self.juniors[id.index()]
    }

    /// Кого снабжает.
    pub fn supplied(&self, id: FormationId) -> &[FormationId] {
        &self.supplied[id.index()]
    }

    /// Все подразделения сверху вниз по командованию: глубина и номер.
    pub fn tree(&self) -> Vec<(usize, FormationId)> {
        self.walk(&self.chief, &self.juniors)
    }

    /// Все подразделения по снабжению: снабжающий всегда раньше тех, кого снабжает.
    pub fn supply_chain(&self) -> Vec<FormationId> {
        let chain = self.walk(&self.supplier, &self.supplied).into_iter();
        chain.map(|(_, id)| id).collect()
    }

    fn walk(
        &self,
        above: &[Option<FormationId>],
        below: &[Vec<FormationId>],
    ) -> Vec<(usize, FormationId)> {
        let top = |index: &usize| self.present[*index] && above[*index].is_none();
        let roots = (0..above.len()).filter(top).map(FormationId::from_index);
        let mut stack: Vec<_> = roots.map(|id| (0, id)).collect();
        stack.reverse();
        let mut walk = Vec::new();
        while let Some((depth, id)) = stack.pop() {
            walk.push((depth, id));
            let next = below[id.index()].iter().rev();
            stack.extend(next.map(|junior| (depth + 1, *junior)));
        }
        walk
    }
}
