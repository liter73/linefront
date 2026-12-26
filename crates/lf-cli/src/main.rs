use clap::error::{ContextKind, ErrorKind};
use clap::{ArgAction, Parser, Subcommand};
use lf_analytics::front::FrontError;
use lf_analytics::{ExplainError, front};
use lf_cli::render::{self, LIST};
use lf_core::book::{AccountKind, Asset, BookKind};
use lf_core::date::SimDate;
use lf_core::history::{Hash, combined_hash};
use lf_core::id::Id;
use lf_core::journal::{EpisodeKind, FlowRef, HoldingRef};
use lf_core::num::{Amount, Money, People, Qty, format_scaled};
use lf_session::{Session, SessionError, read_scenario_folder};
use lf_sim::scenario::{BookSetup, Confidence, Scenario, closest};
use lf_sim::{InputAction, Space};
use std::io::IsTerminal;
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
    about = "Автономный военно-экономический симулятор. Этап 2: карта и линия фронта",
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
    /// Объяснить, почему изменился остаток на счёте
    #[command(help_template = TEMPLATE, next_help_heading = "Параметры")]
    Explain {
        /// Файл мира
        #[arg(value_name = "ФАЙЛ")]
        file: PathBuf,
        /// Что объяснить: книга:счёт/актив, например goods:city.b/fuel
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
        Err(error) if !error.use_stderr() => {
            print!("{error}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{}", argument_error(&error));
            return ExitCode::from(2);
        }
    };
    match execute(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Ошибка: {error}");
            ExitCode::FAILURE
        }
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
        ErrorKind::ArgumentConflict => format!("параметр {argument} указан дважды"),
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
            println!(
                "Создан мир «{}» на {}, seed {seed}: {}",
                session.scenario.name,
                session.sim.date(),
                out.display()
            );
            let coverage = session.sim.space().map(Space::coverage);
            if let Some(text) = coverage.and_then(render::coverage_text) {
                println!("{text}");
            }
            let world = session.scenario.world.as_ref();
            if let Some(text) = world.and_then(render::stillness_text) {
                println!("{text}");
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
            println!("Посчитано дней: {days}, {from} → {}", session.sim.date());
            let deficits = session
                .sim
                .open_episodes()
                .filter(|episode| episode.kind == EpisodeKind::AccountDeficit);
            let count = deficits.count();
            if count > 0 {
                println!("Счетов с нехваткой: {count}. Подробнее: linefront inspect");
            }
        }
        Command::Inspect { file } => inspect(&Session::open(&file)?),
        Command::Explain {
            file,
            subject,
            from,
            to,
        } => {
            let session = Session::open(&file)?;
            let holding = parse_holding(&session.scenario, &subject)?;
            let from = from.unwrap_or(session.scenario.start);
            let to = to.unwrap_or(session.file.date());
            let found = lf_analytics::explain(&session.file, &session.scenario, holding, from, to)?;
            let text = render::explanation(&session.scenario, session.sim.inputs(), &found);
            print!("{text}");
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
            print!(
                "{}",
                render::front(scenario, &view, change.transpose()?.as_ref())
            );
            if let Some(path) = geojson {
                let text = render::front_geojson(scenario, &view);
                std::fs::write(&path, text).map_err(|source| CliError::Write {
                    path: path.display().to_string(),
                    source,
                })?;
                println!("\nЛиния записана: {}", path.display());
            }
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
                println!("Записано: {}", render::input_text(&session.scenario, input));
            }
        }
        Command::Verify { file, replay } => {
            let session = Session::open(&file)?;
            let snapshots = session.check()?;
            println!("Файл цел, проверено контрольных состояний: {snapshots}");
            if replay {
                let report = session.replay()?;
                if let Some((date, sections)) = report.mismatch {
                    return Err(CliError::Usage(format!(
                        "повтор разошёлся с файлом {date}, разделы: {}",
                        sections.join(", ")
                    )));
                }
                println!(
                    "Мир посчитан заново, дней: {}. Все хеши совпали",
                    report.days
                );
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

fn parse_holding(scenario: &Scenario, text: &str) -> Result<HoldingRef, CliError> {
    fn read<A: Asset>(setup: &BookSetup<A>, text: &str) -> Result<HoldingRef, CliError> {
        let Some((account, asset)) = text.rsplit_once('/') else {
            return usage(format!("в «{text}» нет актива, нужно счёт/актив"));
        };
        let accounts = setup.accounts.iter().map(|(_, a)| &a.key);
        let assets = setup.assets.iter().map(|(_, a)| &a.key);
        Ok(HoldingRef {
            book: A::BOOK,
            account: find("счёт", account, accounts)? as u32,
            asset: find("актив", asset, assets)? as u32,
        })
    }
    let (book, rest) = split_book(text)?;
    match book {
        BookKind::Goods => read(&scenario.goods, rest),
        BookKind::Money => read(&scenario.money, rest),
        BookKind::People => read(&scenario.people, rest),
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

fn hex(hash: &Hash) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn inspect(session: &Session) {
    let Session { scenario, sim, .. } = session;
    println!("{} ({}), seed {}", scenario.name, scenario.key, sim.seed());
    println!(
        "Дата мира: {}, прошло дней: {}",
        sim.date(),
        sim.date().days() - scenario.start.days()
    );
    println!("Хеш мира: {}", hex(&combined_hash(&sim.hashes())));

    println!("\nИсточники данных:");
    let rows = |level| -> u32 {
        let same = scenario.provenance.iter().filter(|p| p.confidence == level);
        same.map(|p| p.rows).sum()
    };
    println!(
        "  строк подтверждено: {}, оценено: {}, предположено: {}",
        rows(Confidence::Confirmed),
        rows(Confidence::Estimated),
        rows(Confidence::Assumption)
    );

    for (title, kind) in [
        ("Остатки", AccountKind::Internal),
        ("Внешние счета, итог обмена с миром", AccountKind::Boundary),
    ] {
        let mut lines = Vec::new();
        balances(&scenario.goods, session, kind, &mut lines);
        balances(&scenario.money, session, kind, &mut lines);
        balances(&scenario.people, session, kind, &mut lines);
        println!("\n{title}:");
        print_list(&lines);
    }

    let deficits: Vec<String> = sim
        .open_episodes()
        .filter(|episode| episode.kind == EpisodeKind::AccountDeficit)
        .map(|episode| format!("• {}", render::episode_text(scenario, episode)))
        .collect();
    println!("\nНехватка сейчас:");
    print_list(&deficits);

    if !sim.inputs().is_empty() {
        println!("\nДействия игрока:");
        let inputs: Vec<String> = sim
            .inputs()
            .iter()
            .map(|input| format!("• {}", render::input_text(scenario, input)))
            .collect();
        print_list(&inputs);
    }
    match &scenario.world {
        Some(world) => println!(
            "\nКарта: {} × {} км, стран: {}, объектов: {}. Где проходит линия фронта, покажет \
             команда front.\nВойск и предприятий ещё нет, они появятся на следующих этапах.",
            world.theatre.width(),
            world.theatre.height(),
            world.states.len(),
            world.sites.len()
        ),
        None => println!(
            "\nВ этом мире только счета и потоки, карты в нём нет. Войск и предприятий ещё нет, \
             они появятся на следующих этапах."
        ),
    }
}

fn balances<A: Asset>(
    setup: &BookSetup<A>,
    session: &Session,
    kind: AccountKind,
    lines: &mut Vec<String>,
) {
    let mut held: Vec<(A::Account, A)> = setup
        .opening
        .iter()
        .map(|(account, asset, _)| (*account, *asset))
        .chain(setup.flows.iter().map(|(_, f)| (f.from, f.asset)))
        .chain(
            setup
                .flows
                .iter()
                .filter_map(|(_, f)| f.to.map(|to| (to, f.asset))),
        )
        .collect();
    held.retain(|(account, _)| setup.accounts[*account].kind == kind);
    held.sort_unstable();
    held.dedup();
    for (account, asset) in held {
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
        lines.push(format!(
            "{}, {}: {note}{} {}",
            setup.accounts[account].name,
            info.name,
            format_scaled(shown, A::Amount::DECIMALS),
            info.unit
        ));
    }
}

fn print_list(lines: &[String]) {
    if lines.is_empty() {
        println!("  нет");
    }
    for line in lines.iter().take(LIST) {
        println!("  {line}");
    }
    if lines.len() > LIST {
        println!("  … и ещё {}", lines.len() - LIST);
    }
}
