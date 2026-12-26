//! Поле контроля: шаг уравнения из docs/SIMULATION_RULES.md, раздел 5.
//!
//! Считаются только блоки, рядом с которыми есть и спорная зона, и скорость: где никто не давит,
//! линия стоит. Поток через край остальных равен нулю, поэтому площадь сохраняется точно. Каждый
//! блок читает неизменное состояние и пишет свой новый массив, так что порядок потоков не влияет
//! на результат.

use crate::threads::{for_each, map};
use crate::{Grid, Ground, SpeedMap, UsedSpeed};
use lf_core::geo::{CellId, MAX_LINE_SPEED, TILE, TILE_CELLS, Theatre};
use lf_core::id::Id;
use lf_core::picture::Picture;

/// Полуширина спорной зоны в клетках. Клетка равна километру, поэтому и в км.
pub(crate) const W: f64 = 3.0;
/// Там, где 1 − C² меньше, скорость не действует: иначе растёт шум округления и линия
/// разгоняется сама.
const CUTOFF: f64 = 1e-4;
/// Наименьший коэффициент, который удерживает ширину зоны рядом с движущейся линией, км²/день.
const MIN_SPREAD: f64 = 0.25;
/// Наибольшее произведение коэффициента на шаг времени, при котором расчёт устойчив с запасом.
const STEP: f64 = 0.2;
/// Выход за [−1, 1] от округления, который молча обрезается.
const ROUNDING: f64 = 1e-12;
/// Значение в закрытой клетке: 1 − C² = 0, поэтому она никогда не считается спорной.
const CLOSED: f64 = 1.0;

/// Блок с рамкой в одну клетку.
const P: usize = TILE + 2;
/// Дальше стольких клеток от спорной клетки скорость не берётся: w·atanh(√(1 − CUTOFF)) + 1 = 16,9.
const REACH: usize = 18;
const WIDE: usize = TILE + 2 * REACH;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FieldError {
    #[error("скорость линии {km_per_day} км/день, а предел {MAX_LINE_SPEED}")]
    TooFast { km_per_day: f64 },
    #[error("поле контроля вышло за [−1, 1] в блоке {tile}")]
    OutOfRange { tile: usize },
}

/// Что случилось с полем за день.
#[derive(Debug, Clone)]
pub struct FieldDay {
    pub substeps: u32,
    pub used: UsedSpeed,
    /// В крайнем ряду карты есть спорная клетка: дальше линию считать негде.
    pub at_edge: bool,
}

#[derive(Debug, Clone)]
pub struct ControlField {
    theatre: Theatre,
    values: Vec<f64>,
    /// Состояние следующего подшага. Для блоков, которые не считаются, совпадает с `values`.
    next: Vec<f64>,
    /// Коэффициент, который удерживает ширину зоны, по блокам, км²/день. Ноль значит, что блок
    /// сегодня не считается.
    spread: Vec<f64>,
}

struct Job<'a> {
    tile: usize,
    out: &'a mut [f64],
    /// Учёт взятой скорости в клетках вокруг блока.
    used: Option<&'a mut Box<[f64]>>,
    broken: &'a mut bool,
}

/// Состояние блока и клеток вокруг него.
struct Window {
    c: [f64; P * P],
    open: [bool; P * P],
}

impl ControlField {
    pub fn new(grid: &Grid, ground: &Ground, start: impl Fn(CellId) -> f64) -> Self {
        let values = (0..grid.cells())
            .map(CellId::from_index)
            .map(|cell| {
                if ground.is_open(cell) {
                    start(cell).clamp(-1.0, 1.0)
                } else {
                    CLOSED
                }
            })
            .collect();
        Self::from_values(grid, values)
    }

    fn from_values(grid: &Grid, values: Vec<f64>) -> Self {
        Self {
            theatre: grid.theatre(),
            next: values.clone(),
            values,
            spread: vec![0.0; grid.theatre().tiles()],
        }
    }

    /// Значение поля. В закрытой клетке смысла не имеет.
    pub fn at(&self, cell: CellId) -> f64 {
        self.values[cell.index()]
    }

    /// Значения клеток одного блока.
    pub(crate) fn tile(&self, tile: usize) -> &[f64] {
        &self.values[tile * TILE_CELLS..(tile + 1) * TILE_CELLS]
    }

    pub(crate) fn tiles(&self) -> usize {
        self.spread.len()
    }

