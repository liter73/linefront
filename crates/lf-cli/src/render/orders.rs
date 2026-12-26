//! Распоряжения словами: кто, кому и что приказал, что штаб знал и чем всё кончилось.

use super::{LIST, holding_text, whole};
use lf_analytics::forces::ForcesError;
use lf_analytics::orders::{Story, basis};
use lf_core::condition::{Factor, Focus};
use lf_core::date::SimDate;
use lf_core::directive::{CommandKind, Item, Order, OrderKind, Outcome, Refusal, Verdict};
use lf_core::id::FormationId;
use lf_core::journal::{Event, EventKind, HoldingRef, Subject};
use lf_core::num::{Share, format_scaled};
use lf_session::Session;
use std::fmt::Write;

pub(super) fn unit_name(session: &Session, id: FormationId) -> &str {
    let forces = session.sim.forces();
    let unit = forces.and_then(|forces| forces.organization().formations().get(id));
    unit.map_or("", |unit| &unit.name)
}

fn quoted(session: &Session, id: FormationId) -> String {
    format!("«{}»", unit_name(session, id))
}

fn list(parts: impl Iterator<Item = (String, i64)>) -> String {
    let part = |(name, count)| format!("{name} {}", format_scaled(i128::from(count), 0));
    parts.map(part).collect::<Vec<_>>().join(", ")
}

fn items_text(session: &Session, items: &[(Item, i64)]) -> String {
    let name = |item: Item| match item {
        Item::People(class) => session.scenario.people.assets[class].name.clone(),
        Item::Equipment(class) => {
            let forces = session.sim.forces();
            let class = forces.and_then(|forces| forces.norms().equipment.get(class));
            class.map_or_else(String::new, |class| class.name.clone())
        }
    };
    list(items.iter().map(|(item, count)| (name(*item), *count)))
}

/// Что лежит в грузе: люди и машины, исправные и нет, и запасы.
fn cargo_text(session: &Session, items: &[(HoldingRef, i64)]) -> String {
    let part = |(holding, amount): &(HoldingRef, i64)| {
        let text = holding_text(session, *holding);
        let count = format_scaled(i128::from(*amount), text.decimals);
        format!("{} {count}", text.asset)
    };
    items.iter().map(part).collect::<Vec<_>>().join(", ")
}

fn order_text(session: &Session, order: &Order) -> String {
    let name = |id: FormationId| quoted(session, id);
    match order {
        Order::Replenish { items } => {
            format!("принять пополнение: {}", items_text(session, items))
        }
        Order::HandOver { to, items } => {
            let items = items_text(session, items);
            format!("передать подразделению {}: {items}", name(*to))
        }
        Order::Restore => "восстановить силы".to_owned(),
        Order::Priority => "получать снабжение раньше остальных".to_owned(),
        Order::Reassign { kind, senior } => {
            let kind = match kind {
                CommandKind::Administrative => "постоянно",
                CommandKind::Operational => "оперативно",
                CommandKind::Support => "по снабжению",
                CommandKind::Temporary => "временно",
            };
            format!("{kind} подчиняться штабу {}", name(*senior))
        }
        Order::Form { formation } => format!("собрать подразделение {}", name(*formation)),
        Order::Disband { into } => {
            let into = name(*into);
            format!("расформироваться и передать всё подразделению {into}")
        }
        Order::Group { members, until } => {
            let members: Vec<String> = members.iter().map(|id| name(*id)).collect();
            format!("до {until} командовать группой: {}", members.join(", "))
        }
    }
}

fn refusal_text(refusal: Refusal, kind: Option<OrderKind>) -> &'static str {
    match (refusal, kind) {
        (Refusal::NotMyHeadquarters, _) => "этот штаб им больше не командует",
        (Refusal::NothingInReserve, _) => "отдавать нечего, резерв пуст",
        (Refusal::TooWeakMyself, _) => "самому не хватает",
        (Refusal::NotNeeded, Some(OrderKind::Replenish)) => "свободных мест уже нет",
        (Refusal::NotNeeded, Some(OrderKind::Restore)) => "силы уже восстановлены",
        (Refusal::NotNeeded, Some(OrderKind::Priority)) => "запасов уже хватает",
        (Refusal::NotNeeded, _) => "это уже не нужно",
        (Refusal::Disbanded, _) => "кого-то из участников уже нет",
        (Refusal::NotAllowed, _) => "подчинение этого не позволяет",
    }
}

