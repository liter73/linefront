//! Текст для человека.

use lf_analytics::{CauseNode, Explanation, Node};
use lf_core::book::{Asset, BookKind};
use lf_core::id::Id;
use lf_core::journal::{Episode, EpisodeKind, Event, EventKind, FlowRef, HoldingRef, Subject};
use lf_core::num::{Amount, format_scaled};
use lf_sim::flow::Per;
use lf_sim::scenario::{BookSetup, Scenario};
use lf_sim::{InputAction, PlayerInput};
use std::fmt::Write;

struct HoldingText {
    account: String,
    asset: String,
    unit: String,
    decimals: u32,
}

struct FlowText {
    name: String,
    unit: String,
    decimals: u32,
    per: &'static str,
}

fn holding_text(scenario: &Scenario, holding: HoldingRef) -> HoldingText {
    fn read<A: Asset>(setup: &BookSetup<A>, holding: HoldingRef) -> HoldingText {
        let account = A::Account::from_index(holding.account as usize);
        let asset = &setup.assets[A::from_index(holding.asset as usize)];
        HoldingText {
            account: setup.accounts[account].name.clone(),
            asset: asset.name.clone(),
            unit: asset.unit.clone(),
            decimals: A::Amount::DECIMALS,
        }
    }
    match holding.book {
        BookKind::Goods => read(&scenario.goods, holding),
        BookKind::Money => read(&scenario.money, holding),
        BookKind::People => read(&scenario.people, holding),
    }
}

fn flow_text(scenario: &Scenario, flow: FlowRef) -> FlowText {
    fn read<A: Asset>(setup: &BookSetup<A>, flow: FlowRef) -> FlowText {
        let def = &setup.flows[flow.flow];
        FlowText {
            name: def.name.clone(),
            unit: setup.assets[def.asset].unit.clone(),
            decimals: A::Amount::DECIMALS,
            per: match def.per {
                Per::Day => "в день",
                Per::Week => "в неделю",
                Per::Month => "в месяц",
                Per::ThousandPeople(_) => "в день на тысячу человек",
            },
        }
    }
    match flow.book {
        BookKind::Goods => read(&scenario.goods, flow),
        BookKind::Money => read(&scenario.money, flow),
        BookKind::People => read(&scenario.people, flow),
    }
}

fn signed(raw: i64, decimals: u32) -> String {
    let text = format_scaled(i128::from(raw), decimals);
    if raw > 0 { format!("+{text}") } else { text }
}

pub fn explanation(scenario: &Scenario, inputs: &[PlayerInput], found: &Explanation) -> String {
    let what = holding_text(scenario, found.holding);
    let number = |raw: i64| format_scaled(i128::from(raw), what.decimals);
    let change = found.closing - found.opening;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}, {}: {} → {} {} ({})",
        what.asset,
        what.account,
        number(found.opening),
        number(found.closing),
        what.unit,
        if change == 0 {
            "без изменений".to_owned()
        } else {
            signed(change, what.decimals)
        }
    );
    let _ = writeln!(out, "Период: {} — {}", found.from, found.to);
    if !found.parts.is_empty() {
        let _ = writeln!(out, "\nИз чего сложилось:");
        let changes: Vec<String> = found
            .parts
            .iter()
            .map(|part| signed(part.change, what.decimals))
            .collect();
        let width = changes.iter().map(|c| c.chars().count()).max().unwrap_or(0);
        for (part, change) in found.parts.iter().zip(changes) {
            let name = flow_text(scenario, part.flow).name;
            let done = i128::from(part.change.unsigned_abs());
            let planned = i128::from(part.planned);
            let note = if done < planned {
                let percent = done * 100 / planned;
                format!(" (выполнено {percent} % плана)")
            } else {
                String::new()
            };
            let _ = writeln!(out, "  {change:>width$}  {name}{note}");
        }
    }
    if found.causes.is_empty() {
        let _ = writeln!(out, "\nНехватки и перемен в потоках за период не было.");
    } else {
        let _ = writeln!(out, "\nПочему:");
        for cause in &found.causes {
            write_cause(&mut out, scenario, inputs, cause, None, 0);
        }
    }
    out
}

