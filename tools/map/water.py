"""Водоёмы, через которые линия не проходит, и большие реки."""

from collections import defaultdict

import numpy as np
import pyarrow.compute as pc
import rasterio
import rasterio.features
import rasterio.windows
import shapely
from scipy import ndimage

from sources import Sources, russian, shapes_of
from theatre import CELL, FRAME, HEIGHT, WIDTH, km2, project

# Водоём закрыт для линии там, где он шире километра, если такой воды не меньше 20 км².
WIDE = 1000.0
LARGE = 20.0
SMOOTH = 300.0
# Берега ищутся на картинке с точкой 200 м.
PIXEL = 200.0
# Река попадает на карту, если внутри театра она длиннее 200 км. Протоки короче 5 км не нужны.
LONG = 200.0
SIDE_CHANNEL = 5.0

# В данных 2026 года Каховского водохранилища уже нет, поэтому его берег взят из карты
# поверхностных вод, составленной по снимкам до 2021 года.
SURFACE_WATER = (
    "https://storage.googleapis.com/global-surface-water/downloads2021/occurrence/"
    "occurrence_30E_50Nv1_4_2021.tif"
)
KAKHOVKA = (33.3, 46.7, 35.4, 47.95)
KAKHOVKA_NAME = "Каховское водохранилище"

# Русские названия, которых нет в источнике.
NAMES = {
    "": "Без названия",
    "Канівське водосховище": "Каневское водохранилище",
    "Дніпровське водосховище": "Днепровское водохранилище",
    "Тетерів": "Тетерев",
}


def water(sources: Sources, land):
    """Озёра и реки на суше `land`: по две пары «название, фигура» в списках."""
    width = pc.field("bbox", "xmax") - pc.field("bbox", "xmin")
    height = pc.field("bbox", "ymax") - pc.field("bbox", "ymin")
    # Пруды отсеиваются сразу: их миллионы, а километровой ширины у них нет.
    only = (pc.field("subtype") == "river") | (
        pc.field("subtype").isin(["reservoir", "lake", "water", "physical"])
        & (width > 0.01)
        & (height > 0.005)
    )
    table = sources.overture("water", "base", "water", ["subtype", "names", "geometry"], only)
    shapes = shapes_of(table)
    names = np.array([russian(name) or "" for name in table["names"].to_pylist()], dtype=object)
    river = table["subtype"].to_numpy(zero_copy_only=False) == "river"
    seen = shapely.intersects(FRAME, shapes)
    flat = shapely.get_dimensions(shapes) == 2
    lakes = _lakes(sources, shapes[flat & seen], names[flat & seen], land)
    return lakes, _rivers(shapes[~flat & seen & river], names[~flat & seen & river], land)


def _lakes(sources, shapes, names, land):
    kakhovka = _kakhovka(sources)
    # Точка получает номер водоёма, который занял её последним: водохранилище важнее остатков.
    order = np.argsort(shapely.area(shapes))
    shapes = [*shapes[order], kakhovka]
    names = [*names[order], KAKHOVKA_NAME]
    transform = rasterio.transform.from_origin(FRAME.bounds[0], FRAME.bounds[3], PIXEL, PIXEL)
    size = (int(HEIGHT * CELL / PIXEL), int(WIDTH * CELL / PIXEL))
    paint = {"out_shape": size, "transform": transform}
    numbered = [(shape, i + 1) for i, shape in enumerate(shapes)]
    owner = rasterio.features.rasterize(numbered, dtype="int32", **paint)
    owner[rasterio.features.rasterize([land], **paint) == 0] = 0

    reach = int(WIDE / PIXEL / 2)
    y, x = np.mgrid[-reach : reach + 1, -reach : reach + 1]
    disk = x * x + y * y <= (WIDE / PIXEL / 2) ** 2
    label, count = ndimage.label(ndimage.binary_opening(owner > 0, disk))
    pixels = np.bincount(label.ravel(), minlength=count + 1)
    small = pixels * PIXEL * PIXEL < LARGE * 1e6
    label[small[label]] = 0

    contours = defaultdict(list)
    outlines = rasterio.features.shapes(label.astype("int32"), label > 0, transform=transform)
    for shape, number in outlines:
        contours[int(number)].append(shapely.geometry.shape(shape))
    boxes = ndimage.find_objects(label)
    lakes = []
    for number, parts in contours.items():
        box = boxes[number - 1]
        inside = np.bincount(owner[box][label[box] == number])
        named = {}
        for i in np.nonzero(inside)[0]:
            if i and names[i - 1]:
                named[names[i - 1]] = named.get(names[i - 1], 0) + inside[i]
        name = max(named, key=named.get, default="")
        lake = shapely.make_valid(shapely.union_all(parts).simplify(SMOOTH)) & land
        lakes.append((NAMES.get(name, name), lake))
    return sorted(lakes, key=lambda lake: -lake[1].area)


def _kakhovka(sources):
    """Самый большой водоём прямоугольника, в котором вода стояла больше половины времени."""
    path = sources.cache / "kakhovka.tif"
    if not path.exists():
        with rasterio.open(f"/vsicurl/{SURFACE_WATER}") as image:
            window = rasterio.windows.from_bounds(*KAKHOVKA, image.transform)
            profile = image.profile | {
                "width": round(window.width),
                "height": round(window.height),
                "transform": image.window_transform(window),
            }
            with rasterio.open(path, "w", **profile) as out:
                out.write(image.read(window=window))
    with rasterio.open(path) as image:
        often = (image.read(1) >= 50) & (image.read(1) <= 100)
        label, _ = ndimage.label(often)
        largest = label == np.bincount(label[often]).argmax()
        rings = rasterio.features.shapes(largest.astype("uint8"), largest, transform=image.transform)
        return project(shapely.union_all([shapely.geometry.shape(ring) for ring, _ in rings]))


def _rivers(shapes, names, land):
    """Собирает реку из участков, которые касаются концами и одинаково называются."""
    named = names != ""
    shapes, names = shapes[named], names[named]
    ends = {}
    parent = list(range(len(shapes)))

    def root(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    for i, shape in enumerate(shapes):
        for x, y in (shapely.get_coordinates(shape)[[0, -1]] / 5).round().astype(int):
            first = ends.setdefault((names[i], x, y), i)
            parent[root(i)] = root(first)
    groups = defaultdict(list)
    for i in range(len(shapes)):
        groups[root(i)].append(i)
    # Пограничная река лежит на самом краю суши.
    near = land.simplify(1000).buffer(3000) & FRAME
    shapely.prepare(near)
    # Части одной реки бывают разорваны водохранилищем или границей: их собирает общее название.
    rivers = defaultdict(list)
    for group in groups.values():
        line = shapely.line_merge(shapely.union_all(shapes[group])) & near
        parts = [part for part in shapely.get_parts(line) if part.length > SIDE_CHANNEL * 1000]
        if sum(part.length for part in parts) > 0.25 * LONG * 1000:
            rivers[names[group[0]]] += parts
    found = []
    for name, parts in rivers.items():
        if sum(part.length for part in parts) >= LONG * 1000:
            found.append((NAMES.get(name, name), shapely.MultiLineString(parts).simplify(SMOOTH)))
    return sorted(found, key=lambda river: -river[1].length)
