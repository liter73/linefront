//! Ровная местность для проверок поля: клетки задаются столбцом и рядом от юго-западного угла.
#![allow(dead_code)]

use lf_core::geo::{CELL_M, CellId, GeoPoint, MapPoint, TILE, Theatre};
use lf_core::id::Id;
use lf_spatial::{ControlField, FieldDay, Grid, Ground, SpeedMap};

pub const W: f64 = 3.0;

pub struct Plain {
    pub grid: Grid,
    pub ground: Ground,
    pub speed: SpeedMap,
    pub field: ControlField,
    /// Сумма вкладов скорости с начала, км².
    pub gained: f64,
}

pub fn grid(tiles_x: u16, tiles_y: u16) -> Grid {
    Grid::new(Theatre {
        center: GeoPoint::from_degrees(48.75, 33.5).unwrap(),
        tiles_x,
        tiles_y,
    })
}

/// Столбец и ряд клетки как числа.
pub fn place(grid: &Grid, cell: CellId) -> (f64, f64) {
    let center = grid.cell_center(cell);
    let theatre = grid.theatre();
    let index =
        |meters: f64, tiles: u16| meters / CELL_M + f64::from(tiles) * TILE as f64 / 2.0 - 0.5;
    (
        index(center.x, theatre.tiles_x),
        index(center.y, theatre.tiles_y),
    )
}

pub fn cell(grid: &Grid, x: usize, y: usize) -> CellId {
    let theatre = grid.theatre();
    let meters = |place: usize, tiles: u16| {
        (place as f64 + 0.5 - f64::from(tiles) * TILE as f64 / 2.0) * CELL_M
    };
    let point = MapPoint {
        x: meters(x, theatre.tiles_x),
        y: meters(y, theatre.tiles_y),
    };
    grid.cell_at(point).unwrap()
}

/// Профиль поля на расстоянии `distance` км от линии внутрь стороны «плюс».
pub fn profile(distance: f64) -> f64 {
    libm::tanh(distance / W)
}

impl Plain {
    /// `inside` даёт расстояние в км до линии, положительное на стороне «плюс».
    pub fn new(tiles_x: u16, tiles_y: u16, inside: impl Fn(f64, f64) -> f64) -> Self {
        Self::with_ground(tiles_x, tiles_y, |_, _| true, inside)
    }

    pub fn with_ground(
        tiles_x: u16,
        tiles_y: u16,
        open: impl Fn(f64, f64) -> bool,
        inside: impl Fn(f64, f64) -> f64,
    ) -> Self {
        let grid = grid(tiles_x, tiles_y);
        let mut ground = Ground::closed(grid.cells());
        for index in 0..grid.cells() {
            let id = CellId::from_index(index);
            let (x, y) = place(&grid, id);
            if open(x, y) {
                ground.open(id, None);
            }
        }
        let field = ControlField::new(&grid, &ground, |id| {
            let (x, y) = place(&grid, id);
            profile(inside(x, y))
        });
        let speed = SpeedMap::new(&grid);
        Self {
            grid,
            ground,
            speed,
            field,
            gained: 0.0,
        }
    }

    pub fn push(mut self, speed: impl Fn(f64, f64) -> f64) -> Self {
        self.set_speed(speed);
        self
    }

    pub fn set_speed(&mut self, speed: impl Fn(f64, f64) -> f64) {
        self.speed = SpeedMap::new(&self.grid);
        for index in 0..self.grid.cells() {
            let id = CellId::from_index(index);
            let (x, y) = place(&self.grid, id);
            self.speed.add(id, speed(x, y));
        }
    }

    pub fn day(&mut self) -> FieldDay {
        let day = self.field.day(&self.ground, &self.speed).unwrap();
        self.gained += day.used.share(|id| self.speed.get(id));
        day
    }

    pub fn run(&mut self, days: usize) {
        for _ in 0..days {
            self.day();
        }
        self.check_range();
    }

    pub fn check_range(&self) {
        for (id, value) in self.values() {
            assert!((-1.0..=1.0).contains(&value), "{id:?}: {value}");
        }
    }

    pub fn values(&self) -> impl Iterator<Item = (CellId, f64)> {
        (0..self.grid.cells())
            .map(CellId::from_index)
            .filter(|id| self.ground.is_open(*id))
            .map(|id| (id, self.field.at(id)))
    }

    pub fn at(&self, x: usize, y: usize) -> f64 {
        self.field.at(cell(&self.grid, x, y))
    }

    pub fn sum(&self) -> f64 {
        self.values().map(|(_, value)| value).sum()
    }

    /// Площадь стороны «плюс», км².
    pub fn area(&self) -> f64 {
        self.values().map(|(_, value)| (1.0 + value) / 2.0).sum()
    }

    /// Где линия пересекает ряд `y`, если идти от столбца `from` на восток.
    pub fn line(&self, y: usize, from: usize) -> f64 {
        let width = usize::from(self.grid.theatre().tiles_x) * TILE;
        for x in from..width - 1 {
            let (a, b) = (self.at(x, y), self.at(x + 1, y));
            if (a >= 0.0) != (b >= 0.0) {
                return x as f64 + a / (a - b);
            }
        }
        panic!("в ряду {y} нет линии");
    }

    /// Расстояние от точки до линии по лучу с углом `degrees`.
    pub fn ray(&self, x0: f64, y0: f64, degrees: f64) -> f64 {
        let angle = degrees.to_radians();
        let (dx, dy) = (libm::cos(angle), libm::sin(angle));
        let value = |r: f64| {
            let (x, y) = (x0 + r * dx, y0 + r * dy);
            let (xi, yi) = (x.floor(), y.floor());
            let (u, v) = (x - xi, y - yi);
            let (xi, yi) = (xi as usize, yi as usize);
            (self.at(xi, yi) * (1.0 - u) + self.at(xi + 1, yi) * u) * (1.0 - v)
                + (self.at(xi, yi + 1) * (1.0 - u) + self.at(xi + 1, yi + 1) * u) * v
        };
        let step = 0.05;
        let mut r = 0.0;
        while value(r + step) >= 0.0 {
            r += step;
        }
        let (a, b) = (value(r), value(r + step));
        r + step * a / (a - b)
    }
}
