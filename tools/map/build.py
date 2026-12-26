"""Собирает карту сценария «Украина, 24 февраля 2022 года» из открытых данных.

    python build.py --viina control_latest_2022.zip --cache /tmp/atlas

Что откуда берётся и что нужно скачать самому, написано в README.md. Файлы `scenario.toml` и
`LICENSE.md` пишутся руками, остальные файлы сценария эта программа перезаписывает.
"""

import argparse
import csv
import json
import time
from pathlib import Path

import shapely

import places
import roads
from borders import borders
from control import held
from network import network
from relief import relief, write_relief
from sources import Sources
from theatre import FRAME, unproject, write_features
from water import water

FOLDER = Path(__file__).parents[2] / "data" / "scenarios" / "ukraine-2022"
# Страны, по которым может проходить линия.
OPEN = ("ukraine", "russia", "belarus")
# Пороги численности: между соседними городами каждого порога дорога ищется отдельно.
LARGE = (30_000, 100_000, 300_000, 1_000_000)


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--viina", type=Path, required=True, help="архив control_latest_2022.zip")
    options.add_argument("--cache", type=Path, required=True, help="папка для скачанных данных, около 900 МБ")
    options.add_argument("--out", type=Path, default=FOLDER, help="папка сценария")
    options = options.parse_args()
    options.out.mkdir(parents=True, exist_ok=True)
    sources = Sources(options.cache)
    started = time.monotonic()

    def say(text):
        print(f"{time.monotonic() - started:5.0f} с  {text}", flush=True)

    land = borders(sources)
    write_features(options.out / "borders.geojson", land.features())
    say(f"границы: {len(land.states)} стран, {len(land.regions)} областей")

    taken = held(sources, options.viina, land.states["ukraine"])
    write_features(
        options.out / "held.geojson",
        [({"side": "minus", "name": name}, shape) for name, shape in taken],
    )
    say("линия на 23 февраля")

    lakes, rivers = water(sources, shapely.union_all([land.states[state] for state in OPEN]))
    write_features(
        options.out / "water.geojson",
        [({"kind": "lake", "name": name}, shape) for name, shape in lakes]
        + [({"kind": "river", "name": name}, shape) for name, shape in rivers],
    )
    say(f"вода: {len(lakes)} водоёмов, {len(rivers)} рек")

    keys = places.Keys()
    localities = places.localities(sources)
    towns = places.settlements(sources, localities, land, keys)
    ports = places.ports(localities, land)
    plants = places.power_plants(sources, localities, towns, land, keys)
    say(f"объекты: {len(towns)} городов, {len(ports)} портов, {len(plants)} электростанций")

    junctions, links = [], []
    barrier = [shape for _, shape in lakes + rivers]
    # Город стоит на железной дороге, если до неё не больше 5 км. До шоссе ищем дальше.
    reach = {"rail": [10_000 if town.people >= 100_000 else 5_000 for town in towns], "road": [10_000] * len(towns)}
    lines = {"rail": (roads.rail(sources, land.states["ukraine"]), None), "road": roads.road(sources)}
    for kind, (shapes, cost) in lines.items():
        large = [sum(town.people >= people for town in towns) for people in LARGE]
        points, found = network(shapes, [town.at for town in towns], reach[kind], barrier, cost, large)
        nodes = towns + places.junctions(points, localities, land, keys, junctions)
        junctions += [site for site in nodes[len(towns) :] if site not in junctions]
        for number, link in enumerate(found, 1):
            links.append((kind, f"{kind}.{number}", nodes[link.a], nodes[link.b], link))
        say(f"сеть {kind}: {len(points)} узлов, {len(found)} участков")
    write_sites(options.out / "sites.csv", towns + ports + plants + junctions)
    write_links(options.out / "links.geojson", links)

    write_relief(options.out / "relief.png", relief(sources))
    say("рельеф")
    size = sum(path.stat().st_size for path in options.out.iterdir()) / 1e6
    say(f"готово: {options.out}, {size:.1f} МБ")


def write_sites(path, sites):
    with open(path, "w", encoding="utf-8", newline="") as file:
        table = csv.writer(file, lineterminator="\n")
        table.writerow(["key", "name", "kind", "state", "lat", "lon", "people", "power_mw"])
        table.writerows(site.row() for site in sites)


def write_links(path, links):
    write_features(path, [
        ({"key": key, "kind": kind, "from": a.key, "to": b.key, "length_km": round(link.km, 1)}, link.line)
        for kind, key, a, b, link in links
    ])


if __name__ == "__main__":
    main()
