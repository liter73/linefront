"""Суша стран и областей. Общие границы соседей совпадают точка в точку."""

import numpy as np
import pyarrow.compute as pc
import shapely

from sources import Sources, russian
from theatre import DEGREES, FRAME, km2, project

# Порядок важен: спорная клетка достаётся первой стране списка.
STATES = {
    "UA": "ukraine", "RU": "russia", "BY": "belarus", "MD": "moldova", "PL": "poland",
    "RO": "romania", "SK": "slovakia", "HU": "hungary", "LT": "lithuania", "LV": "latvia",
    "BG": "bulgaria", "RS": "serbia", "GE": "georgia",
}
# Страны, для которых на карте есть области.
DIVIDED = ("UA", "RU", "BY")
SMOOTH = 300.0
SMALLEST_ISLAND = 2.0
MARGIN = 20_000.0


class Borders:
    def __init__(self, states: dict, regions: list):
        # Ключ страны → фигура; в `regions` тройки «ключ страны, название, фигура».
        self.states, self.regions = states, regions

    def state_at(self, point):
        """Страна, в которой лежит точка, или ближайшая к ней не дальше 5 км."""
        far = shapely.distance(list(self.states.values()), point)
        return list(self.states)[far.argmin()] if far.min() < 5000 else None

    def features(self):
        for state, shape in self.states.items():
            yield {"kind": "state", "state": state}, shape
        for state, name, shape in self.regions:
            yield {"kind": "region", "state": state, "name": name}, shape


def borders(sources: Sources) -> Borders:
    only = pc.field("subtype").isin(["country", "region"]) & (pc.field("class") == "land")
    columns = ["subtype", "country", "region", "names", "geometry"]
    rows = sources.overture("areas", "divisions", "division_area", columns, only).to_pylist()
    window = shapely.box(DEGREES[0] - 2, DEGREES[1] - 2, DEGREES[2] + 2, DEGREES[3] + 2)
    wide = FRAME.buffer(MARGIN, join_style="mitre")

    units = []
    for row in rows:
        divided = row["country"] in DIVIDED
        if row["country"] not in STATES or divided != (row["subtype"] == "region"):
            continue
        shape = shapely.make_valid(shapely.from_wkb(row["geometry"]) & window)
        shape = project(shapely.segmentize(shape, 0.1)) & wide
        if not shape.is_empty:
            units.append((row["country"], russian(row["names"]) if divided else None, shape))

    # Крым и Донбасс источник отдаёт обеим странам. Границы карты международно признанные.
    ukraine = shapely.union_all([shape for country, _, shape in units if country == "UA"])
    units = [
        (country, name, shape - ukraine if country == "RU" else shape)
        for country, name, shape in units
        if country != "RU" or km2(shape & ukraine) < 0.5 * km2(shape)
    ]
    units.sort(key=lambda unit: (list(STATES).index(unit[0]), unit[1] or ""))
    joined = _joined([shape for _, _, shape in units])
    kept = [i for i, shape in enumerate(joined) if not shape.is_empty]
    units = [units[i] for i in kept]
    shapes = shapely.coverage_simplify([joined[i] for i in kept], SMOOTH)
    shapes = _without_islets(shapes)

    states, regions = {}, []
    for code, state in STATES.items():
        own = [(name, shape) for (country, name, _), shape in zip(units, shapes) if country == code]
        if own:
            states[state] = shapely.union_all([shape for _, shape in own])
            regions += [(state, name, shape) for name, shape in own if name and not shape.is_empty]
    return Borders(states, regions)


def _joined(shapes):
    """Убирает щели и наложения между соседями: каждый кусок плоскости получает одного хозяина."""
    lines = shapely.node(shapely.union_all([shape.boundary for shape in shapes]))
    faces = shapely.get_parts(shapely.polygonize([lines]))
    inside = shapely.point_on_surface(faces)
    tree = shapely.STRtree(shapes)
    face, owner = tree.query(inside, predicate="intersects")
    owners = np.full(len(faces), -1)
    # Если хозяев несколько, остаётся первый по списку.
    order = np.lexsort((owner, face))
    first = np.unique(face[order], return_index=True)[1]
    owners[face[order][first]] = owner[order][first]
    return np.array([shapely.union_all(faces[owners == i]) for i in range(len(shapes))])


def _without_islets(shapes):
    """Убирает мелкие островки. Кусочек, который касается соседа, остаётся: иначе вышла бы дыра."""
    tree = shapely.STRtree(shapes)
    kept = []
    for i, shape in enumerate(shapes):
        parts = shapely.get_parts(shape)
        near = [(tree.query(part, predicate="intersects") != i).any() for part in parts]
        large = [km2(part) >= SMALLEST_ISLAND for part in parts]
        kept.append(shapely.MultiPolygon([part for part, a, b in zip(parts, near, large) if a or b]))
    return kept
