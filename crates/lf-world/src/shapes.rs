//! Фигуры карты: границы, занятые территории, вода.

use crate::table::Geometry;
use lf_core::geo::{GeoPoint, Side};
use lf_core::id::StateId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    /// Суша государства в признанных границах. Море не принадлежит ни одной фигуре.
    State(StateId),
    /// Область. Нужна только для показа.
    Region(StateId),
    /// Территория, которую сторона держит в начале, чьей бы она ни была.
    Held(Side),
    /// Озеро или водохранилище, через которое линия не проходит.
    Lake,
    River,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub kind: ShapeKind,
    pub name: String,
    /// У площади это кольца, внешние и внутренние вместе, у реки линии.
    pub parts: Vec<Vec<GeoPoint>>,
}

/// Линии фигуры. Ошибка, если это не линия.
pub(crate) fn lines(geometry: Geometry) -> Result<Vec<Vec<GeoPoint>>, String> {
    let lines = match geometry {
        Geometry::LineString(line) => vec![line],
        Geometry::MultiLineString(lines) => lines,
        Geometry::Polygon(_) => return Err(wrong("Polygon", "LineString")),
        Geometry::MultiPolygon(_) => return Err(wrong("MultiPolygon", "LineString")),
    };
    let lines: Vec<_> = lines
        .iter()
        .map(|line| points(line))
        .collect::<Result<_, _>>()?;
    if lines.is_empty() || lines.iter().any(|line| line.len() < 2) {
        return Err("в линии меньше двух точек".to_owned());
    }
    Ok(lines)
}

/// Кольца площади. Ошибка, если это не площадь или кольцо не замкнуто.
pub(crate) fn rings(geometry: Geometry) -> Result<Vec<Vec<GeoPoint>>, String> {
    let rings = match geometry {
        Geometry::Polygon(rings) => rings,
        Geometry::MultiPolygon(polygons) => polygons.into_iter().flatten().collect(),
        Geometry::LineString(_) => return Err(wrong("LineString", "Polygon")),
        Geometry::MultiLineString(_) => return Err(wrong("MultiLineString", "Polygon")),
    };
    let rings: Vec<_> = rings
        .iter()
        .map(|ring| points(ring))
        .collect::<Result<_, _>>()?;
    let closed = |ring: &Vec<GeoPoint>| ring.len() >= 4 && ring.first() == ring.last();
    if rings.is_empty() || !rings.iter().all(closed) {
        return Err("контур не замкнут: первая и последняя точка должны совпадать".to_owned());
    }
    Ok(rings)
}

fn wrong(found: &str, needed: &str) -> String {
    format!("вид фигуры {found}, а нужен {needed}")
}

fn points(line: &[[f64; 2]]) -> Result<Vec<GeoPoint>, String> {
    line.iter()
        .map(|[lon, lat]| GeoPoint::from_degrees(*lat, *lon).map_err(|e| e.to_string()))
        .collect()
}
