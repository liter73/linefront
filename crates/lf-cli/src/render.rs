//! Текст для человека.

use lf_analytics::front::{self, FrontChange, FrontView, Holding};
use lf_analytics::{CauseNode, Explanation, Node};
use lf_core::book::{Asset, BookKind};
use lf_core::condition::{Factor, Focus};
use lf_core::geo::Side;
use lf_core::id::{FormationId, Id, SpeedId};
use lf_core::journal::{Episode, EpisodeKind, Event, EventKind, FlowRef, HoldingRef, Subject};
use lf_core::num::{Amount, format_scaled};
use lf_sim::flow::Per;
use lf_sim::scenario::{BookSetup, Scenario};
use lf_sim::{Coverage, InputAction, PlayerInput};
use lf_spatial::{Grid, Line};
use lf_world::World;
use std::fmt::Write;

/// Сколько строк списка показывать, прежде чем сократить его.
pub const LIST: usize = 20;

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
        Node::Speed(id) => speed_text(scenario, *id),
        Node::Factor(factor) => {
            let name = factor_name(*factor);
            format!("от этого готовность зависит сильнее всего: {name}")
        }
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
        // Других сочетаний программа не создаёт.
        _ => return format!("нехватка ({period})"),
    };
    let missing = format_scaled(episode.integral, decimals);
    format!("{what} ({period}), за всё время не хватило {missing} {unit}")
}

/// Условие, из которых складывается способность подразделения.
fn factor_name(factor: Factor) -> &'static str {
    match factor {
        Factor::People => "люди",
        Factor::Equipment => "исправная техника",
        Factor::Supply => "снабжение",
        Factor::Training => "подготовка",
        Factor::Cohesion => "организованность",
        Factor::Freshness => "запас сил",
    }
}

fn event_text(scenario: &Scenario, event: &Event) -> String {
    let flow = match event.subject {
        Subject::Flow(flow) => flow,
        Subject::Formation(id) => return formation_event_text(scenario, event, id),
        subject => return place_event_text(scenario, event, subject),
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
        _ => format!("{date}: событие потока «{name}»"),
    }
}

fn formation_event_text(scenario: &Scenario, event: &Event, id: FormationId) -> String {
    let forces = scenario.forces.as_ref();
    let unit = forces.and_then(|forces| forces.organization.formations().get(id));
    let name = unit.map_or("", |unit| &unit.name);
    let date = event.date;
    match event.kind {
        EventKind::FocusChanged { to } => {
            let task = match to {
                Focus::Study => "учёбой",
                Focus::Repair => "ремонтом техники",
                Focus::Rest => "отдыхом",
            };
            format!("{date}: «{name}» занимается прежде всего {task}")
        }
        _ => format!("{date}: событие подразделения «{name}»"),
    }
}

/// Событие на карте: смена контроля объекта или выход линии к краю.
fn place_event_text(scenario: &Scenario, event: &Event, subject: Subject) -> String {
    let date = event.date;
    let world = scenario.world.as_ref();
    let name = match (world, subject) {
        (Some(world), Subject::Site(id)) => world.sites.get(id).map_or("", |site| &site.name),
        _ => "",
    };
    match event.kind {
        EventKind::SiteContested => format!("{date}: «{name}» стал спорным"),
        EventKind::SiteTaken { side } => {
            let side = world.map_or("", |world| world.side_name(side));
            format!("{date}: «{name}» перешёл под контроль: {side}")
        }
        EventKind::LineAtEdge => {
            format!("{date}: линия фронта дошла до края карты, дальше она не считается")
        }
        _ => format!("{date}: событие"),
    }
}

fn speed_text(scenario: &Scenario, id: SpeedId) -> String {
    let world = scenario.world.as_ref();
    let patch = world.and_then(|world| world.speeds.get(id));
    patch.map_or_else(
        || "участок давления".to_owned(),
        |patch| format!("участок давления «{}»", patch.name),
    )
}

/// Линия фронта на дату и, если спросили, что изменилось за период.
pub fn front_text(scenario: &Scenario, view: &FrontView, change: Option<&FrontChange>) -> String {
    let Some(world) = &scenario.world else {
        return String::new();
    };
    let mut out = String::new();
    let _ = writeln!(out, "Линия фронта на {}", view.date);
    let _ = writeln!(
        out,
        "Длина {} км, спорная зона {} км²",
        whole(view.length_km()),
        whole(view.contested)
    );
    if let Some(text) = front::stillness(world) {
        let _ = writeln!(out, "{text}");
    }

    let sides = [Side::Plus, Side::Minus].map(|side| world.side_name(side));
    let mut table = vec![[String::new(), sides[0].to_owned(), sides[1].to_owned()]];
    for (state, area) in &view.areas {
        let name = world.states[*state].name.clone();
        table.push([name, whole(area.plus), whole(area.minus)]);
    }
    let _ = writeln!(out, "\nКто сколько занимает, км²:");
    write_table(&mut out, &table);

    let listed = |keep: &dyn Fn(&Holding, Side) -> bool| -> Vec<String> {
        let sites = view.sites.iter().filter(|(id, holding)| {
            let role = world.states[world.sites[*id].state].role;
            role.side().is_some_and(|own| keep(holding, own))
        });
        sites
            .map(|(id, _)| format!("«{}»", world.sites[*id].name))
            .collect()
    };
    for (title, names) in [
        ("Спорные объекты", listed(&|holding, _| holding.contested)),
        (
            "Объекты под контролем противника",
            listed(&|holding, own| !holding.contested && holding.holder != own),
        ),
    ] {
        if !names.is_empty() {
            let _ = writeln!(out, "\n{title}: {}", shortened(&names));
        }
    }
    if let Some(change) = change {
        write_change(&mut out, scenario, world, change);
    }
    out
}

