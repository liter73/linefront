//! Войска словами: дерево подчинения, карточка подразделения и объяснение готовности.

use super::orders::short_text;
use super::{LIST, event_text, signed, whole, write_cause, write_table};
use lf_analytics::AbilityChange;
use lf_analytics::forces::{Fill, Row, Status, UnitView};
use lf_core::condition::{Factor, Focus, Term};
use lf_core::date::SimDate;
use lf_core::id::{FormationId, StateId};
use lf_core::num::{Amount, Qty, format_scaled};
use lf_session::Session;
use lf_sim::Forces;
use lf_sim::scenario::Scenario;
use std::fmt::Write;

fn number(count: i64) -> String {
    format_scaled(i128::from(count), 0)
}

fn percent(share: f64) -> String {
    format!("{} %", whole(share * 100.0))
}

/// Разность долей в процентных пунктах, всегда с десятыми.
fn points(share: f64) -> String {
    let tenths = (share * 1000.0).round() as i64;
    let text = signed(tenths, 1);
    if tenths % 10 == 0 { text + ",0" } else { text }
}

fn filled(fill: Fill) -> String {
    format!("{} из {}", number(fill.have), number(fill.places))
}

/// Условие, от которого зависит способность подразделения.
pub(super) fn factor_name(factor: Factor) -> &'static str {
    match factor {
        Factor::People => "люди",
        Factor::Equipment => "исправная техника",
        Factor::Supply => "снабжение",
        Factor::Training => "подготовка",
        Factor::Cohesion => "организованность",
        Factor::Freshness => "запас сил",
    }
}

fn task_name(focus: Focus) -> &'static str {
    match focus {
        Focus::Study => "учёба",
        Focus::Repair => "ремонт техники",
        Focus::Rest => "отдых",
    }
}

fn state_name(scenario: &Scenario, state: StateId) -> &str {
    let world = scenario.world.as_ref();
    let state = world.and_then(|world| world.states.get(state));
    state.map_or("", |state| &state.name)
}

/// Чем подразделение занято, если оно не действует как обычно.
fn status_name(status: Status) -> Option<&'static str> {
    match status {
        Status::Forming => Some("собирается"),
        Status::Restoring => Some("восстанавливает силы"),
        Status::Disbanding => Some("расформировывается"),
        Status::Disbanded => Some("расформировано"),
        Status::Active => None,
    }
}

/// Дерево подчинения одной или всех стран.
pub fn forces_text(
    scenario: &Scenario,
    forces: &Forces,
    rows: &[Row],
    date: SimDate,
    only: Option<StateId>,
) -> String {
    let formations = forces.organization().formations();
    let mut out = format!(
        "Войска на {date}. Штаб показан вместе со всеми, кем командует, готовность средняя\n"
    );
    let states = scenario.world.iter().flat_map(|world| world.states.iter());
    for (state, country) in states.filter(|(id, _)| only.is_none_or(|only| only == *id)) {
        let rows = rows.iter().filter(|row| formations[row.id].state == state);
        let mut table: Vec<[String; 6]> = rows
            .map(|row| {
                let (unit, branch) = (&formations[row.id], &row.branch);
                let status = status_name(row.status);
                let status = status.map_or_else(String::new, |name| format!(" ({name})"));
                [
                    format!("{}{}{status}", "  ".repeat(row.depth), unit.name),
                    filled(branch.people),
                    filled(branch.machines),
                    percent(branch.ability),
                    factor_name(branch.limit).to_owned(),
                    unit.key.clone(),
                ]
            })
            .collect();
        if table.is_empty() {
            continue;
        }
        let title = [
            country.name.as_str(),
            "люди",
            "исправная техника",
            "готовность",
            "что мешает",
            "ключ",
        ];
        table.insert(0, title.map(str::to_owned));
        let _ = writeln!(out);
        write_table(&mut out, &table, &[0, 4, 5]);
    }
    out
}

