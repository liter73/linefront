# linefront

Автономный военно-экономический симулятор. Россия и Украина живут как самостоятельные государства, один шаг равен одному дню. Игрок наблюдает, разбирается в причинах и влияет на условия, но не командует напрямую.

**Состояние:** этап 1, ядро симуляции. Есть программа для командной строки: она считает мир из счетов и потоков по дням, сохраняет его в файл и объясняет, откуда взялась нехватка. Карты, войск и экономики пока нет, они появятся на [следующих этапах](docs/DEVELOPMENT_ROADMAP.md).

## Как запустить

Нужны [Rust](https://rustup.rs) и компилятор C: на Windows это Visual Studio Build Tools, на Linux `gcc`. Нужную версию Rust установит сам `rustup`.

```text
cargo build --release
target/release/linefront new --scenario data/scenarios/core-ledger --seed 42 --out demo.linefront
target/release/linefront run demo.linefront --days 365
target/release/linefront inspect demo.linefront
target/release/linefront explain demo.linefront --subject goods:city.b/fuel --from 2000-03-01 --to 2000-04-15
target/release/linefront input demo.linefront --flow goods:fuel-to-a --amount 12,5 --on 2001-02-01
target/release/linefront verify demo.linefront --replay
```

На Windows программа называется `target\release\linefront.exe`. Все команды описаны в `linefront --help`. Числа в сценарии-образце выдуманы, чтобы проверить механику.

## С чего начать

| Документ | О чём |
|---|---|
| [Архитектура](docs/ARCHITECTURE.md) | концепция, стек, структура, зависимости, риски |
| [План разработки](docs/DEVELOPMENT_ROADMAP.md) | этапы и критерии первого прототипа |
| [Решения](docs/DECISIONS.md) | что выбрано, из чего, открытые вопросы |
| [Игровой дизайн](docs/GDD.md) | что видит и делает игрок |
| [Системы](docs/SYSTEMS.md) | как связаны подсистемы, сквозной пример |
| [Модель данных](docs/DATA_MODEL.md) | сущности, единицы, история, сохранения |
| [Правила симуляции](docs/SIMULATION_RULES.md) | порядок дня, формулы, инварианты |
| [Контракты модулей](docs/MODULE_CONTRACTS.md) | кто чем владеет и что может менять |
| [Тестирование](docs/TESTING.md) | чем доказываем корректность |
| [Правила для агентов](AGENTS.md) | как вносить изменения |
| [Исследование поля контроля](docs/research/2026-12-control-field.md) | замеры, на которых основан выбор |
| [Масштаб ядра](docs/research/2026-12-core-scale.md) | время дня и размер файла на 200 000 счетов |

## Границы проекта

Модель стратегическая и агрегированная. В ней нет тактики, реальных позиций и характеристик применения вооружений. Она не предсказывает реальные события.