fn write_change(out: &mut String, scenario: &Scenario, world: &World, change: &FrontChange) {
    let (from, to) = (change.from, change.to);
    if change.gains.is_empty() && change.events.is_empty() {
        let _ = writeln!(out, "\nС {from} по {to} контроль не менялся");
        return;
    }
    let total: f64 = change.gains.iter().map(|(_, km2)| km2).sum();
    let side = if total < 0.0 { Side::Minus } else { Side::Plus };
    let _ = writeln!(
        out,
        "\nПеремены с {from} по {to}: {} км² перешло под контроль: {}",
        whole(total.abs()),
        world.side_name(side)
    );
    // Вклад показан в пользу той же стороны, поэтому помощь ей всегда со знаком плюс.
    let gains: Vec<String> = change
        .gains
        .iter()
        .map(|(_, km2)| signed((km2 * side.sign()).round() as i64, 0))
        .collect();
    let width = gains.iter().map(|gain| gain.chars().count()).max();
    for ((id, _), gain) in change.gains.iter().zip(&gains) {
        let width = width.unwrap_or(0);
        let _ = writeln!(out, "  {gain:>width$}  {}", speed_text(scenario, *id));
    }
    for event in &change.events {
        let _ = writeln!(out, "  {}", event_text(scenario, event));
    }
}

/// Первый столбец прижат влево, числа вправо.
fn write_table(out: &mut String, rows: &[[String; 3]]) {
    let width = |column: usize| rows.iter().map(|row| row[column].chars().count()).max();
    let [first, second, third] = [0, 1, 2].map(|column| width(column).unwrap_or(0));
    for [name, plus, minus] in rows {
        let _ = writeln!(out, "  {name:<first$}  {plus:>second$}  {minus:>third$}");
    }
}

fn shortened(names: &[String]) -> String {
    let shown = names.iter().take(LIST).cloned().collect::<Vec<_>>();
    let more = names.len() - shown.len();
    let more = if more > 0 {
        format!(" и ещё {more}")
    } else {
        String::new()
    };
    shown.join(", ") + &more
}

fn whole(value: f64) -> String {
    format_scaled(value.round() as i128, 0)
}

/// Линия и края спорной зоны в градусах WGS 84. Сторона «плюс» всегда слева по ходу линии.
pub fn front_geojson(scenario: &Scenario, view: &FrontView) -> String {
    let Some(world) = &scenario.world else {
        return String::new();
    };
    let grid = Grid::new(world.theatre);
    let coordinates = |line: &Line| {
        let ends = line.points.first().filter(|_| line.closed);
        let points = line.points.iter().chain(ends).map(|point| {
            let place = grid.unproject(*point);
            format!("[{:.5},{:.5}]", place.lon(), place.lat())
        });
        format!("[{}]", points.collect::<Vec<_>>().join(","))
    };
    let [plus, minus] = &view.edges;
    let features = [(0.0, &view.line), (0.5, plus), (-0.5, minus)].map(|(level, lines)| {
        let lines: Vec<String> = lines.iter().map(coordinates).collect();
        format!(
            "{{\"type\":\"Feature\",\"properties\":{{\"date\":\"{}\",\"level\":{level}}},\
             \"geometry\":{{\"type\":\"MultiLineString\",\"coordinates\":[{}]}}}}",
            view.date,
            lines.join(",")
        )
    });
    format!(
        "{{\"type\":\"FeatureCollection\",\"features\":[\n{}\n]}}\n",
        features.join(",\n")
    )
}

/// Предупреждение для автора сценария, если границы стран не сходятся.
pub fn coverage_text(coverage: Coverage) -> Option<String> {
    let Coverage { overlaps, gaps } = coverage;
    (overlaps + gaps > 0).then(|| {
        format!(
            "Границы стран сходятся не везде: ничьей земли {gaps} км², туда линия не заходит; \
             общей {overlaps} км², она отдана стране, которая раньше в списке"
        )
    })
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
