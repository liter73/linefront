"""Проверяет готовую карту по фактам, которые известны заранее.

    python check.py [папка сценария]

Проверка читает только результат и не вызывает код, который его построил.
"""

import csv
import json
import math
import re
import sys
from pathlib import Path

import numpy as np
import shapely
from PIL import Image
from scipy import sparse
from scipy.sparse import csgraph

from theatre import CENTER_LAT, CENTER_LON, FRAME, HEIGHT, WIDTH, TILES_X, TILES_Y, km2, project

FOLDER = Path(__file__).parents[2] / "data" / "scenarios" / "ukraine-2022"

# Кто контролировал город вечером 23 февраля 2022 года.
KIEV_HELD = {
    "Авдеевка": (48.139, 37.749), "Светлодарск": (48.434, 38.222), "Мариуполь": (47.095, 37.541),
    "Широкино": (47.095, 37.875), "Счастье": (48.737, 39.231), "Попасная": (48.633, 38.379),
    "Марьинка": (47.942, 37.503), "Волноваха": (47.601, 37.497), "Станица Луганская": (48.656, 39.477),
    "Торецк": (48.398, 37.847), "Бахмут": (48.595, 38.000), "Красногоровка": (48.007, 37.513),
    "Золотое": (48.692, 38.514), "Геническ": (46.171, 34.804), "Харьков": (49.993, 36.230),
    "Херсон": (46.635, 32.617),
}
MOSCOW_HELD = {
    "Донецк": (48.003, 37.805), "Луганск": (48.574, 39.307), "Горловка": (48.308, 38.030),
    "Дебальцево": (48.341, 38.407), "Новоазовск": (47.111, 38.087), "Первомайск": (48.632, 38.561),
    "Докучаевск": (47.750, 37.679), "Ясиноватая": (48.128, 37.859), "Алчевск": (48.470, 38.798),
    "Стаханов": (48.561, 38.645), "Старобешево": (47.742, 38.030), "Амвросиевка": (47.796, 38.480),
    "Симферополь": (44.952, 34.102), "Севастополь": (44.607, 33.522), "Армянск": (46.106, 33.692),
}

# Протяжённость пути между городами, км. Дороги: https://dlca.logcluster.org/node/5162,
# железная дорога: https://en.wikipedia.org/wiki/Simferopol_railway_station
LENGTHS = {
    "rail": {("Лозовая", "Севастополь"): 615},
    "road": {
        ("Киев", "Харьков"): 478, ("Киев", "Одесса"): 489, ("Киев", "Львов"): 550,
        ("Харьков", "Полтава"): 141, ("Донецк", "Луганск"): 148,
    },
}
TOLERANCE = 0.08

failed = []


def check(name, good, detail=""):
    print(("  да  " if good else "  НЕТ ") + name + (f": {detail}" if detail else ""))
    if not good:
        failed.append(name)


def features(path):
    for feature in json.loads(path.read_text(encoding="utf-8"))["features"]:
        yield feature["properties"], project(shapely.from_geojson(json.dumps(feature["geometry"])))


def place(lat, lon):
    return project(shapely.Point(lon, lat))


def borders(folder):
    states, regions = {}, []
    for properties, shape in features(folder / "borders.geojson"):
        if properties["kind"] == "state":
            states[properties["state"]] = shape
        else:
            regions.append((properties["state"], properties["name"], shape))
    print("Границы")
    check("контуры правильные", all(shapely.is_valid(list(states.values()))))
    area = km2(states["ukraine"])
    check("площадь Украины 603 тыс. км² ± 1 %", abs(area / 603_628 - 1) < 0.01, f"{area:,.0f}")
    names, shapes = list(states), list(states.values())
    common = sum(
        km2(shapes[i] & shapes[j]) for i in range(len(names)) for j in range(i) if i != j
    )
    check("страны не накладываются", common < 1, f"общая площадь {common:.2f} км²")
    together = shapely.union_all(shapes)
    holes = [shapely.Polygon(ring) for part in shapely.get_parts(together) for ring in part.interiors]
    narrow = sum(km2(hole) for hole in holes if hole.buffer(-1500).is_empty)
    check("между странами нет щелей", narrow < 5, f"{narrow:.2f} км²")
    for state in ("ukraine", "russia", "belarus"):
        parts = shapely.union_all([shape for owner, _, shape in regions if owner == state])
        gap = km2(parts ^ states[state])
        check(f"области складываются в страну ({state})", gap < 1, f"расхождение {gap:.2f} км²")
    count = sum(owner == "ukraine" for owner, _, _ in regions)
    check("у Украины 27 регионов", count == 27, str(count))
    check("Крым внутри Украины", states["ukraine"].contains(place(44.952, 34.102)))
    return states