    /// Считает один день. После `OutOfRange` состояние испорчено.
    pub fn day(&mut self, ground: &Ground, speed: &SpeedMap) -> Result<FieldDay, FieldError> {
        self.choose_active(speed)?;
        let substeps = (self.spread.iter().copied().fold(0.0, f64::max) / STEP).ceil();
        let dt = 1.0 / substeps;

        let mut used: Vec<Option<Box<[f64]>>> = self
            .active_tiles()
            .map(|tile| {
                let near = self.around(tile).any(|tile| speed.tile(tile).is_some());
                near.then(|| vec![0.0; WIDE * WIDE].into_boxed_slice())
            })
            .collect();
        let mut broken = vec![false; used.len()];
        for _ in 0..substeps as u32 {
            let mut next = std::mem::take(&mut self.next);
            let this = &*self;
            let jobs = next
                .chunks_mut(TILE_CELLS)
                .enumerate()
                .filter(|(tile, _)| this.spread[*tile] > 0.0)
                .zip(used.iter_mut().zip(&mut broken))
                .map(|((tile, out), (used, broken))| Job {
                    tile,
                    out,
                    used: used.as_mut(),
                    broken,
                })
                .collect();
            for_each(jobs, |job| this.step(job, ground, speed, dt));
            self.next = std::mem::replace(&mut self.values, next);
        }
        if let Some((tile, _)) = self.active_tiles().zip(&broken).find(|(_, bad)| **bad) {
            return Err(FieldError::OutOfRange { tile });
        }
        Ok(FieldDay {
            substeps: substeps as u32,
            used: self.collect_used(&used),
            at_edge: self.at_edge(ground),
        })
    }

    /// Выбирает блоки, рядом с которыми есть и спорная зона, и скорость, и коэффициент каждого.
    fn choose_active(&mut self, speed: &SpeedMap) -> Result<(), FieldError> {
        let hot: Vec<bool> = self
            .values
            .chunks(TILE_CELLS)
            .map(|tile| tile.iter().any(|c| 1.0 - c * c >= CUTOFF))
            .collect();
        let near: Vec<bool> = (0..hot.len())
            .map(|tile| self.around(tile).any(|tile| hot[tile]))
            .collect();
        let mut fastest = vec![0.0; hot.len()];
        for tile in (0..hot.len()).filter(|tile| near[*tile]) {
            for km_per_day in speed.tile(tile).into_iter().flatten() {
                if !within(*km_per_day, MAX_LINE_SPEED) {
                    let km_per_day = *km_per_day;
                    return Err(FieldError::TooFast { km_per_day });
                }
                fastest[tile] = km_per_day.abs().max(fastest[tile]);
            }
        }
        for tile in 0..hot.len() {
            let around = self.around(tile).map(|tile| fastest[tile]);
            let fastest = around.fold(0.0, f64::max);
            let spread = if near[tile] && fastest > 0.0 {
                (fastest * W).max(MIN_SPREAD)
            } else {
                0.0
            };
            if self.spread[tile] > 0.0 && spread == 0.0 {
                let cells = tile * TILE_CELLS..(tile + 1) * TILE_CELLS;
                self.next[cells.clone()].copy_from_slice(&self.values[cells]);
            }
            self.spread[tile] = spread;
        }
        Ok(())
    }

    fn active_tiles(&self) -> impl Iterator<Item = usize> {
        (0..self.spread.len()).filter(|tile| self.spread[*tile] > 0.0)
    }

    /// Блок и до восьми его соседей.
    fn around(&self, tile: usize) -> impl Iterator<Item = usize> {
        let (x, y) = (tile % self.tiles_x(), tile / self.tiles_x());
        let rows = y.saturating_sub(1)..=(y + 1).min(self.tiles_y() - 1);
        let columns = x.saturating_sub(1)..=(x + 1).min(self.tiles_x() - 1);
        let width = self.tiles_x();
        rows.flat_map(move |y| columns.clone().map(move |x| y * width + x))
    }

