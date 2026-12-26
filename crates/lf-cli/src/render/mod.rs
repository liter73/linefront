//! Текст для человека.

mod forces;
mod orders;
mod overview;

use forces::factor_name;
pub use forces::{ability_text, forces_text, unit_text};
pub use orders::orders_text;
use orders::{formation_event_text, known_text, unit_name};
pub use overview::overview_text;

use lf_analytics::front::{self, FrontChange, FrontView, Holding};
use lf_analytics::{CauseNode, Explanation, Node, Source};
use lf_core::book::{Account, Asset, BookKind};
use lf_core::geo::Side;
use lf_core::id::SpeedId;
use lf_core::journal::{Episode, EpisodeKind, Event, EventKind, FlowRef, HoldingRef, Subject};
use lf_core::num::{Amount, format_scaled};
use lf_session::Session;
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

fn holding_text(session: &Session, holding: HoldingRef) -> HoldingText {
    fn read<A: Asset>(setup: &BookSetup<A>, account: &Account, asset: u32) -> HoldingText {
        let asset = &setup.assets[A::from_index(asset as usize)];
        HoldingText {
            account: account.name.clone(),
            asset: asset.name.clone(),
            unit: asset.unit.clone(),
            decimals: A::Amount::DECIMALS,
        }
    }
    let HoldingRef {
        book,
        account,
        asset,
    } = holding;
    // Счета берутся у мира, а не из сценария: распоряжения открывают новые.
    let account = &session.sim.accounts(book)[account as usize];
    let scenario = &session.scenario;
    match book {
        BookKind::Goods => read(&scenario.goods, account, asset),
        BookKind::Money => read(&scenario.money, account, asset),
        BookKind::People => read(&scenario.people, account, asset),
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

pub fn explanation(session: &Session, found: &Explanation) -> String {
    let what = holding_text(session, found.holding);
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
            let name = source_text(&session.scenario, part.source);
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
        for cause in found.causes.iter().take(LIST) {
            write_cause(&mut out, session, cause, None, 0);
        }
        if found.causes.len() > LIST {
            let _ = writeln!(out, "  … и ещё причин: {}", found.causes.len() - LIST);
        }
    }
    out
}

fn source_text(scenario: &Scenario, source: Source) -> String {
    let text = match source {
        Source::Flow(flow) => return flow_text(scenario, flow).name,
        Source::Supply => "получено от снабжающего штаба",
        Source::HandOut => "выдано подчинённым",
        Source::Use => "израсходовано",
        Source::Brought => "привезли по распоряжениям",
        Source::Sent => "увезли по распоряжениям",
        Source::Repair => "поломки и ремонт",
        Source::Leave => "закончилась служба",
    };
    text.to_owned()
}

fn write_cause(
    out: &mut String,
    session: &Session,
    cause: &CauseNode,
    effect: Option<&Node>,
    depth: usize,
) {
    let text = match &cause.node {
        Node::Event(event) => event_text(session, event),
        Node::Episode(item) => episode_text(session, item),
        Node::Input(id) => {
            let mut inputs = session.sim.inputs().iter();
            inputs.find(|input| input.id.0 == *id).map_or_else(
                || "действие игрока".to_owned(),
                |input| input_text(&session.scenario, input),
            )
        }
        Node::Speed(id) => speed_text(&session.scenario, *id),
        Node::Factor(factor) => {
            let name = factor_name(*factor);
            format!("от этого готовность зависит сильнее всего: {name}")
        }
        Node::Known {
            about,
            day,
            factor,
            value,
        } => known_text(session, *about, *day, *factor, *value),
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
        write_cause(out, session, next, Some(&cause.node), depth + 1);
    }
}

pub fn episode_text(session: &Session, episode: &Episode) -> String {
    let period = match episode.closed {
        // Дата закрытия — первый день без нехватки.
        Some(closed) => format!("{} — {}", episode.opened, closed.add_days(-1)),
        None => format!("с {}, продолжается", episode.opened),
    };
    let (what, unit, decimals) = match (episode.kind, episode.subject) {
        (EpisodeKind::AccountDeficit, Subject::Holding(holding)) => {
            let text = holding_text(session, holding);
            let what = format!("нехватка на счёте «{}», {}", text.account, text.asset);
            (what, text.unit, text.decimals)
        }
        (_, Subject::Flow(flow)) => {
            let text = flow_text(&session.scenario, flow);
            let what = format!("«{}» выполняется не полностью", text.name);
            (what, text.unit, text.decimals)
        }
        (EpisodeKind::Overload, Subject::Formation(id)) => {
            let name = unit_name(session, id);
            return format!("«{name}» не успевает читать сводки и распоряжения ({period})");
        }
        // Других сочетаний программа не создаёт.
        _ => return format!("нехватка ({period})"),
    };
    let missing = format_scaled(episode.integral, decimals);
    format!("{what} ({period}), за всё время не хватило {missing} {unit}")
}

fn event_text(session: &Session, event: &Event) -> String {
    let flow = match event.subject {
        Subject::Flow(flow) => flow,
        Subject::Formation(id) => return formation_event_text(session, event, id),
        subject => return place_event_text(&session.scenario, event, subject),
    };
    let text = flow_text(&session.scenario, flow);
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
pub fn front_text(session: &Session, view: &FrontView, change: Option<&FrontChange>) -> String {
    let Some(world) = &session.scenario.world else {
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
    write_table(&mut out, &table, &[0]);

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
        write_change(&mut out, session, world, change);
    }
    out
}

fn write_change(out: &mut String, session: &Session, world: &World, change: &FrontChange) {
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
        let name = speed_text(&session.scenario, *id);
        let _ = writeln!(out, "  {gain:>width$}  {name}");
    }
    for event in &change.events {
        let _ = writeln!(out, "  {}", event_text(session, event));
    }
}

/// Столбцы из `left` прижаты влево, остальные вправо.
fn write_table<const N: usize>(out: &mut String, rows: &[[String; N]], left: &[usize]) {
    let width = |column: usize| rows.iter().map(|row| row[column].chars().count()).max();
    let widths: [usize; N] = std::array::from_fn(|column| width(column).unwrap_or(0));
    for row in rows {
        let mut line = String::new();
        for (column, (text, width)) in row.iter().zip(widths).enumerate() {
            let _ = if left.contains(&column) {
                write!(line, "  {text:<width$}")
            } else {
                write!(line, "  {text:>width$}")
            };
        }
        let _ = writeln!(out, "{}", line.trim_end());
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
