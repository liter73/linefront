//! Перенос фигур карты на клетки.

use crate::Grid;
use lf_core::geo::{CELL_M, CellId, MapPoint};
use lf_core::id::Id;

/// Клетки, центры которых лежат внутри колец. Внутреннее кольцо вырезает дыру.
///
/// Общая граница двух фигур делит клетки между ними без щелей и повторов: место пересечения
/// с рядом клеток считается от нижнего конца отрезка, в какую бы сторону ни шёл контур.
pub fn fill(grid: &Grid, rings: &[Vec<MapPoint>]) -> Vec<CellId> {
    let theatre = grid.theatre();
    let mut crossings: Vec<Vec<f64>> = vec![Vec::new(); theatre.height()];
    for ring in rings {
        for pair in ring.windows(2) {
            let ((x0, y0), (x1, y1)) = (corner(grid, pair[0]), corner(grid, pair[1]));
            let (low, high) = if (y0, x0) < (y1, x1) {
                ((x0, y0), (x1, y1))
            } else {
                ((x1, y1), (x0, y0))
            };
            // Ряды, центр которых лежит в [low, high).
            let first = (low.1 - 0.5).ceil().max(0.0);
            let last = (high.1 - 0.5).ceil().min(theatre.height() as f64);
            let mut row = first;
            while row < last {
                let share = (row + 0.5 - low.1) / (high.1 - low.1);
                crossings[row as usize].push(low.0 + share * (high.0 - low.0));
                row += 1.0;
            }
        }
    }
    let mut cells = Vec::new();
    for (y, crossings) in crossings.iter_mut().enumerate() {
        crossings.sort_by(f64::total_cmp);
        for span in crossings.as_chunks::<2>().0 {
            let [from, to] = span.map(|x| (x - 0.5).ceil().clamp(0.0, theatre.width() as f64));
            cells.extend((from as usize..to as usize).map(|x| theatre.cell(x, y)));
        }
    }
    cells
}

/// Клетки, через которые проходит линия. Соседние в списке клетки граничат стороной, поэтому
/// обойти линию по диагонали нельзя.
pub fn trace(grid: &Grid, line: &[MapPoint]) -> Vec<CellId> {
    let theatre = grid.theatre();
    let mut cells = Vec::new();
    let mut visit = |x: f64, y: f64| {
        let inside = x >= 0.0 && y >= 0.0 && x < theatre.width() as f64;
        if inside && y < theatre.height() as f64 {
            let cell = theatre.cell(x as usize, y as usize);
            if cells.last() != Some(&cell) {
                cells.push(cell);
            }
        }
    };
    for pair in line.windows(2) {
        let ((x0, y0), (x1, y1)) = (corner(grid, pair[0]), corner(grid, pair[1]));
        let (mut x, mut y) = (x0.floor(), y0.floor());
        let (end_x, end_y) = (x1.floor(), y1.floor());
        let (step_x, step_y) = ((x1 - x0).signum(), (y1 - y0).signum());
        visit(x, y);
        while (x, y) != (end_x, end_y) {
            // Доля отрезка, на которой линия выйдет из клетки по каждой оси.
            let leave = |place: f64, end: f64, step: f64, from: f64, to: f64| {
                if place == end {
                    f64::INFINITY
                } else {
                    (place + step.max(0.0) - from) / (to - from)
                }
            };
            if leave(x, end_x, step_x, x0, x1) <= leave(y, end_y, step_y, y0, y1) {
                x += step_x;
            } else {
                y += step_y;
            }
            visit(x, y);
        }
    }
    cells
}

/// Расстояние в км от центра каждой клетки до ближайшего отрезка. Дальше `limit_km` значение
/// бесконечно.
pub fn distance(grid: &Grid, pieces: &[[MapPoint; 2]], limit_km: f64) -> Vec<f64> {
    let theatre = grid.theatre();
    let mut nearest = vec![f64::INFINITY; theatre.cells()];
    for piece in pieces {
        let [(x0, y0), (x1, y1)] = piece.map(|point| corner(grid, point));
        let (dx, dy) = (x1 - x0, y1 - y0);
        let square = dx * dx + dy * dy;
        let range = |a: f64, b: f64, cells: usize| {
            let first = (a.min(b) - limit_km).floor().clamp(0.0, cells as f64);
            let last = (a.max(b) + limit_km).ceil().clamp(0.0, cells as f64);
            first as usize..last as usize
        };
        for row in range(y0, y1, theatre.height()) {
            for column in range(x0, x1, theatre.width()) {
                let (x, y) = (column as f64 + 0.5 - x0, row as f64 + 0.5 - y0);
                let along = if square > 0.0 {
                    ((x * dx + y * dy) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (x, y) = (x - along * dx, y - along * dy);
                let far = (x * x + y * y).sqrt();
                let value = &mut nearest[theatre.cell(column, row).index()];
                if far <= limit_km && far < *value {
                    *value = far;
                }
            }
        }
    }
    nearest
}

/// Точка в клетках от юго-западного угла карты.
fn corner(grid: &Grid, point: MapPoint) -> (f64, f64) {
    let theatre = grid.theatre();
    (
        point.x / CELL_M + theatre.width() as f64 / 2.0,
        point.y / CELL_M + theatre.height() as f64 / 2.0,
    )
}
