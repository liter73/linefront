use clap::error::{ContextKind, ErrorKind};
use clap::{ArgAction, Parser, Subcommand};
use lf_analytics::forces::ForcesError;
use lf_analytics::front::FrontError;
use lf_analytics::orders::orders;
use lf_analytics::{ExplainError, explain, explain_unit, forces, front};
use lf_cli::render::{self, LIST};
use lf_core::book::{Account, Asset, BookKind};
use lf_core::date::SimDate;
use lf_core::id::{FormationId, Id, StateId};
use lf_core::journal::{EpisodeKind, FlowRef, HoldingRef};
use lf_core::num::{Amount, Money, People, Qty};
use lf_session::{Session, SessionError, read_scenario_folder};
use lf_sim::scenario::{BookSetup, Scenario, closest};
use lf_sim::{Forces, InputAction, Space};
use lf_store::StoreError;
use std::fmt::Arguments;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error("{0}")]
    Session(#[from] SessionError),
    #[error("{0}")]
    Explain(#[from] ExplainError),
    #[error("{0}")]
    Front(#[from] FrontError),
    #[error("{0}")]
    Forces(#[from] ForcesError),
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("не удалось записать «{path}»: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
    #[error("{0}")]
    Usage(String),
}

const TEMPLATE: &str = "{about}\n\nИспользование: {usage}\n\n{all-args}";

#[derive(Parser)]
#[command(
    name = "linefront",
    version,
    about = "Автономный военно-экономический симулятор: карта, линия фронта и войска",
    help_template = TEMPLATE,
    subcommand_help_heading = "Команды",
    subcommand_value_name = "КОМАНДА",
    next_help_heading = "Параметры",
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true,
    arg_required_else_help = true
)]
struct Cli {
    /// Показать справку
    #[arg(short, long, global = true, action = ArgAction::Help)]
    help: Option<bool>,
    /// Показать версию
    #[arg(short = 'V', long, action = ArgAction::Version)]
    version: Option<bool>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Создать мир из папки сценария
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    New {
        /// Папка со scenario.toml и таблицами CSV
        #[arg(long, value_name = "ПАПКА")]
        scenario: PathBuf,
        /// Файл, в котором будет жить мир
        #[arg(long, value_name = "ФАЙЛ")]
        out: PathBuf,
        /// Число, от которого зависят все случайности мира
        #[arg(long, value_name = "ЧИСЛО", default_value_t = 1)]
        seed: u64,
        /// Заменить существующее сохранение
        #[arg(long)]
        force: bool,
    },
    /// Посчитать мир на несколько дней вперёд
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Run {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// Сколько дней посчитать
        #[arg(long, value_name = "ЧИСЛО")]
        days: u32,
    },
    /// Показать состояние мира
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Inspect {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
    },
    /// Объяснить, почему изменился остаток на счёте или готовность подразделения
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Explain {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// Что объяснить: книга:счёт/актив, например goods:city.b/fuel, или unit:подразделение
        #[arg(long, value_name = "ПРЕДМЕТ")]
        subject: String,
        /// Первый день периода, по умолчанию первый день мира
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        from: Option<SimDate>,
        /// Последний день периода, по умолчанию текущий
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        to: Option<SimDate>,
    },
    /// Показать линию фронта на любую прошедшую дату
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Front {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// День, по умолчанию текущий
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        date: Option<SimDate>,
        /// Объяснить, что изменилось с этого дня
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        since: Option<SimDate>,
        /// Записать линию и края спорной зоны в файл GeoJSON
        #[arg(long, value_name = "ФАЙЛ")]
        geojson: Option<PathBuf>,
    },
    /// Показать войска на любую прошедшую дату: кто кому подчинён и насколько готов
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Forces {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// День, по умолчанию текущий
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        date: Option<SimDate>,
        /// Показать войска только этой страны
        #[arg(long, value_name = "КЛЮЧ", conflicts_with = "unit")]
        state: Option<String>,
        /// Показать одно подразделение подробно
        #[arg(long, value_name = "КЛЮЧ")]
        unit: Option<String>,
    },
    /// Показать распоряжения: кто, кому и что приказал, почему и чем это кончилось
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Orders {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// Только те, что касаются этого подразделения
        #[arg(long, value_name = "КЛЮЧ")]
        unit: Option<String>,
        /// Все, что отданы с этого дня. Без даты видны последние двадцать
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        since: Option<SimDate>,
    },
    /// Изменить норму потока с будущей даты. Временная замена решений институтов
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Input {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// Поток: книга:ключ, например goods:fuel-import
        #[arg(long, value_name = "ПОТОК")]
        flow: String,
        /// Новая норма, 0 останавливает поток
        #[arg(long, value_name = "ЧИСЛО")]
        amount: String,
        /// С какого дня действует
        #[arg(long, value_name = "ГГГГ-ММ-ДД", value_parser = SimDate::parse)]
        on: SimDate,
    },
    /// Проверить целостность файла
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Verify {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// Посчитать мир заново и сверить каждый день
        #[arg(long)]
        replay: bool,
    },
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if !error.use_stderr() => return finish(show(format_args!("{error}"))),
        Err(error) => {
            eprintln!("{}", argument_error(&error));
            return ExitCode::from(2);
        }
    };
    finish(execute(cli.command))
}

fn finish(result: Result<(), CliError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Ошибка: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Печатает ответ. Читатель вправе закрыть вывод, не дочитав, как делает `head`: это не ошибка.
fn show(text: Arguments<'_>) -> Result<(), CliError> {
    let mut out = std::io::stdout().lock();
    match out.write_fmt(text).and_then(|()| out.flush()) {
        Err(source) if source.kind() != std::io::ErrorKind::BrokenPipe => Err(CliError::Write {
            path: "ответ".to_owned(),
            source,
        }),
        _ => Ok(()),
    }
}

/// Сообщения разбора аргументов на русском.
fn argument_error(error: &clap::Error) -> String {
    let context = |kind| error.get(kind).map(ToString::to_string).unwrap_or_default();
    let argument = context(ContextKind::InvalidArg).replace('\n', ", ");
    let value = context(ContextKind::InvalidValue);
    let text = match error.kind() {
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => return error.to_string(),
        ErrorKind::MissingRequiredArgument => format!("не указано: {argument}"),
        ErrorKind::UnknownArgument => format!("неизвестный параметр {argument}"),
        ErrorKind::InvalidSubcommand => {
            format!(
                "неизвестная команда {}",
                context(ContextKind::InvalidSubcommand)
            )
        }
        ErrorKind::InvalidValue if value.is_empty() => format!("у {argument} нет значения"),
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            format!("значение «{value}» не подходит для {argument}")
        }
        ErrorKind::ArgumentConflict => {
            let other = context(ContextKind::PriorArg);
            if other == argument || other.is_empty() {
                format!("параметр {argument} указан дважды")
            } else {
                format!("{argument} и {other} нельзя указать вместе")
            }
        }
        _ => return error.to_string(),
    };
    format!("Ошибка: {text}\nСправка: linefront --help")
}

fn execute(command: Command) -> Result<(), CliError> {
    match command {
        Command::New {
            scenario,
            out,
            seed,
            force,
        } => {
            let files = read_scenario_folder(&scenario)?;
            let session = Session::create(&out, &files, seed, force)?;
            show(format_args!(
                "Создан мир «{}» на {}, seed {seed}: {}\n",
                session.scenario.name,
                session.sim.date(),
                out.display()
            ))?;
            let coverage = session.sim.space().map(Space::coverage);
            if let Some(text) = coverage.and_then(render::coverage_text) {
                show(format_args!("{text}\n"))?;
            }
            let world = session.scenario.world.as_ref();
            if let Some(text) = world.and_then(front::stillness) {
                show(format_args!("{text}\n"))?;
            }
        }
        Command::Run { file, days } => {
            let mut session = Session::open(&file)?;
            let from = session.sim.date();
            let watched = std::io::stderr().is_terminal();
            session.advance_while(days, |date| {
                if watched {
                    eprint!("\rПосчитано по {date} ");
                }
                true
            })?;
            if watched {
                eprintln!();
            }
            show(format_args!(
                "Посчитано дней: {days}, {from} → {}\n",
                session.sim.date()
            ))?;
            let deficits = session
                .sim
                .open_episodes()
                .filter(|episode| episode.kind == EpisodeKind::AccountDeficit);
            let count = deficits.count();
            if count > 0 {
                show(format_args!(
                    "Счетов с нехваткой: {count}. Подробнее: linefront inspect\n"
                ))?;
            }
        }
        Command::Inspect { file } => show(format_args!(
            "{}",
            render::overview_text(&Session::open(&file)?)?
        ))?,
        Command::Explain {
            file,
            subject,
            from,
            to,
        } => {
            let session = Session::open(&file)?;
            let Session {
                file,
                scenario,
                sim,
            } = &session;
            let from = from.unwrap_or(scenario.start);
            let to = to.unwrap_or(file.date());
            let text = if let Some(key) = subject.strip_prefix("unit:") {
                let forces = sim.forces().ok_or(ForcesError::NoForces)?;
                let unit = parse_unit(forces, key)?;
                let found = explain_unit(file, forces, unit, from, to)?;
                render::ability_text(&session, forces, &found)
            } else {
                let holding = parse_holding(&session, &subject)?;
                let found = explain(file, scenario, sim.forces(), holding, from, to)?;
                render::explanation(&session, &found)
            };
            show(format_args!("{text}"))?;
        }
        Command::Front {
            file,
            date,
            since,
            geojson,
        } => {
            let session = Session::open(&file)?;
            let Session { file, scenario, .. } = &session;
            let date = date.unwrap_or(file.date());
            let view = front::look(file, scenario, date)?;
            let change = since.map(|since| front::change(file, scenario, since, date));
            show(format_args!(
                "{}",
                render::front_text(&session, &view, change.transpose()?.as_ref())
            ))?;
            if let Some(path) = geojson {
                let text = render::front_geojson(scenario, &view);
                std::fs::write(&path, text).map_err(|source| CliError::Write {
                    path: path.display().to_string(),
                    source,
                })?;
                show(format_args!("\nЛиния записана: {}\n", path.display()))?;
            }
        }
        Command::Forces {
            file,
            date,
            state,
            unit,
        } => {
            let session = Session::open(&file)?;
            let Session { file, scenario, .. } = &session;
            let forces = session.sim.forces().ok_or(ForcesError::NoForces)?;
            let date = date.unwrap_or(file.date());
            let text = if let Some(key) = unit {
                let view = forces::unit(file, forces, parse_unit(forces, &key)?, date)?;
                render::unit_text(scenario, forces, &view)
            } else {
                let states = scenario.world.iter().flat_map(|world| world.states.iter());
                let states = states.map(|(_, state)| &state.key);
                let only = state
                    .map(|key| find("ключ страны", &key, states))
                    .transpose()?;
                let rows = forces::tree(file, forces, date)?;
                let only = only.map(StateId::from_index);
                render::forces_text(scenario, forces, &rows, date, only)
            };
            show(format_args!("{text}"))?;
        }
        Command::Orders { file, unit, since } => {
            let session = Session::open(&file)?;
            let forces = session.sim.forces().ok_or(ForcesError::NoForces)?;
            let unit = unit.map(|key| parse_unit(forces, &key)).transpose()?;
            let mut found = orders(&session.file)?;
            found.retain(|story| {
                unit.is_none_or(|unit| story.touches(unit))
                    && since.is_none_or(|since| story.date >= since)
            });
            show(format_args!(
                "{}",
                render::orders_text(&session, &found, since.is_some())?
            ))?;
        }
        Command::Input {
            file,
            flow,
            amount,
            on,
        } => {
            let mut session = Session::open(&file)?;
            let flow = parse_flow(&session.scenario, &flow)?;
            let action = InputAction::ChangeFlow {
                flow,
                amount: parse_amount(flow.book, &amount)?,
                effective: on,
            };
            session.queue(action)?;
            if let Some(input) = session.sim.inputs().last() {
                show(format_args!(
                    "Записано: {}\n",
                    render::input_text(&session.scenario, input)
                ))?;
            }
        }
        Command::Verify { file, replay } => {
            let session = Session::open(&file)?;
            let snapshots = session.check()?;
            show(format_args!(
                "Файл цел, проверено контрольных состояний: {snapshots}\n"
            ))?;
            if replay {
                let report = session.replay()?;
                if let Some((date, sections)) = report.mismatch {
                    return Err(CliError::Usage(format!(
                        "повтор разошёлся с файлом {date}, разделы: {}",
                        sections.join(", ")
                    )));
                }
                show(format_args!(
                    "Мир посчитан заново, дней: {}. Все хеши совпали\n",
                    report.days
                ))?;
            }
        }
    }
    Ok(())
}

fn usage<T>(text: String) -> Result<T, CliError> {
    Err(CliError::Usage(text))
}

fn split_book(text: &str) -> Result<(BookKind, &str), CliError> {
    let (book, rest) = text.split_once(':').unwrap_or(("", text));
    let book = match book {
        "goods" => BookKind::Goods,
        "money" => BookKind::Money,
        "people" => BookKind::People,
        _ => {
            return usage(format!(
                "«{text}» должно начинаться с goods:, money: или people:"
            ));
        }
    };
    Ok((book, rest))
}

/// Ищет ключ и подсказывает похожий.
fn find<'a>(
    what: &str,
    key: &str,
    keys: impl Iterator<Item = &'a String>,
) -> Result<usize, CliError> {
    let keys: Vec<&str> = keys.map(String::as_str).collect();
    if let Some(index) = keys.iter().position(|known| *known == key) {
        return Ok(index);
    }
    let hint = match closest(key, keys.iter().copied()) {
        Some(near) => format!("возможно, «{near}»"),
        None => {
            let some: Vec<&str> = keys.into_iter().take(LIST).collect();
            format!("есть: {}", some.join(", "))
        }
    };
    usage(format!("неизвестный {what} «{key}», {hint}"))
}

