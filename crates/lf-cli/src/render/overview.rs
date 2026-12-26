//! Мир одним взглядом: дата, источники, остатки, нехватка, войска и карта.

use super::{LIST, episode_text, input_text};
use lf_analytics::forces::{self, ForcesError};
use lf_core::book::{AccountKind, Asset};
use lf_core::history::{Hash, combined_hash};
use lf_core::id::Id;
use lf_core::journal::EpisodeKind;
use lf_core::num::{Amount, format_scaled};
use lf_session::Session;
use lf_sim::scenario::{BookSetup, Confidence};
use std::collections::BTreeSet;
use std::fmt::Write;

pub fn overview_text(session: &Session) -> Result<String, ForcesError> {
    let Session { scenario, sim, .. } = session;
    let mut out = format!(
        "{} ({}), seed {}\n",
        scenario.name,
        scenario.key,
        sim.seed()
    );
    let days = sim.date().days() - scenario.start.days();
    let _ = writeln!(out, "Дата мира: {}, прошло дней: {days}", sim.date());
    let _ = writeln!(out, "Хеш мира: {}", hex(&combined_hash(&sim.hashes())));

    let rows = |level| -> u32 {
        let same = scenario.provenance.iter().filter(|p| p.confidence == level);
        same.map(|p| p.rows).sum()
    };
    let _ = writeln!(
        out,
        "\nИсточники данных:\n  строк подтверждено: {}, оценено: {}, предположено: {}",
        rows(Confidence::Confirmed),
        rows(Confidence::Estimated),
        rows(Confidence::Assumption)
    );

    // Счета подразделений показывает команда forces, здесь они заслонили бы остальные.
    let units = sim.forces().into_iter();
    let units = units.flat_map(|forces| forces.organization().formations().iter());
    let (stores, ranks): (BTreeSet<u32>, BTreeSet<u32>) = units
        .map(|(_, unit)| (unit.goods.index() as u32, unit.people.index() as u32))
        .unzip();
    let held = match sim.forces() {
        Some(_) => "Остатки, не считая войск",
        None => "Остатки",
    };
    for (title, kind) in [
        (held, AccountKind::Internal),
        ("Внешние счета, итог обмена с миром", AccountKind::Boundary),
    ] {
        let mut lines = balances(&scenario.goods, session, kind, &stores);
        lines.extend(balances(&scenario.money, session, kind, &BTreeSet::new()));
        lines.extend(balances(&scenario.people, session, kind, &ranks));
        list(&mut out, title, &lines);
    }

    let deficits = sim.open_episodes();
    let deficits = deficits.filter(|episode| episode.kind == EpisodeKind::AccountDeficit);
    let deficits = deficits.map(|episode| format!("• {}", episode_text(scenario, episode)));
    list(&mut out, "Нехватка сейчас", &deficits.collect::<Vec<_>>());

    if !sim.inputs().is_empty() {
        let inputs = sim.inputs().iter();
        let inputs = inputs.map(|input| format!("• {}", input_text(scenario, input)));
        list(&mut out, "Действия игрока", &inputs.collect::<Vec<_>>());
    }
    let _ = writeln!(out);
    out.push_str(&forces_line(session)?);
    let _ = match &scenario.world {
        Some(world) => writeln!(
            out,
            "Карта: {} × {} км, стран: {}, объектов: {}. Где проходит линия фронта, покажет \
             команда front",
            world.theatre.width(),
            world.theatre.height(),
            world.states.len(),
            world.sites.len()
        ),
        None => writeln!(out, "В этом мире только счета и потоки, карты в нём нет"),
    };
    let _ = writeln!(out, "Предприятий ещё нет, они появятся на следующих этапах");
    Ok(out)
}

/// Войска каждой страны одной строкой.
fn forces_line(session: &Session) -> Result<String, ForcesError> {
    let Session {
        file,
        scenario,
        sim,
    } = session;
    let Some(forces) = sim.forces() else {
        return Ok("Войск в этом мире нет\n".to_owned());
    };
    let formations = forces.organization().formations();
    let rows = forces::tree(file, forces, sim.date())?;
    let mut out = String::new();
    let states = scenario.world.iter().flat_map(|world| world.states.iter());
    for (state, country) in states {
        let own = rows.iter().filter(|row| formations[row.id].state == state);
        let count = own.clone().count();
        if count == 0 {
            continue;
        }
        // Страна может держать войска без общего штаба, поэтому складываются все верхние.
        let mut tops = [0; 4];
        for top in own.filter(|row| row.depth == 0) {
            let (people, machines) = (top.branch.people, top.branch.machines);
            let fills = [people.have, people.places, machines.have, machines.places];
            tops.iter_mut()
                .zip(fills)
                .for_each(|(sum, more)| *sum += more);
        }
        let [people, staff, machines, table] = tops.map(|n| format_scaled(i128::from(n), 0));
        let _ = writeln!(
            out,
            "{}: подразделений {count}, людей {people} из {staff}, исправной техники {machines} \
             из {table}",
            country.name
        );
    }
    let _ = writeln!(out, "Кто насколько готов, покажет команда forces");
    Ok(out)
}

fn hex(hash: &Hash) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Остатки счетов одного рода, кроме перечисленных.
fn balances<A: Asset>(
    setup: &BookSetup<A>,
    session: &Session,
    kind: AccountKind,
    except: &BTreeSet<u32>,
) -> Vec<String> {
    let mut held: BTreeSet<(A::Account, A)> = setup
        .opening
        .iter()
        .map(|(account, asset, _)| (*account, *asset))
        .collect();
    for (_, flow) in setup.flows.iter() {
        held.insert((flow.from, flow.asset));
        held.extend(flow.to.map(|to| (to, flow.asset)));
    }
    held.retain(|(account, _)| {
        setup.accounts[*account].kind == kind && !except.contains(&(account.index() as u32))
    });
    let line = |(account, asset): (A::Account, A)| {
        let info = &setup.assets[asset];
        let raw = session
            .sim
            .balance(A::BOOK, account.index() as u32, asset.index() as u32);
        // Внешний счёт отдаёт миру своё, поэтому минус на нём означает поступление в мир.
        let (note, shown) = match (kind, raw) {
            (AccountKind::Internal, _) => ("", i128::from(raw)),
            (AccountKind::Boundary, ..=0) => ("поступило в мир ", -i128::from(raw)),
            (AccountKind::Boundary, _) => ("ушло из мира ", i128::from(raw)),
        };
        format!(
            "{}, {}: {note}{} {}",
            setup.accounts[account].name,
            info.name,
            format_scaled(shown, A::Amount::DECIMALS),
            info.unit
        )
    };
    held.into_iter().map(line).collect()
}

fn list(out: &mut String, title: &str, lines: &[String]) {
    let _ = writeln!(out, "\n{title}:");
    if lines.is_empty() {
        let _ = writeln!(out, "  нет");
    }
    for line in lines.iter().take(LIST) {
        let _ = writeln!(out, "  {line}");
    }
    if lines.len() > LIST {
        let _ = writeln!(out, "  … и ещё {}", lines.len() - LIST);
    }
}
