"""Объекты карты: города, порты, электростанции."""

import csv
import json
import math
import re
import unicodedata
from dataclasses import dataclass, field
from functools import cache
from pathlib import Path

import pyarrow.compute as pc
import shapely
from scipy.spatial import cKDTree

from sources import VIINA, Sources, russian
from theatre import FRAME, project, unproject

# Страны, которые участвуют в событиях, представлены городами от 10 тыс. жителей, остальные от 100.
SMALLEST = {"ukraine": 10_000, "russia": 10_000, "belarus": 10_000}
SMALLEST_ELSEWHERE = 100_000
SMALLEST_PLANT = 100.0
TOWNS = ("city", "town", "megacity")

# Источник знает этот город только по названию общины, в которую он входит.
COMMUNITIES = {"Нікопольська міська громада": ("Никополь", "Nikopol")}
NOT_A_TOWN = re.compile("громад|общин|совет|поселен|район|округ")
RUSSIAN = re.compile("[А-Яа-яЁё0-9 .«»()№-]+")

# Молдавские названия, которые источник выдаёт за русские.
NAMES = {"Кишинэу": "Кишинёв", "Бэлць": "Бельцы"}


@dataclass
class Site:
    key: str
    name: str
    kind: str
    state: str
    at: shapely.Point = field(repr=False)
    people: int | None = None
    power_mw: int | None = None

    def row(self):
        lon, lat = shapely.get_coordinates(unproject(self.at))[0]
        blank = lambda value: "" if value is None else value
        return [
            self.key, self.name, self.kind, self.state, f"{lat:.4f}", f"{lon:.4f}",
            blank(self.people), blank(self.power_mw),
        ]


class Keys:
    """Постоянные ключи вида `ua.city.poltava`. Одинаковые получают номер."""

    CODES = {
        "ukraine": "ua", "russia": "ru", "belarus": "by", "moldova": "md", "poland": "pl",
        "romania": "ro", "slovakia": "sk", "hungary": "hu", "lithuania": "lt", "latvia": "lv",
        "bulgaria": "bg", "serbia": "rs", "georgia": "ge",
    }

    def __init__(self):
        self.seen = {}

    def make(self, state: str, kind: str, name: str) -> str:
        key = f"{self.CODES[state]}.{kind}.{slug(name)}"
        self.seen[key] = self.seen.get(key, 0) + 1
        return key if self.seen[key] == 1 else f"{key}-{self.seen[key]}"


LETTERS = {
    "а": "a", "б": "b", "в": "v", "г": "g", "ґ": "g", "д": "d", "е": "e", "ё": "e", "є": "ye",
    "ж": "zh", "з": "z", "и": "i", "і": "i", "ї": "yi", "й": "y", "к": "k", "л": "l", "м": "m",
    "н": "n", "о": "o", "п": "p", "р": "r", "с": "s", "т": "t", "у": "u", "ў": "u", "ф": "f",
    "х": "kh", "ц": "ts", "ч": "ch", "ш": "sh", "щ": "shch", "ъ": "", "ы": "y", "ь": "", "э": "e",
    "ю": "yu", "я": "ya", "'": "", "’": "", "ʼ": "", "ł": "l",
}


def slug(name: str) -> str:
    """Название латиницей, строчными буквами и через дефис."""
    latin = "".join(LETTERS.get(letter, letter) for letter in name.lower())
    plain = unicodedata.normalize("NFKD", latin).encode("ascii", "ignore").decode()
    return re.sub("[^a-z0-9]+", "-", plain).strip("-")


def localities(sources: Sources) -> list[dict]:
    """Все населённые пункты театра: название, вид, жители, место."""
    only = pc.field("subtype") == "locality"
    columns = ["country", "class", "names", "population", "geometry"]
    table = sources.overture("places", "divisions", "division", columns, only)
    at = project(shapely.from_wkb(table["geometry"].to_numpy(zero_copy_only=False)))
    inside = shapely.contains(FRAME, at)
    return [
        {"country": row["country"], "class": row["class"], "at": point, "names": row["names"],
         "people": row["population"] or 0}
        for row, point, ok in zip(table.drop(["geometry"]).to_pylist(), at, inside)
        if ok
    ]


def settlements(sources: Sources, places: list[dict], borders, keys: Keys) -> list[Site]:
    towns = [
        place for place in places
        if place["class"] in TOWNS and (
            place["names"]["primary"] in COMMUNITIES or not NOT_A_TOWN.search(name_of(place))
        )
    ]
    _restore_population(sources, towns)
    found = []
    for town in sorted(towns, key=lambda town: -town["people"]):
        if town["people"] < min(SMALLEST.values()):
            break
        state = borders.state_at(town["at"])
        if state and town["people"] >= SMALLEST.get(state, SMALLEST_ELSEWHERE):
            key = keys.make(state, "city", english(town))
            found.append(Site(key, name_of(town), "settlement", state, town["at"], town["people"]))
    return found


def name_of(place) -> str:
    """Русское название на февраль 2022 года. В России оно основное: перевод там бывает с ошибками."""
    primary = place["names"]["primary"]
    if primary in COMMUNITIES:
        return COMMUNITIES[primary][0]
    if former := _former(place):
        return former["name"]
    name = primary if place["country"] == "RU" else russian(place["names"])
    return NAMES.get(name, name)


def english(place) -> str:
    primary = place["names"]["primary"]
    if primary in COMMUNITIES:
        return COMMUNITIES[primary][1]
    if former := _former(place):
        return former["english"]
    return dict(place["names"]["common"] or []).get("en") or primary