/// Что штаб узнал из сводки. `value` в миллионных долях.
pub(super) fn known_text(
    session: &Session,
    about: FormationId,
    day: SimDate,
    factor: Factor,
    value: i64,
) -> String {
    let value = share(value as f64 / Share::SCALE as f64);
    let (about, name) = (quoted(session, about), known_name(factor));
    format!("по сводке за {day}: {about}, {name} {value}")
}

fn known_name(factor: Factor) -> &'static str {
    match factor {
        Factor::People => "занято мест",
        Factor::Equipment => "техники от положенного",
        Factor::Supply => "обеспеченность",
        Factor::Training => "подготовка",
        Factor::Cohesion => "организованность",
        Factor::Freshness => "запас сил",
    }
}

fn share(value: f64) -> String {
    format!("{} %", whole(value * 100.0))
}

fn verdict_text(verdict: Verdict, kind: Option<OrderKind>) -> String {
    match verdict {
        Verdict::Accepted => "принято".to_owned(),
        Verdict::InPart => "принято, но исполнить можно только часть".to_owned(),
        Verdict::Refused(refusal) => format!("отказ, {}", refusal_text(refusal, kind)),
    }
}

fn outcome_text(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Done => "исполнено",
        Outcome::InPart => "исполнено частично",
        Outcome::Cancelled => "прервано",
    }
}

pub(super) fn formation_event_text(session: &Session, event: &Event, id: FormationId) -> String {
    let (date, name) = (event.date, quoted(session, id));
    match &event.kind {
        EventKind::FocusChanged { to } => {
            let task = match to {
                Focus::Study => "учёбой",
                Focus::Repair => "ремонтом техники",
                Focus::Rest => "отдыхом",
            };
            format!("{date}: {name} занимается прежде всего {task}")
        }
        EventKind::DirectiveIssued {
            recipient, order, ..
        } => {
            let (recipient, order) = (quoted(session, *recipient), order_text(session, order));
            format!("{date}: распоряжение штаба {name} подразделению {recipient}: {order}")
        }
        EventKind::DirectiveAssessed { verdict, .. } => {
            format!("{date}: ответ {name}: {}", verdict_text(*verdict, None))
        }
        EventKind::DirectiveFinished { outcome, .. } => {
            format!("{date}: распоряжение для {name} {}", outcome_text(*outcome))
        }
        EventKind::CargoSent { to, items, .. } => {
            let (to, items) = (quoted(session, *to), cargo_text(session, items));
            format!("{date}: из {name} в {to} уехало: {items}")
        }
        EventKind::CargoArrived { from, items, .. } => {
            let (from, items) = (quoted(session, *from), cargo_text(session, items));
            format!("{date}: в {name} из {from} приехало: {items}")
        }
        EventKind::CargoTurned { to, items, .. } => {
            let (to, items) = (quoted(session, *to), cargo_text(session, items));
            format!("{date}: {name} не принимает, дальше в {to} едет: {items}")
        }
        _ => format!("{date}: событие подразделения {name}"),
    }
}

/// Чем дело кончилось или на чём стоит.
fn standing(story: &Story) -> &'static str {
    match (story.verdict(), story.outcome()) {
        (_, Some((_, outcome))) => outcome_text(outcome),
        (Some((_, Verdict::Refused(_))), None) => "отказано",
        (Some(_), None) => "исполняется",
        (None, None) => "в пути",
    }
}

/// Одна строка о распоряжении для карточек и объяснений.
pub(super) fn short_text(session: &Session, story: &Story) -> String {
    format!(
        "{}: {} приказывает {}: {}, {}",
        story.date,
        quoted(session, story.issuer),
        quoted(session, story.recipient),
        order_text(session, &story.order),
        standing(story)
    )
}