def control(folder, states):
    held = shapely.union_all([shape for _, shape in features(folder / "held.geojson")])
    print("Линия на 23 февраля 2022 года")
    wrong = [name for name, at in KIEV_HELD.items() if held.contains(place(*at))]
    wrong += [name for name, at in MOSCOW_HELD.items() if not held.contains(place(*at))]
    total = len(KIEV_HELD) + len(MOSCOW_HELD)
    check(f"{total} городов на своей стороне", not wrong, ", ".join(wrong))
    share = 100 * km2(held) / km2(states["ukraine"])
    check("Киев не контролирует 7,1–7,4 % страны", 7.1 < share < 7.4, f"{km2(held):,.0f} км², {share:.2f} %")
    outside = km2(held - states["ukraine"])
    check("занятая территория внутри границ", outside < 0.5, f"снаружи {outside:.2f} км²")


def water(folder, states):
    lakes, rivers = [], []
    for properties, shape in features(folder / "water.geojson"):
        (lakes if properties["kind"] == "lake" else rivers).append((properties["name"], shape))
    print("Вода")
    everything = shapely.union_all([shape for _, shape in lakes])
    named = dict(lakes)
    kakhovka = km2(named.get("Каховское водохранилище", shapely.Point()))
    check("Каховское водохранилище 2 155 км² ± 7 %", abs(kakhovka / 2155 - 1) < 0.07, f"{kakhovka:,.0f}")
    banks = {"Никополь": (47.567, 34.396), "Энергодар": (47.499, 34.656), "Каховка": (46.813, 33.487)}
    wet = [name for name, at in banks.items() if everything.contains(place(*at))]
    check("города у водохранилища стоят на берегу", not wet, ", ".join(wet))
    crossing = shapely.LineString([place(*banks["Никополь"]), place(*banks["Энергодар"])])
    check("Никополь и Энергодар на разных берегах", crossing.intersects(everything))
    sea = [name for name, shape in lakes if km2(shape & shapely.union_all(list(states.values()))) < 1]
    check("озёра лежат на суше", not sea, ", ".join(sea))
    names = {name for name, _ in rivers}
    # Дунай внутри карты короток: он касается Украины только на 160 км, дальше закрытая Румыния.
    known = {"Днепр", "Дон", "Днестр", "Южный Буг", "Северский Донец", "Оскол", "Десна", "Припять"}
    check("известные реки на месте", known <= names, ", ".join(known - names) or f"всего рек {len(names)}")


def objects(folder):
    with open(folder / "sites.csv", encoding="utf-8", newline="") as file:
        sites = list(csv.DictReader(file))
    print("Объекты")
    kinds = {kind: sum(site["kind"] == kind for site in sites) for kind in {s["kind"] for s in sites}}
    check("ключи не повторяются", len({site["key"] for site in sites}) == len(sites), str(kinds))
    foreign = [
        site["name"] for site in sites
        if re.search("[A-Za-zІіЇїЄєҐґЎў]|громад|община|сельсовет", site["name"])
    ]
    check("названия по-русски", not foreign, ", ".join(foreign[:20]))
    points = shapely.points([[float(site["lon"]), float(site["lat"])] for site in sites])
    outside = [site["name"] for site, at in zip(sites, project(points)) if not FRAME.contains(at)]
    check("все объекты на карте", not outside, ", ".join(outside[:10]))
    return sites