def _former(place) -> dict | None:
    """Прежнее название города из `names.csv`, если его переименовали после начала мира."""
    # Сёла с такими же названиями никто не переименовывал.
    if place["country"] != "UA" or place["class"] not in TOWNS:
        return None
    return _renamed().get(place["names"]["primary"])


@cache
def _renamed() -> dict[str, dict]:
    return {row["today"]: row for row in _table("names.csv")}


def _restore_population(sources, towns):
    """Возвращает довоенную численность городам, которые с 2022 года почти опустели."""
    before = [
        feature["properties"]
        for feature in json.loads(sources.file(f"{VIINA}/gn_UA_tess.geojson").read_text())["features"]
        if (feature["properties"]["population"] or 0) >= min(SMALLEST.values())
    ]
    tree = cKDTree([[town["at"].x, town["at"].y] for town in towns])
    for place in before:
        at = project(shapely.Point(place["longitude"], place["latitude"]))
        near = tree.query_ball_point([at.x, at.y], 5000)
        if near and max(towns[i]["people"] for i in near) < 0.6 * place["population"]:
            nearest = min(near, key=lambda i: towns[i]["at"].distance(at))
            towns[nearest]["people"] = place["population"]


def ports(places: list[dict], borders) -> list[Site]:
    """Порты из `ports.csv`. Место порта берётся у населённого пункта, рядом с которым он стоит."""
    found = []
    for row in _table("ports.csv"):
        at = _town(places, row["country"], row["town"])
        found.append(Site(row["key"], row["name"], "port", borders.state_at(at), at))
    return found


def power_plants(sources: Sources, places: list[dict], towns: list[Site], borders, keys: Keys) -> list[Site]:
    """Электростанции от 100 МВт. Поправки к источнику лежат в `plants.csv`."""
    only = (pc.field("subtype") == "power") & (pc.field("class") == "plant")
    table = sources.overture("power", "base", "infrastructure", ["names", "source_tags", "geometry"], only)
    cities = [town for town in towns if town.people >= 100_000]
    tree = cKDTree([[city.at.x, city.at.y] for city in cities])
    corrections = _table("plants.csv")
    fixes = {row["source_name"]: row for row in corrections if row["source_name"]}
    plants = [
        (row["name"], float(row["power_mw"]), _town(places, "UA", row["town"]))
        for row in corrections if row["town"]
    ]
    for row in table.to_pylist():
        name = russian(row["names"])
        power = _megawatts(dict(row["source_tags"] or []).get("plant:output:electricity"))
        if name in fixes:
            power = float(fixes[name]["power_mw"] or power)
            name = fixes[name]["name"]
        if name and power >= SMALLEST_PLANT and "теплоснабжения" not in name:
            at = shapely.centroid(project(shapely.from_wkb(row["geometry"])))
            if re.match(r"(ТЭЦ|ГРЭС)-\d+", name) and "«" not in name:
                # «ТЭЦ-5» есть в каждом втором большом городе.
                name += f" ({cities[tree.query([at.x, at.y])[1]].name})"
            plants.append((name, power, at))
    found = []
    for name, power, at in sorted(plants, key=lambda plant: (-plant[1], plant[0])):
        state = borders.state_at(at) if FRAME.contains(at) else None
        # Одна станция бывает нарисована дважды.
        twin = any(site.name == name and site.at.distance(at) < 10_000 for site in found)
        if state in SMALLEST and not twin:
            key = keys.make(state, "power", name)
            found.append(Site(key, name, "power_plant", state, at, None, round(power)))
    return found


def junctions(points, places: list[dict], borders, keys: Keys, known: list[Site]) -> list[Site]:
    """Узлы дорог, названные по ближайшему населённому пункту.

    Узел из списка `known` ближе трёх километров берётся готовым: рельсы и шоссе встречаются
    в одном месте.
    """
    # У общин и сельсоветов вида нет, он есть только у самих населённых пунктов.
    named = [place for place in places if place["class"] and RUSSIAN.fullmatch(name_of(place))]
    tree = cKDTree([[place["at"].x, place["at"].y] for place in named])
    old = cKDTree([[site.at.x, site.at.y] for site in known]) if known else None
    found = []
    for point in points:
        far, near = old.query([point.x, point.y]) if old else (math.inf, 0)
        if far < 3000:
            found.append(known[near])
            continue
        place = named[tree.query([point.x, point.y])[1]]
        state = borders.state_at(point) or borders.state_at(place["at"])
        key = keys.make(state, "junction", english(place))
        found.append(Site(key, f"Узел {name_of(place)}", "junction", state, point))
    return found


def _table(name: str) -> list[dict]:
    with open(Path(__file__).with_name(name), encoding="utf-8", newline="") as file:
        return list(csv.DictReader(file))


def _town(places, country, name):
    """Место самого большого населённого пункта с таким названием."""
    near = [p for p in places if p["country"] == country and p["names"]["primary"] == name]
    if not near:
        raise SystemExit(f"в источнике нет населённого пункта {name}")
    return max(near, key=lambda place: place["people"])["at"]


def _megawatts(text):
    found = re.match(r"\s*([\d.,]+)\s*(GW|MW|kW)?", text or "")
    if not found:
        return 0.0
    unit = {"GW": 1e3, "MW": 1.0, "kW": 1e-3, None: 1e-6}[found[2]]
    return float(found[1].replace(",", ".")) * unit
