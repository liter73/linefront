"""Театр: проекция, размер карты и запись фигур.

Проекция та же, что в `lf_spatial::Grid`: равновеликая азимутальная Ламберта с центром карты.
Все расчёты идут в метрах от центра, градусы появляются только при чтении и записи.
"""

import json

import numpy as np
import shapely
from pyproj import Transformer

CENTER_LAT, CENTER_LON = 49.5, 33.5
TILES_X, TILES_Y = 28, 24
CELL = 1000.0
WIDTH, HEIGHT = TILES_X * 64, TILES_Y * 64

CRS = f"+proj=laea +lat_0={CENTER_LAT} +lon_0={CENTER_LON} +datum=WGS84 +units=m"
FRAME = shapely.box(-WIDTH * CELL / 2, -HEIGHT * CELL / 2, WIDTH * CELL / 2, HEIGHT * CELL / 2)

# Прямоугольник в градусах, который накрывает театр с запасом: по нему отбираются исходные данные.
DEGREES = (19.0, 42.0, 48.0, 56.5)

_to_map = Transformer.from_crs("EPSG:4326", CRS, always_xy=True)
_to_degrees = Transformer.from_crs(CRS, "EPSG:4326", always_xy=True)


def _through(transformer, geometry):
    return shapely.transform(
        geometry, lambda xy: np.column_stack(transformer.transform(xy[:, 0], xy[:, 1]))
    )


def project(geometry):
    """Градусы → метры от центра."""
    return _through(_to_map, geometry)


def unproject(geometry):
    """Метры от центра → градусы."""
    return _through(_to_degrees, geometry)


def km2(geometry):
    return float(shapely.area(geometry)) / 1e6


# Точность записи в градусах. Это 11 м по широте.
STEP = 1e-4


def write_features(path, features):
    """Записывает фигуры в GeoJSON, по одной в строке."""
    lines = []
    for properties, geometry in features:
        geometry = unproject(geometry)
        if shapely.get_dimensions(geometry) == 2:
            # Простое округление точек может перекрутить узкие места контура.
            geometry = shapely.set_precision(geometry, STEP)
        shape = json.loads(shapely.to_geojson(geometry))
        shape["coordinates"] = _rounded(shape["coordinates"])
        feature = {"type": "Feature", "properties": properties, "geometry": shape}
        lines.append(json.dumps(feature, ensure_ascii=False, separators=(",", ":")))
    body = ",\n".join(lines)
    text = '{"type":"FeatureCollection","features":[\n' + body + "\n]}\n"
    path.write_text(text, encoding="utf-8", newline="\n")


def _rounded(coordinates):
    if isinstance(coordinates[0], (int, float)):
        return [round(coordinates[0], 4), round(coordinates[1], 4)]
    inner = [_rounded(item) for item in coordinates]
    if isinstance(inner[0][0], float):
        # После округления соседние точки могут совпасть.
        inner = [point for i, point in enumerate(inner) if i == 0 or point != inner[i - 1]]
    return inner