    fn window(&self, ground: &Ground, tile: usize) -> Window {
        let mut window = Window {
            c: [CLOSED; P * P],
            open: [false; P * P],
        };
        let (tx, ty) = (tile % self.tiles_x(), tile / self.tiles_x());
        // Откуда у соседа брать клетки и куда их класть: (сдвиг блока, первая клетка, место, длина).
        let sides = [(0, TILE - 1, 0, 1), (1, 0, 1, TILE), (2, 0, TILE + 1, 1)];
        for (dy, from_y, to_y, rows) in sides {
            for (dx, from_x, to_x, columns) in sides {
                let (x, y) = (tx + dx, ty + dy);
                if x == 0 || y == 0 || x > self.tiles_x() || y > self.tiles_y() {
                    continue;
                }
                let neighbour = (y - 1) * self.tiles_x() + x - 1;
                let values = &self.values[neighbour * TILE_CELLS..];
                let open = ground.open_tile(neighbour);
                for row in 0..rows {
                    let from = (from_y + row) * TILE + from_x;
                    let to = (to_y + row) * P + to_x;
                    window.c[to..to + columns].copy_from_slice(&values[from..from + columns]);
                    window.open[to..to + columns].copy_from_slice(&open[from..from + columns]);
                }
            }
        }
        window
    }

    fn step(&self, job: Job<'_>, ground: &Ground, speed: &SpeedMap, dt: f64) {
        let window = self.window(ground, job.tile);
        let mut q = [0.0; P * P];
        for (q, c) in q.iter_mut().zip(&window.c) {
            *q = 1.0 - c * c;
        }
        let (mut east, mut north) = ([0.0; (TILE + 1) * TILE], [0.0; (TILE + 1) * TILE]);
        if window.open.iter().all(|open| *open) {
            window.flows::<false>(&q, &mut east, &mut north);
        } else {
            window.flows::<true>(&q, &mut east, &mut north);
        }
        self.scale(job.tile, &mut east, &mut north);

        for y in 0..TILE {
            let c = &window.c[(y + 1) * P + 1..][..TILE];
            let flow = &east[y * (TILE + 1)..][..TILE + 1];
            let (below, above) = (&north[y * TILE..][..TILE], &north[(y + 1) * TILE..][..TILE]);
            let out = &mut job.out[y * TILE..][..TILE];
            for x in 0..TILE {
                out[x] = c[x] + dt * ((flow[x + 1] - flow[x]) + (above[x] - below[x]));
            }
        }
        if let Some(used) = job.used {
            self.push(job.tile, &window, &q, ground, speed, dt, job.out, used);
        }
        for value in &mut *job.out {
            *job.broken |= !within(*value, 1.0 + ROUNDING);
            *value = value.clamp(-1.0, 1.0);
        }
    }

    /// Умножает потоки на коэффициент блока. На общем крае двух блоков берётся меньший из двух
    /// коэффициентов, чтобы оба посчитали один и тот же поток. Через край карты и край блока,
    /// который сегодня не считается, потока нет.
    fn scale(&self, tile: usize, east: &mut [f64], north: &mut [f64]) {
        let (x, y) = (tile % self.tiles_x(), tile / self.tiles_x());
        let own = self.spread[tile];
        let shared = |inside: bool, tile: usize| {
            if inside {
                own.min(self.spread[tile])
            } else {
                0.0
            }
        };
        let left = shared(x > 0, tile.wrapping_sub(1));
        let right = shared(x + 1 < self.tiles_x(), tile + 1);
        for row in east.as_chunks_mut::<{ TILE + 1 }>().0 {
            row[0] *= left;
            row[1..TILE].iter_mut().for_each(|flow| *flow *= own);
            row[TILE] *= right;
        }
        let below = shared(y > 0, tile.wrapping_sub(self.tiles_x()));
        let above = shared(y + 1 < self.tiles_y(), tile + self.tiles_x());
        for (y, row) in north.as_chunks_mut::<TILE>().0.iter_mut().enumerate() {
            let spread = match y {
                0 => below,
                TILE => above,
                _ => own,
            };
            row.iter_mut().for_each(|flow| *flow *= spread);
        }
    }

