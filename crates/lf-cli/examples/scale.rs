//! Замер масштаба: сколько стоят день, файл и история большого мира.
//!
//! cargo run --release -p lf-cli --example scale -- <складов> <дней> [файл]
//! У каждого склада четыре города, поэтому счетов в пять раз больше, чем складов.
#![allow(
    clippy::disallowed_methods,
    reason = "замер времени идёт вне симуляции"
)]

use lf_core::book::{Account, AccountKind, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::{GoodId, StockAccountId};
use lf_core::num::{Amount, Qty};
use lf_session::Session;
use lf_sim::flow::{FlowDef, Per};
use lf_sim::scenario::{AssetInfo, BookSetup, Scenario};
use std::time::Instant;

fn scenario(depots: u32) -> Scenario {
    let start = SimDate::from_ymd(2000, 1, 1).unwrap();
    let mut goods = BookSetup::<GoodId>::default();
    let fuel = goods.assets.push(AssetInfo {
        key: "fuel".to_owned(),
        name: "Топливо".to_owned(),
        unit: "т".to_owned(),
    });
    let mut account = |key: String, kind| {
        goods.accounts.push(Account {
            name: key.clone(),
            key,
            kind,
        })
    };
    let world = account("world".to_owned(), AccountKind::Boundary);
    let mut rows: Vec<(
        PostingKind,
        StockAccountId,
        Option<StockAccountId>,
        i64,
        u16,
    )> = Vec::new();
    for depot in 0..depots {
        let source = account(format!("depot.{depot}"), AccountKind::Internal);
        // Каждый двадцатый склад получает меньше, чем раздаёт.
        let supply = if depot % 20 == 0 { 30_000 } else { 41_000 };
        rows.push((PostingKind::Import, world, Some(source), supply, 100));
        for city in 0..4 {
            let target = account(format!("city.{depot}.{city}"), AccountKind::Internal);
            rows.push((PostingKind::Transfer, source, Some(target), 10_000, 0));
            rows.push((PostingKind::Consume, target, None, 9_990 + city, 50));
        }
    }
    for (id, _) in goods.accounts.iter().skip(1) {
        goods.opening.push((id, fuel, Qty::from_raw(200_000)));
    }
    for (number, (kind, from, to, amount, jitter)) in rows.into_iter().enumerate() {
        goods.flows.push(FlowDef {
            key: format!("flow.{number}"),
            name: String::new(),
            kind,
            from,
            to,
            asset: fuel,
            amount: Qty::from_raw(amount),
            per: Per::Day,
            starts: None,
            stops: None,
            priority: 5,
            jitter,
        });
    }
    Scenario {
        key: "scale".to_owned(),
        name: "Замер масштаба".to_owned(),
        start,
        provenance: Vec::new(),
        goods,
        money: BookSetup::default(),
        people: BookSetup::default(),
        world: None,
        forces: None,
        command: None,
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut number = |default: u32| args.next().map_or(default, |text| text.parse().unwrap());
    let (depots, days) = (number(1_000), number(90));
    let path = std::path::PathBuf::from(args.next().unwrap_or("scale.linefront".to_owned()));

    let clock = Instant::now();
    let mut session = Session::create_from(&path, scenario(depots), 1, true).unwrap();
    let (accounts, flows) = (
        session.scenario.goods.accounts.len() - 1,
        session.scenario.goods.flows.len(),
    );
    println!(
        "счетов {accounts}, потоков {flows}, создание {:.1?}",
        clock.elapsed()
    );

    let clock = Instant::now();
    session.advance(days).unwrap();
    let spent = clock.elapsed();
    println!(
        "{days} дней за {spent:.1?}, {:.1} мс на день",
        spent.as_secs_f64() * 1e3 / f64::from(days)
    );
    println!("открытых эпизодов {}", session.sim.open_episodes().count());
    drop(session);

    let size = std::fs::metadata(&path).unwrap().len();
    println!("файл {:.1} МБ", size as f64 / 1e6);
    let clock = Instant::now();
    Session::open(&path).unwrap();
    println!("открытие {:.1?}", clock.elapsed());
}