fn parse_unit(forces: &Forces, key: &str) -> Result<FormationId, CliError> {
    let formations = forces.organization().formations();
    let keys = formations.iter().map(|(_, unit)| &unit.key);
    find("ключ подразделения", key, keys).map(FormationId::from_index)
}

fn parse_holding(session: &Session, text: &str) -> Result<HoldingRef, CliError> {
    fn read<A: Asset>(
        setup: &BookSetup<A>,
        accounts: &[Account],
        text: &str,
    ) -> Result<HoldingRef, CliError> {
        let Some((account, asset)) = text.rsplit_once('/') else {
            return usage(format!("в «{text}» нет актива, нужно счёт/актив"));
        };
        let accounts = accounts.iter().map(|a| &a.key);
        let assets = setup.assets.iter().map(|(_, a)| &a.key);
        Ok(HoldingRef {
            book: A::BOOK,
            account: find("счёт", account, accounts)? as u32,
            asset: find("актив", asset, assets)? as u32,
        })
    }
    let (book, rest) = split_book(text)?;
    let (scenario, accounts) = (&session.scenario, session.sim.accounts(book));
    match book {
        BookKind::Goods => read(&scenario.goods, accounts, rest),
        BookKind::Money => read(&scenario.money, accounts, rest),
        BookKind::People => read(&scenario.people, accounts, rest),
    }
}

fn parse_flow(scenario: &Scenario, text: &str) -> Result<FlowRef, CliError> {
    fn read<A: Asset>(setup: &BookSetup<A>, key: &str) -> Result<FlowRef, CliError> {
        let index = find("поток", key, setup.flows.iter().map(|(_, f)| &f.key))?;
        Ok(FlowRef {
            book: A::BOOK,
            flow: Id::from_index(index),
        })
    }
    let (book, key) = split_book(text)?;
    match book {
        BookKind::Goods => read(&scenario.goods, key),
        BookKind::Money => read(&scenario.money, key),
        BookKind::People => read(&scenario.people, key),
    }
}

fn parse_amount(book: BookKind, text: &str) -> Result<i64, CliError> {
    // Программа печатает дробь через запятую, поэтому такую запись надо и принимать.
    let text = &text.replace(',', ".");
    let raw = match book {
        BookKind::Goods => Qty::parse(text).map(Amount::raw),
        BookKind::Money => Money::parse(text).map(Amount::raw),
        BookKind::People => People::parse(text).map(Amount::raw),
    };
    raw.map_err(|error| CliError::Usage(format!("норма: {error}")))
}