    /// Двигает линию: каждая спорная клетка меняется со скоростью, взятой у линии.
    #[allow(clippy::too_many_arguments)]
    fn push(
        &self,
        tile: usize,
        window: &Window,
        q: &[f64; P * P],
        ground: &Ground,
        speed: &SpeedMap,
        dt: f64,
        out: &mut [f64],
        used: &mut [f64],
    ) {
        let (left, bottom) = (tile % self.tiles_x() * TILE, tile / self.tiles_x() * TILE);
        for y in 0..TILE {
            for x in 0..TILE {
                let i = (y + 1) * P + x + 1;
                if q[i] < CUTOFF {
                    continue;
                }
                let own = (left + x, bottom + y);
                let share = dt * q[i] / W;
                let mut take = |place: (usize, usize), km_per_day: f64| {
                    out[y * TILE + x] += share * km_per_day;
                    let (wide_x, wide_y) = (place.0 + REACH - left, place.1 + REACH - bottom);
                    used[wide_y * WIDE + wide_x] += share / 2.0;
                };
                let Some((line, normal)) = window.line_from(i, own) else {
                    let km_per_day = speed.get(self.cell(own));
                    if km_per_day != 0.0 {
                        take(own, km_per_day);
                    }
                    continue;
                };
                // Перед линией, если наступает «плюс», лежит сторона «минус», и наоборот.
                for side in [-1.0, 1.0] {
                    let point = (line.0 + side * normal.0, line.1 + side * normal.1);
                    let place = self
                        .place_at(point)
                        .filter(|place| ground.is_open(self.cell(*place)))
                        .unwrap_or(own);
                    let km_per_day = speed.get(self.cell(place));
                    if km_per_day * side < 0.0 {
                        take(place, km_per_day);
                    }
                }
            }
        }
    }

    fn cell(&self, (x, y): (usize, usize)) -> CellId {
        self.theatre.cell(x, y)
    }

    fn tiles_x(&self) -> usize {
        usize::from(self.theatre.tiles_x)
    }

    fn tiles_y(&self) -> usize {
        usize::from(self.theatre.tiles_y)
    }

    /// Клетка, в которую попадает точка: центр клетки имеет целые координаты.
    fn place_at(&self, (x, y): (f64, f64)) -> Option<(usize, usize)> {
        let index = |value: f64, cells: usize| {
            let place = (value + 0.5).floor();
            (place >= 0.0 && place < cells as f64).then_some(place as usize)
        };
        let (width, height) = (self.theatre.width(), self.theatre.height());
        Some((index(x, width)?, index(y, height)?))
    }

    fn collect_used(&self, local: &[Option<Box<[f64]>>]) -> UsedSpeed {
        let mut used = UsedSpeed::new(self.tiles());
        for (tile, local) in self.active_tiles().zip(local) {
            let (left, bottom) = (tile % self.tiles_x() * TILE, tile / self.tiles_x() * TILE);
            for (index, area) in local.iter().flat_map(|local| local.iter().enumerate()) {
                if *area != 0.0 {
                    let place = (left + index % WIDE - REACH, bottom + index / WIDE - REACH);
                    used.add(self.cell(place), *area);
                }
            }
        }
        used
    }

    fn at_edge(&self, ground: &Ground) -> bool {
        let (width, height) = (self.theatre.width(), self.theatre.height());
        let rows = (0..height).flat_map(|y| [(0, y), (width - 1, y)]);
        let columns = (0..width).flat_map(|x| [(x, 0), (x, height - 1)]);
        rows.chain(columns).any(|place| {
            let cell = self.cell(place);
            ground.is_open(cell) && self.at(cell).abs() < 0.5
        })
    }

    /// Картина для истории и показа. Закрытые клетки в ней отмечены.
    pub fn picture(&self, ground: &Ground) -> Picture {
        let tiles = map(self.tiles(), |tile| {
            let values = ground.open_tile(tile).iter().zip(self.tile(tile));
            let bytes = values.map(|(open, c)| Picture::byte(open.then_some(*c)));
            bytes.collect::<Vec<u8>>()
        });
        Picture::new(self.theatre, tiles.concat())
    }