/// Распоряжения по порядку. Если `all` не просили, показаны только последние.
pub fn orders_text(session: &Session, stories: &[Story], all: bool) -> Result<String, ForcesError> {
    if session.scenario.command.is_none() {
        let why = "сценарий не описывает их работу или мир создан раньше, чем они появились";
        return Ok(format!("В этом мире штабы не приказывают: {why}\n"));
    }
    if stories.is_empty() {
        return Ok("Распоряжений за это время не было\n".to_owned());
    }
    let states = [
        "исполнено",
        "исполнено частично",
        "прервано",
        "отказано",
        "исполняется",
        "в пути",
    ];
    let counts = states.iter().filter_map(|state| {
        let count = stories.iter().filter(|story| standing(story) == *state);
        let count = count.count();
        (count > 0).then(|| format!("{state} {count}"))
    });
    let counts = counts.collect::<Vec<_>>().join(", ");
    let mut out = format!("Распоряжений: {}, из них {counts}\n", stories.len());
    let shown = if all {
        stories
    } else {
        &stories[stories.len().saturating_sub(LIST)..]
    };
    if shown.len() < stories.len() {
        let _ = writeln!(
            out,
            "Показаны последние {}. Чтобы увидеть остальные, укажите --since с нужной датой",
            shown.len()
        );
    }
    for story in shown {
        write_story(&mut out, session, story)?;
    }
    Ok(out)
}

fn write_story(out: &mut String, session: &Session, story: &Story) -> Result<(), ForcesError> {
    let (issuer, recipient) = (story.issuer, story.recipient);
    let who = if issuer == recipient {
        format!("{} себе", unit_name(session, issuer))
    } else {
        let names = [issuer, recipient].map(|id| unit_name(session, id));
        names.join(" → ")
    };
    let _ = writeln!(out, "\n{}  {who}", story.date);
    let _ = writeln!(out, "    {}", order_text(session, &story.order));
    let forces = session.sim.forces().ok_or(ForcesError::NoForces)?;
    let why = match basis(&session.file, forces, story)? {
        Some(basis) => {
            let about = if basis.about == recipient {
                String::new()
            } else {
                format!(" у {}", quoted(session, basis.about))
            };
            format!(
                "{} {}{about} по сводке за {}, на самом деле накануне было {}",
                known_name(basis.factor),
                share(basis.known),
                basis.day,
                share(basis.real)
            )
        }
        None => "так задано сценарием".to_owned(),
    };
    let _ = writeln!(out, "    Почему: {why}");
    for (index, event) in story.steps.iter().enumerate() {
        let step = step_text(session, story, event);
        // Записи одного дня стоят одной строкой.
        let same = index > 0 && story.steps[index - 1].date == event.date;
        let _ = if same {
            write!(out, "; {step}")
        } else {
            let end = if index > 0 { "\n" } else { "" };
            write!(out, "{end}    {}: {step}", event.date)
        };
    }
    if !story.steps.is_empty() {
        let _ = writeln!(out);
    }
    if story.outcome().is_none() && story.ended().is_none() {
        let _ = writeln!(out, "    Сейчас {}", standing(story));
    }
    Ok(())
}

/// Шаг распоряжения. Кто отправитель и кто получатель, понятно из самого распоряжения, поэтому имя
/// появляется, только если груз поехал к кому-то другому.
fn step_text(session: &Session, story: &Story, event: &Event) -> String {
    let receiver = match story.order {
        Order::HandOver { to: id, .. } | Order::Disband { into: id } => id,
        _ => story.recipient,
    };
    match &event.kind {
        EventKind::DirectiveAssessed { verdict, .. } => {
            verdict_text(*verdict, Some(story.order.kind()))
        }
        EventKind::DirectiveFinished { outcome, .. } => outcome_text(*outcome).to_owned(),
        EventKind::CargoSent { items, .. } => format!("уехало: {}", cargo_text(session, items)),
        EventKind::CargoArrived { items, .. } => {
            let place = match event.subject {
                Subject::Formation(id) if id != receiver => format!(" в {}", quoted(session, id)),
                _ => String::new(),
            };
            format!("приехало{place}: {}", cargo_text(session, items))
        }
        EventKind::CargoTurned { to, items, .. } => {
            let (to, items) = (quoted(session, *to), cargo_text(session, items));
            format!("лишнее едет в {to}: {items}")
        }
        _ => String::new(),
    }
}