/// Карточка подразделения.
pub fn unit_text(scenario: &Scenario, forces: &Forces, view: &UnitView) -> String {
    let formations = forces.organization().formations();
    let unit = &formations[view.id];
    let name = |id: FormationId| formations[id].name.clone();
    let mut out = String::new();
    let state = state_name(scenario, unit.state);
    let _ = writeln!(out, "{} ({}), {state}, {}", unit.name, unit.key, view.date);
    for (title, above) in [("Командует", view.chief), ("Снабжает", view.supplier)]
    {
        if let Some(above) = above {
            let _ = writeln!(out, "{title}: {}", name(above));
        }
    }
    if !view.juniors.is_empty() {
        let juniors: Vec<String> = view.juniors.iter().map(|id| name(*id)).collect();
        let _ = writeln!(out, "Подчинённые: {}", juniors.join(", "));
        let _ = writeln!(
            out,
            "Вместе с ними: людей {}, исправной техники {}, средняя готовность {}",
            filled(view.branch.people),
            filled(view.branch.machines),
            percent(view.branch.ability)
        );
    }
    if let Some(office) = view.office {
        let _ = writeln!(
            out,
            "Штаб: самой старой сводке дней {}, не успел сделать за день {}",
            office.report_age,
            percent(office.overload)
        );
    }
    if let Some(status) = status_name(view.status) {
        let _ = writeln!(out, "Сейчас {status}, поэтому в боях не участвует");
    }
    let _ = writeln!(
        out,
        "Участие в боях {}, главное дело: {}",
        percent(view.activity),
        task_name(view.focus)
    );

    let _ = writeln!(
        out,
        "\nГотовность {}, больше всего мешает: {}",
        percent(view.ability.value),
        factor_name(view.limit)
    );
    let title = ["", "сейчас", "готовность, будь здесь 100 %"].map(str::to_owned);
    let factors = Factor::ALL.map(|factor| {
        let (now, then) = (view.ability[factor], view.relieved[factor as usize]);
        [factor_name(factor).to_owned(), percent(now), percent(then)]
    });
    let table: Vec<_> = [title].into_iter().chain(factors).collect();
    write_table(&mut out, &table, &[0]);
    let recovery = match view.recovery {
        Some((days @ 1.., value)) => format!(
            "В покое и при нынешнем снабжении она поднимется до {}, дней: {days}",
            percent(value)
        ),
        _ => "Покой при нынешнем снабжении её заметно не поднимет".to_owned(),
    };
    let _ = writeln!(out, "{recovery}");

    let _ = writeln!(out, "\nЛюди на местах {}", filled(view.own.people));
    let people = view.people.iter().map(|row| {
        let name = scenario.people.assets[row.class].name.clone();
        let extra = row.have - row.places;
        let note = if extra > 0 {
            format!("сверх штата {}", number(extra))
        } else {
            String::new()
        };
        let fill = Fill {
            have: row.have.min(row.places),
            places: row.places,
        };
        [name, filled(fill), note]
    });
    write_table(&mut out, &people.collect::<Vec<_>>(), &[0, 2]);
    let held: i64 = view.people.iter().map(|row| row.have).sum();
    let _ = writeln!(
        out,
        "За 90 дней пришло людей: {}, сейчас всего {}",
        number(view.renewed),
        number(held)
    );

    if !view.equipment.is_empty() {
        let _ = writeln!(out, "\nИсправная техника {}", filled(view.own.machines));
        let equipment = view.equipment.iter().map(|row| {
            let name = forces.norms().equipment[row.class].name.clone();
            let mut notes = Vec::new();
            if row.broken > 0 {
                notes.push(format!("в ремонте {}", number(row.broken)));
            }
            if row.ready > row.places {
                notes.push(format!("сверх штата {}", number(row.ready - row.places)));
            }
            let fill = Fill {
                have: row.ready.min(row.places),
                places: row.places,
            };
            [name, filled(fill), notes.join(", ")]
        });
        write_table(&mut out, &equipment.collect::<Vec<_>>(), &[0, 2]);
    }
    let _ = writeln!(out, "\nЗапасы");
    let stocks = view.stocks.iter().map(|row| {
        let good = &scenario.goods.assets[row.good];
        let amount = format_scaled(i128::from(row.amount), Qty::DECIMALS);
        let days = row.days.map_or_else(String::new, |days| {
            let days = format_scaled((days * 10.0).floor() as i128, 1);
            format!("при нынешнем расходе хватит на дней: {days}")
        });
        [good.name.clone(), format!("{amount} {}", good.unit), days]
    });
    write_table(&mut out, &stocks.collect::<Vec<_>>(), &[0, 2]);
    out
}