    /// Точное состояние для продолжения расчёта.
    ///
    /// Однородный блок занимает одно число. В остальных байты чисел разложены по старшинству:
    /// соседние клетки похожи старшими байтами, и такой порядок сжимается лучше.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(self.theatre.tiles_x.to_le_bytes());
        bytes.extend(self.theatre.tiles_y.to_le_bytes());
        for tile in self.values.chunks(TILE_CELLS) {
            let even = tile.iter().all(|c| c.to_bits() == tile[0].to_bits());
            let values = if even { &tile[..1] } else { tile };
            bytes.push(u8::from(!even));
            for byte in 0..8 {
                bytes.extend(values.iter().map(|c| c.to_le_bytes()[byte]));
            }
        }
        bytes
    }

    pub fn decode(grid: &Grid, bytes: &[u8]) -> Result<Self, String> {
        let mut rest = bytes;
        let mut take = |count: usize| {
            let (head, tail) = rest
                .split_at_checked(count)
                .ok_or("поле контроля обрывается")?;
            rest = tail;
            Ok::<_, String>(head)
        };
        let size = take(4)?;
        let size = [size[0], size[1], size[2], size[3]];
        let theatre = grid.theatre();
        let expected = [theatre.tiles_x, theatre.tiles_y].map(u16::to_le_bytes);
        if size != [expected[0], expected[1]].concat()[..] {
            return Err("размер поля не совпадает с картой".to_owned());
        }
        let mut values = Vec::with_capacity(theatre.cells());
        for _ in 0..theatre.tiles() {
            let count = match take(1)?[0] {
                0 => 1,
                1 => TILE_CELLS,
                other => return Err(format!("неизвестный вид блока {other}")),
            };
            let planes = take(count * 8)?;
            let first = values.len();
            values.extend((0..count).map(|index| {
                f64::from_le_bytes(std::array::from_fn(|byte| planes[byte * count + index]))
            }));
            if !values[first..].iter().all(|c| within(*c, 1.0)) {
                return Err("значение поля вне [−1, 1]".to_owned());
            }
            values.resize(first + TILE_CELLS, values[first]);
        }
        if !rest.is_empty() {
            return Err("после поля контроля остались лишние данные".to_owned());
        }
        Ok(Self::from_values(grid, values))
    }
}

impl Window {
    /// Потоки через восточные и северные края клеток при коэффициенте 1 км²/день. Нулевой столбец и
    /// ряд — края блока.
    ///
    /// Общий край двух блоков считается дважды по одной формуле и одним клеткам, поэтому потоки
    /// совпадают до бита и площадь не теряется.
    fn flows<const MASKED: bool>(
        &self,
        q: &[f64; P * P],
        east: &mut [f64; (TILE + 1) * TILE],
        north: &mut [f64; (TILE + 1) * TILE],
    ) {
        for y in 0..TILE {
            let row = (y + 1) * P;
            let out = &mut east[y * (TILE + 1)..][..TILE + 1];
            for (x, out) in out.iter_mut().enumerate() {
                let i = row + x;
                *out = self.flow::<MASKED>(q, i, i + 1, P);
            }
        }
        for y in 0..TILE + 1 {
            let row = y * P + 1;
            let out = &mut north[y * TILE..][..TILE];
            for (x, out) in out.iter_mut().enumerate() {
                let i = row + x;
                *out = self.flow::<MASKED>(q, i, i + P, 1);
            }
        }
    }

    /// Поток между соседними клетками `a` и `b`: выравнивание минус сжатие, которое держит ширину
    /// спорной зоны. `side` — шаг поперёк потока.
    #[inline(always)]
    fn flow<const MASKED: bool>(&self, q: &[f64; P * P], a: usize, b: usize, side: usize) -> f64 {
        let c = &self.c;
        if MASKED && !(self.open[a] && self.open[b]) {
            return 0.0;
        }
        // Закрытый сосед сбоку заменяется своей клеткой: берег не тянет линию вдоль себя.
        let beside = |own: usize, index: usize| {
            if MASKED && !self.open[index] {
                c[own]
            } else {
                c[index]
            }
        };
        let along = c[b] - c[a];
        let across = 0.25
            * ((beside(a, a + side) + beside(b, b + side))
                - (beside(a, a - side) + beside(b, b - side)));
        let slope = (along * along + across * across).sqrt() + 1e-12;
        along - (q[a] + q[b]) * (0.5 / W) * along / slope
    }

    /// Ближайшая к клетке точка линии и единичная нормаль в сторону «плюс».
    ///
    /// `None`, если поле вокруг клетки плоское и направления к линии нет.
    fn line_from(&self, i: usize, (x, y): (usize, usize)) -> Option<((f64, f64), (f64, f64))> {
        let c = self.c[i];
        let near = |index: usize| if self.open[index] { self.c[index] } else { c };
        let dx = 0.5 * (near(i + 1) - near(i - 1));
        let dy = 0.5 * (near(i + P) - near(i - P));
        let slope = (dx * dx + dy * dy).sqrt();
        if slope <= 1e-9 {
            return None;
        }
        let normal = (dx / slope, dy / slope);
        let distance = 0.5 * W * libm::log((1.0 + c) / (1.0 - c));
        let line = (
            x as f64 - distance * normal.0,
            y as f64 - distance * normal.1,
        );
        Some((line, normal))
    }
}

/// Для NaN ответ тоже «нет».
fn within(value: f64, limit: f64) -> bool {
    value.abs() <= limit
}