def network(folder, sites):
    print("Дороги")
    index = {site["key"]: i for i, site in enumerate(sites)}
    names = {}
    for i, site in enumerate(sites):
        if site["kind"] == "settlement":
            old = names.setdefault(site["name"], i)
            if int(site["people"] or 0) > int(sites[old]["people"] or 0):
                names[site["name"]] = i
    edges = {"rail": [], "road": []}
    lines = {"rail": [], "road": []}
    short = []
    for properties, line in features(folder / "links.geojson"):
        a, b, km = index[properties["from"]], index[properties["to"]], properties["length_km"]
        edges[properties["kind"]].append((a, b, km))
        lines[properties["kind"]].append(line)
        if km < 0.97 * line.length / 1000 - 0.1:
            short.append(properties["key"])
    check("длина не меньше нарисованной", not short, ", ".join(short[:5]))
    big = [
        i for i, site in enumerate(sites)
        if site["state"] in ("ukraine", "russia", "belarus") and int(site["people"] or 0) >= 100_000
    ]
    for kind, table in LENGTHS.items():
        a, b, km = map(np.array, zip(*edges[kind]))
        graph = sparse.coo_matrix((km, (a, b)), shape=(len(sites), len(sites))).tocsr()
        _, part = csgraph.connected_components(graph, directed=False)
        main = np.bincount(part).argmax()
        lost = [sites[i]["name"] for i in big if part[i] != main]
        check(f"{kind}: города от 100 тыс. соединены", not lost, ", ".join(lost) or f"участков {len(a)}")
        for (start, end), true in table.items():
            found = csgraph.dijkstra(graph, directed=False, indices=names[start])[names[end]]
            good = math.isfinite(found) and abs(found / true - 1) < TOLERANCE
            check(f"{kind}: {start} — {end} {true} км", good, f"{found:.0f}")
    rails = shapely.union_all(lines["rail"])
    for name, at in {"Краматорск": (48.738, 37.584), "Херсон": (46.670, 32.610), "Энергодар": (47.499, 34.656)}.items():
        check(f"железная дорога доходит до города {name}, как в 2022 году", rails.distance(place(*at)) < 6000)
    later = shapely.LineString([place(47.44, 37.95), place(47.56, 38.12)])
    check("дороги Кальмиусское — Мариуполь, построенной позже, нет", rails.distance(later) > 3000)
    dnipro = next(shape for properties, shape in features(folder / "water.geojson") if properties["name"] == "Днепр")
    # Участки русла от одной долготы до другой: дорога должна их пересечь.
    crossings = {"мост у Антоновки": (32.62, 32.95), "плотина Каховской ГЭС": (33.33, 33.42)}
    for kind, title in (("rail", "железная дорога"), ("road", "шоссе")):
        whole = shapely.union_all(lines[kind])
        for name, (west, east) in crossings.items():
            strip = project(shapely.box(west, 46.6, east, 46.85))
            check(f"{title} через Днепр: {name}", whole.intersects(dnipro & strip))


def relief(folder):
    print("Рельеф")
    with Image.open(folder / "relief.png") as image:
        depth, heights = image.mode, np.asarray(image).astype(int) - 500
    check("картинка 16 бит, точка на клетку", depth == "I;16" and heights.shape == (HEIGHT, WIDTH))

    def height(lat, lon):
        at = place(lat, lon)
        return heights[int(HEIGHT / 2 - at.y / 1000), int(at.x / 1000 + WIDTH / 2)]

    known = {
        "Киев": (50.45, 30.52, 90, 200), "Донецк": (48.0, 37.8, 150, 270),
        "Говерла": (48.160, 24.500, 1300, 2061), "Чёрное море": (44.0, 32.0, 0, 0),
    }
    for name, (lat, lon, low, high) in known.items():
        value = height(lat, lon)
        check(f"высота: {name} от {low} до {high} м", low <= value <= high, str(value))


def main():
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else FOLDER
    scenario = (folder / "scenario.toml").read_text(encoding="utf-8")
    print("Сценарий")
    same = f"center = [{CENTER_LAT}, {CENTER_LON}]" in scenario
    same &= f"tiles = [{TILES_X}, {TILES_Y}]" in scenario
    check("центр и размер карты те же, что у сборки", same)
    size = sum(path.stat().st_size for path in folder.iterdir()) / 1e6
    check("не больше 10 МБ", size <= 10, f"{size:.1f} МБ")
    states = borders(folder)
    control(folder, states)
    water(folder, states)
    network(folder, objects(folder))
    relief(folder)
    print(f"Не прошло проверок: {len(failed)}" if failed else "Все проверки прошли")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