fn write_cause(
    out: &mut String,
    scenario: &Scenario,
    inputs: &[PlayerInput],
    cause: &CauseNode,
    effect: Option<&Node>,
    depth: usize,
) {
    let text = match &cause.node {
        Node::Event(event) => event_text(scenario, event),
        Node::Episode(item) => episode_text(scenario, item),
        Node::Input(id) => inputs.iter().find(|input| input.id.0 == *id).map_or_else(
            || "действие игрока".to_owned(),
            |input| input_text(scenario, input),
        ),
        // У нехватки без событий виновник неизвестен: например, расход мог вырасти вместе с
        // числом жителей. Известно только то, что поступления не хватило.
        Node::Initial if matches!(effect, Some(Node::Episode(_))) => {
            "расход больше поступления, отдельного события не было".to_owned()
        }
        Node::Initial => "так задано сценарием".to_owned(),
        Node::Repeated => "причина уже показана выше".to_owned(),
        Node::Deeper => "цепочка продолжается, показаны ближайшие причины".to_owned(),
    };
    let share = cause
        .percent
        .map_or_else(String::new, |percent| format!("[{percent} %] "));
    let branch = if depth == 0 { "•" } else { "└" };
    let _ = writeln!(out, "  {}{branch} {share}{text}", "  ".repeat(depth));
    for next in &cause.causes {
        write_cause(out, scenario, inputs, next, Some(&cause.node), depth + 1);
    }
}

pub fn episode_text(scenario: &Scenario, episode: &Episode) -> String {
    let period = match episode.closed {
        // Дата закрытия — первый день без нехватки.
        Some(closed) => format!("{} — {}", episode.opened, closed.add_days(-1)),
        None => format!("с {}, продолжается", episode.opened),
    };
    let (what, unit, decimals) = match (episode.kind, episode.subject) {
        (EpisodeKind::AccountDeficit, Subject::Holding(holding)) => {
            let text = holding_text(scenario, holding);
            let what = format!("нехватка на счёте «{}», {}", text.account, text.asset);
            (what, text.unit, text.decimals)
        }
        (_, Subject::Flow(flow)) => {
            let text = flow_text(scenario, flow);
            let what = format!("«{}» выполняется не полностью", text.name);
            (what, text.unit, text.decimals)
        }
        (EpisodeKind::FlowShortfall, Subject::Holding(holding)) => {
            let text = holding_text(scenario, holding);
            (text.account, text.unit, text.decimals)
        }
    };
    let missing = format_scaled(episode.integral, decimals);
    format!("{what} ({period}), за всё время не хватило {missing} {unit}")
}

fn event_text(scenario: &Scenario, event: &Event) -> String {
    let Subject::Flow(flow) = event.subject else {
        return format!("{}: событие", event.date);
    };
    let text = flow_text(scenario, flow);
    let number = |raw: i64| format_scaled(i128::from(raw), text.decimals);
    let size = event.causes.first().map_or(0, |cause| cause.weight);
    let daily = format!("около {} {} в день", number(size), text.unit);
    let (date, name) = (event.date, &text.name);
    match event.kind {
        EventKind::FlowStarted => format!("{date}: начался поток «{name}», {daily}"),
        EventKind::FlowStopped => format!("{date}: прекращён поток «{name}», было {daily}"),
        EventKind::FlowChanged { from, to } => format!(
            "{date}: «{name}» изменён с {} на {} {} {}",
            number(from),
            number(to),
            text.unit,
            text.per
        ),
    }
}

pub fn input_text(scenario: &Scenario, input: &PlayerInput) -> String {
    let InputAction::ChangeFlow {
        flow,
        amount,
        effective,
    } = input.action;
    let text = flow_text(scenario, flow);
    let what = if amount == 0 {
        "остановить".to_owned()
    } else {
        let number = format_scaled(i128::from(amount), text.decimals);
        format!("установить {number} {} {}", text.unit, text.per)
    };
    format!(
        "действие игрока от {}: «{}», {what} с {effective}",
        input.queued, text.name
    )
}
