"""Территория, которую Киев не контролировал вечером 23 февраля 2022 года."""

import csv
import io
import json
import zipfile
from pathlib import Path

import numpy as np
import shapely

from sources import VIINA, Sources
from theatre import project

DAY = "20220223"
# Здесь ошибаются обе карты, из которых собран источник: до 24 февраля эти пункты были под
# контролем Киева. https://meduza.io/news/2022/02/24/lnr-ob-yavila-o-zahvate-stanitsy-luganskaya-i-poselka-schastie
KIEV_HELD = {"Shchastia", "Stanytsia Luhanska"}
SMOOTH = 300.0
# Ширина щели между ячейками населённых пунктов и государственной границей.
GAP = 5000.0


def held(sources: Sources, archive: Path, ukraine):
    """Пары «название, фигура». Источник: VIINA, контроль населённых пунктов по дням."""
    lost = _lost(archive)
    cells = {True: [], False: []}
    for feature in json.loads(sources.file(f"{VIINA}/gn_UA_tess.geojson").read_text())["features"]:
        place = feature["properties"]
        taken = int(place["geonameid"]) in lost and place["asciiname"] not in KIEV_HELD
        cells[taken].append(shapely.from_geojson(json.dumps(feature["geometry"])))
    taken, free = (shapely.union_all(shapely.make_valid(project(cells[side]))) for side in (True, False))
    # Ячейки не доходят до границы точь-в-точь: узкую полосу у края получает тот, кто рядом.
    taken = ukraine & (taken.buffer(GAP) - free)
    taken, _ = shapely.coverage_simplify([taken, ukraine - taken], SMOOTH, simplify_boundary=False)
    parts = [part for part in shapely.get_parts(taken) if part.area > 1e6]
    southern = np.array([part.centroid.y < -350_000 for part in parts])
    parts = np.array(parts)
    return [
        ("Крым и Севастополь", shapely.MultiPolygon(list(parts[southern]))),
        ("Часть Донецкой и Луганской областей", shapely.MultiPolygon(list(parts[~southern]))),
    ]


def _lost(archive: Path) -> set[int]:
    """Пункты, которые обе карты источника относят к российской стороне."""
    with zipfile.ZipFile(archive) as files:
        name = next(name for name in files.namelist() if name.endswith(".csv"))
        with io.TextIOWrapper(files.open(name), encoding="utf-8", newline="") as table:
            return {
                int(float(row["geonameid"]))
                for row in csv.DictReader(table)
                if row["date"] == DAY and row["status_isw"] == row["status_wiki"] == "RU"
            }
