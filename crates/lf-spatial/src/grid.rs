//! Проекция театра и его клетки.
//!
//! Равновеликая азимутальная проекция Ламберта для эллипсоида WGS 84: площадь клетки на карте
//! равна площади на местности. Формулы: J. P. Snyder, Map Projections, USGS, 1987, раздел 24.

use lf_core::geo::{CELL_M, CellId, GeoPoint, MapPoint, TILE, TILE_CELLS, Theatre};
use lf_core::id::Id;

/// Большая полуось и сжатие WGS 84.
const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const E2: f64 = F * (2.0 - F);

#[derive(Debug, Clone)]
pub struct Grid {
    theatre: Theatre,
    /// Эксцентриситет.
    e: f64,
    /// Значение `q` на полюсе.
    q_pole: f64,
    /// Радиус сферы той же площади.
    radius: f64,
    /// Поправка масштаба, из-за которой центр карты не искажён.
    d: f64,
    sin_beta0: f64,
    cos_beta0: f64,
}

impl Grid {
    pub fn new(theatre: Theatre) -> Self {
        let e = E2.sqrt();
        let q_pole = q(1.0, e);
        let radius = A * (q_pole / 2.0).sqrt();
        let lat0 = theatre.center.lat().to_radians();
        let sin0 = libm::sin(lat0);
        let sin_beta0 = q(sin0, e) / q_pole;
        let cos_beta0 = (1.0 - sin_beta0 * sin_beta0).sqrt();
        let d = A * libm::cos(lat0) / ((1.0 - E2 * sin0 * sin0).sqrt() * radius * cos_beta0);
        Self {
            theatre,
            e,
            q_pole,
            radius,
            d,
            sin_beta0,
            cos_beta0,
        }
    }

    pub fn theatre(&self) -> Theatre {
        self.theatre
    }

    pub fn tiles(&self) -> usize {
        self.tiles_x() * self.tiles_y()
    }

    pub fn cells(&self) -> usize {
        self.tiles() * TILE_CELLS
    }

    pub fn project(&self, point: GeoPoint) -> MapPoint {
        let turn = (point.lon() - self.theatre.center.lon()).to_radians();
        let (sin_turn, cos_turn) = (libm::sin(turn), libm::cos(turn));
        let sin_beta = q(libm::sin(point.lat().to_radians()), self.e) / self.q_pole;
        let cos_beta = (1.0 - sin_beta * sin_beta).max(0.0).sqrt();
        let spread = 1.0 + self.sin_beta0 * sin_beta + self.cos_beta0 * cos_beta * cos_turn;
        let b = self.radius * (2.0 / spread).sqrt();
        MapPoint {
            x: b * self.d * cos_beta * sin_turn,
            y: b / self.d * (self.cos_beta0 * sin_beta - self.sin_beta0 * cos_beta * cos_turn),
        }
    }

    pub fn unproject(&self, point: MapPoint) -> GeoPoint {
        let (x, y) = (point.x / self.d, point.y * self.d);
        let rho = (x * x + y * y).sqrt();
        if rho == 0.0 {
            return self.theatre.center;
        }
        let angle = 2.0 * libm::asin((rho / (2.0 * self.radius)).min(1.0));
        let (sin, cos) = (libm::sin(angle), libm::cos(angle));
        let beta = libm::asin(cos * self.sin_beta0 + y * sin * self.cos_beta0 / rho);
        let turn = libm::atan2(
            x * sin,
            rho * self.cos_beta0 * cos - y * self.sin_beta0 * sin,
        );
        let (e4, e6) = (E2 * E2, E2 * E2 * E2);
        let lat = beta
            + (E2 / 3.0 + 31.0 * e4 / 180.0 + 517.0 * e6 / 5040.0) * libm::sin(2.0 * beta)
            + (23.0 * e4 / 360.0 + 251.0 * e6 / 3780.0) * libm::sin(4.0 * beta)
            + (761.0 * e6 / 45360.0) * libm::sin(6.0 * beta);
        let whole = |radians: f64| (radians.to_degrees() * 1e7).round() as i32;
        GeoPoint {
            lat_e7: whole(lat),
            lon_e7: self.theatre.center.lon_e7 + whole(turn),
        }
    }

    pub fn cell_at(&self, point: MapPoint) -> Option<CellId> {
        let index = |value: f64, tiles: usize| {
            let cells = tiles * TILE;
            let place = (value / CELL_M + cells as f64 / 2.0).floor();
            (place >= 0.0 && place < cells as f64).then_some(place as usize)
        };
        let x = index(point.x, self.tiles_x())?;
        let y = index(point.y, self.tiles_y())?;
        Some(self.cell(x, y))
    }

    pub fn cell_center(&self, cell: CellId) -> MapPoint {
        let (x, y) = self.place(cell);
        let meters = |place: usize, tiles: usize| {
            (place as f64 + 0.5 - (tiles * TILE) as f64 / 2.0) * CELL_M
        };
        MapPoint {
            x: meters(x, self.tiles_x()),
            y: meters(y, self.tiles_y()),
        }
    }

    pub(crate) fn tiles_x(&self) -> usize {
        usize::from(self.theatre.tiles_x)
    }

    pub(crate) fn tiles_y(&self) -> usize {
        usize::from(self.theatre.tiles_y)
    }

    /// Клеток с запада на восток.
    pub(crate) fn width(&self) -> usize {
        self.tiles_x() * TILE
    }

    /// Клеток с юга на север.
    pub(crate) fn height(&self) -> usize {
        self.tiles_y() * TILE
    }