/// Почему изменилась готовность подразделения.
pub fn ability_text(session: &Session, forces: &Forces, found: &AbilityChange) -> String {
    let scenario = &session.scenario;
    let goods = found.short.iter().map(|good| &scenario.goods.assets[*good]);
    let goods: Vec<&str> = goods.map(|info| info.name.as_str()).collect();
    let goods = goods.join(", ");
    let name = &forces.organization().formations()[found.unit].name;
    let mut out = String::new();
    let _ = writeln!(out, "{name}: готовность {}", headline(found, &goods));
    let _ = writeln!(out, "Период: {} — {}", found.from, found.to);

    let _ = writeln!(out, "\nИз чего сложилось, в процентных пунктах:");
    let title = ["вклад", "", "было", "стало", ""].map(str::to_owned);
    let rows = found.parts.iter().map(|(factor, part)| {
        [
            points(*part),
            factor_name(*factor).to_owned(),
            percent(found.before[*factor]),
            percent(found.after[*factor]),
            note(found, *factor, &goods),
        ]
    });
    let table: Vec<_> = [title].into_iter().chain(rows).collect();
    write_table(&mut out, &table, &[1, 4]);

    if !found.causes.is_empty() {
        let _ = writeln!(out, "\nПочему не хватало снабжения:");
        for cause in &found.causes {
            write_cause(&mut out, session, cause, None, 0);
        }
    }
    if !found.orders.is_empty() {
        let _ = writeln!(out, "\nРаспоряжения:");
        // Подробности о каждом покажет команда orders.
        let skipped = found.orders.len().saturating_sub(LIST);
        if skipped > 0 {
            let _ = writeln!(out, "  … раньше было ещё {skipped}");
        }
        for story in &found.orders[skipped..] {
            let _ = writeln!(out, "  {}", short_text(session, story));
        }
    }
    if !found.tasks.is_empty() {
        let _ = writeln!(out, "\nКогда менялось главное дело:");
        for event in &found.tasks {
            let _ = writeln!(out, "  {}", event_text(session, event));
        }
    }
    out
}

/// Как изменилась готовность и что подействовало сильнее всего.
fn headline(found: &AbilityChange, goods: &str) -> String {
    let (before, after) = (found.before.value, found.after.value);
    let change = after - before;
    if (change * 100.0).round() == 0.0 {
        return format!("почти не изменилась, {}", percent(after));
    }
    let up = change > 0.0;
    let verb = if up { "выросла" } else { "упала" };
    let mut text = format!("{verb} с {} до {}", percent(before), percent(after));
    // Главной названа та причина, которая тянула в ту же сторону.
    let mut parts = found.parts.iter();
    if let Some((factor, _)) = parts.find(|(_, part)| (*part > 0.0) == up) {
        let why = match (factor, up) {
            (Factor::People, true) => "благодаря пополнению",
            (Factor::People, false) => "из-за нехватки людей",
            (Factor::Equipment, true) => "благодаря исправной технике",
            (Factor::Equipment, false) => "из-за поломок техники",
            (Factor::Supply, true) => "благодаря снабжению",
            (Factor::Supply, false) => "из-за перебоев в снабжении",
            (Factor::Training, true) => "благодаря учёбе",
            (Factor::Training, false) => "из-за слабой подготовки новичков",
            (Factor::Cohesion, true) => "благодаря тому, что люди сработались",
            (Factor::Cohesion, false) => "из-за новичков, которые ещё не сработались",
            (Factor::Freshness, true) => "благодаря отдыху",
            (Factor::Freshness, false) => "из-за усталости",
        };
        let _ = write!(text, ", больше всего {why}");
        if *factor == Factor::Supply && !goods.is_empty() {
            let _ = write!(text, ": {goods}");
        }
    }
    text
}

/// Что стоит за изменением множителя.
fn note(found: &AbilityChange, factor: Factor, goods: &str) -> String {
    let term = |term: Term| {
        let mut terms = found.terms.iter();
        let value = terms.find(|(other, _)| *other == term);
        points(value.map_or(0.0, |(_, value)| *value))
    };
    match factor {
        Factor::People => {
            let (arrived, left) = (number(found.arrived), number(found.left));
            let sent = match found.sent {
                0 => String::new(),
                sent => format!(", передано другим {}", number(sent)),
            };
            format!("пришло {arrived}, ушло {left}{sent}")
        }
        Factor::Equipment => {
            let [[_, before], [_, after]] = found.machines;
            format!("в ремонте было {}, стало {}", number(before), number(after))
        }
        Factor::Supply if goods.is_empty() => "всего хватало".to_owned(),
        Factor::Supply => format!("не хватало: {goods}"),
        Factor::Training => format!(
            "учёба {}, новички {}",
            term(Term::TrainingStudy),
            term(Term::TrainingPeople)
        ),
        Factor::Cohesion => format!(
            "время вместе {}, новички {}",
            term(Term::CohesionBond),
            term(Term::CohesionPeople)
        ),
        Factor::Freshness => format!(
            "бои {}, отдых {}, участие в среднем {}",
            term(Term::Strain),
            term(Term::Rest),
            percent(found.activity)
        ),
    }
}
