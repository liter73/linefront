"""Железные дороги и автодороги, которые были на месте в феврале 2022 года."""

import numpy as np
import pyarrow.compute as pc
import shapely

from sources import Sources, shapes_of
from theatre import FRAME, project

# Во сколько раз километр по дороге этого вида дороже километра по шоссе: примерно как время в пути.
ROADS = {"motorway": 1.0, "trunk": 1.0, "primary": 1.15, "secondary": 1.4}
GONE = {"is_abandoned", "is_under_construction"}

# Построена в 2023–2024 годах и открыта позже: дорога от Кальмиусского к линии Мариуполь — Волноваха.
# https://en.cfts.org.ua/news/russian_occupiers_launch_completed_railroad_from_rostov_on_don_to_mariupol
LATER = [
    (37.683, 47.372), (37.78, 47.41), (37.84, 47.41), (37.87, 47.43), (37.95, 47.445), (37.98, 47.465),
    (38.02, 47.505), (38.05, 47.545), (38.08, 47.585), (38.12, 47.595), (38.16, 47.635), (38.228, 47.698),
]
# До ноября 2022 года рельсы и шоссе шли по плотине Каховской ГЭС, в данных 2026 года их там нет.
# https://en.wikipedia.org/wiki/Kakhovka_Dam
DAM = [(33.3674, 46.7811), (33.3677, 46.7803), (33.3740, 46.7743)]


def rail(sources: Sources, ukraine) -> np.ndarray:
    """Пути обычной ширины. Закрытые пути Украины входят: до войны поезда по ним ходили."""
    only = (pc.field("subtype") == "rail") & pc.field("class").isin(["standard_gauge", "unknown"])
    table = sources.overture("rail", "transportation", "segment", ["class", "rail_flags", "geometry"], only)
    flags = [
        {value for flag in row or [] for value in flag["values"] or []}
        for row in table["rail_flags"].to_pylist()
    ]
    shapes = shapes_of(table)
    disused = np.array(["is_disused" in values for values in flags])
    gone = np.array([bool(GONE & values) for values in flags])
    later = project(shapely.LineString(LATER)).buffer(2000)
    kept = ~gone & (~disused | shapely.intersects(ukraine, shapes)) & ~shapely.within(shapes, later)
    return _inside(np.append(shapes[kept], project(shapely.LineString(DAM))))[0]


def road(sources: Sources):
    """Автодороги и цена километра по каждой из них."""
    only = (pc.field("subtype") == "road") & pc.field("class").isin(list(ROADS))
    table = sources.overture("road", "transportation", "segment", ["class", "geometry"], only)
    shapes = shapes_of(table)
    cost = np.array([ROADS[kind] for kind in table["class"].to_pylist()])
    return _inside(np.append(shapes, project(shapely.LineString(DAM))), np.append(cost, ROADS["primary"]))


def _inside(shapes, *more):
    """Обрезает линии по краю карты. Остальные столбцы отбираются вместе с ними."""
    seen = shapely.intersects(FRAME, shapes)
    cut = shapely.intersection(FRAME, shapes[seen])
    lines = shapely.length(cut) > 0
    return cut[lines], *(column[seen][lines] for column in more)