    /// Клетка по столбцу и ряду, считая с юго-западного угла карты.
    pub(crate) fn cell(&self, x: usize, y: usize) -> CellId {
        let tile = y / TILE * self.tiles_x() + x / TILE;
        CellId::from_index(tile * TILE_CELLS + y % TILE * TILE + x % TILE)
    }

    /// Столбец и ряд клетки.
    pub(crate) fn place(&self, cell: CellId) -> (usize, usize) {
        let (tile, inner) = (cell.index() / TILE_CELLS, cell.index() % TILE_CELLS);
        (
            tile % self.tiles_x() * TILE + inner % TILE,
            tile / self.tiles_x() * TILE + inner / TILE,
        )
    }
}

/// Функция `q` из формул Снайдера: пропорциональна площади пояса от экватора до широты.
fn q(sin: f64, e: f64) -> f64 {
    let es = e * sin;
    (1.0 - E2) * (sin / (1.0 - es * es) - libm::log((1.0 - es) / (1.0 + es)) / (2.0 * e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(lat: f64, lon: f64) -> Grid {
        Grid::new(Theatre {
            center: GeoPoint::from_degrees(lat, lon).unwrap(),
            tiles_x: 28,
            tiles_y: 22,
        })
    }

    fn near(point: MapPoint, x: f64, y: f64) {
        let gap = (point.x - x).abs().max((point.y - y).abs());
        assert!(gap < 0.01, "{point:?} вместо {x}, {y}");
    }

    /// Пример из EPSG Guidance Note 7-2 для ETRS89-LAEA Europe без сдвига начала координат.
    #[test]
    fn laea_matches_published_example() {
        let point = GeoPoint::from_degrees(50.0, 5.0).unwrap();
        near(grid(52.0, 10.0).project(point), -358_200.55, -210_281.15);
    }

    /// Эталон посчитан библиотекой PROJ через pyproj.
    #[test]
    fn projection_matches_pyproj() {
        let grid = grid(48.75, 33.5);
        for (lat, lon, x, y) in [
            (50.45, 30.5234, -211_376.219, 193_210.094),
            (44.6054, 33.522, 1_747.498, -460_650.326),
            (48.574, 39.3078, 428_085.962, -3_304.24),
            (48.6208, 22.2879, -823_074.394, 46_166.624),
            (53.9023, 27.5619, -390_246.486, 588_468.279),
            (48.708, 44.5133, 807_207.301, 53_656.977),
        ] {
            let point = GeoPoint::from_degrees(lat, lon).unwrap();
            near(grid.project(point), x, y);
            let back = grid.unproject(grid.project(point));
            let gap = (back.lat_e7 - point.lat_e7)
                .abs()
                .max((back.lon_e7 - point.lon_e7).abs());
            assert!(gap <= 1, "{point:?} вернулась как {back:?}");
        }
        near(grid.project(grid.theatre().center), 0.0, 0.0);
        assert_eq!(
            grid.unproject(MapPoint { x: 0.0, y: 0.0 }),
            grid.theatre().center
        );
    }

    /// Площадь на карте равна площади на эллипсоиде.
    #[test]
    fn equal_area() {
        let grid = grid(48.75, 33.5);
        let (a, f) = (6_378_137.0, 1.0 / 298.257_223_563);
        let e2 = f * (2.0 - f);
        let step = 0.01;
        for (lat, lon) in [
            (48.75, 33.5),
            (44.5, 22.0),
            (52.5, 45.0),
            (43.0, 33.5),
            (54.8, 33.5),
            (48.0, 38.0),
        ] {
            let at = |dlat: f64, dlon: f64| {
                grid.project(GeoPoint::from_degrees(lat + dlat, lon + dlon).unwrap())
            };
            let (n, s, e, w) = (at(step, 0.0), at(-step, 0.0), at(0.0, step), at(0.0, -step));
            let map = (e.x - w.x) * (n.y - s.y) - (e.y - w.y) * (n.x - s.x);
            let sin = libm::sin(lat.to_radians());
            let cos = libm::cos(lat.to_radians());
            let k = 1.0 - e2 * sin * sin;
            let side = 2.0 * step.to_radians();
            let real = a * a * (1.0 - e2) * cos / (k * k) * side * side;
            assert!(
                (map / real - 1.0).abs() < 1e-6,
                "{lat}, {lon}: {}",
                map / real
            );
        }
    }

    #[test]
    fn cells_round_trip() {
        let grid = grid(48.75, 33.5);
        assert_eq!((grid.tiles(), grid.cells()), (616, 616 * 4096));
        for tile in 0..grid.tiles() {
            for inner in [0, 1, 63, 64, 2047, 4032, 4095] {
                let cell = CellId::from_index(tile * TILE_CELLS + inner);
                assert_eq!(grid.cell_at(grid.cell_center(cell)), Some(cell));
            }
        }
        // Первая клетка в юго-западном углу, следующая восточнее, следующий ряд севернее.
        let corner = grid.cell_center(CellId(0));
        assert_eq!((corner.x, corner.y), (-895_500.0, -703_500.0));
        assert_eq!(grid.cell_center(CellId(1)).x, -894_500.0);
        assert_eq!(grid.cell_center(CellId(64)).y, -702_500.0);
        assert_eq!(grid.cell_center(CellId(4096)).x, -831_500.0);
        assert_eq!(grid.cell_center(CellId(28 * 4096)).y, -639_500.0);
        for (x, y) in [
            (-896_001.0, 0.0),
            (896_000.0, 0.0),
            (0.0, -704_000.1),
            (0.0, 704_000.0),
        ] {
            assert_eq!(grid.cell_at(MapPoint { x, y }), None);
        }
    }
}
