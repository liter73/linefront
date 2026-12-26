"""Сеть дорог: из сотен тысяч отрезков получается граф «города, узлы, участки».

Линии рисуются на сетке с точкой 250 м, поэтому параллельные пути, полосы шоссе и станции
сливаются в одну дорогу. Затем между соседними городами ищутся кратчайшие пути, и на карте
остаются только они.
"""

from collections import defaultdict
from dataclasses import dataclass, field

import numpy as np
import shapely
from scipy import ndimage, sparse
from scipy.sparse import csgraph
from scipy.spatial import cKDTree
from skimage.morphology import skeletonize

PIXEL = 250.0
# Дороги ближе четырёх точек друг к другу сливаются, такие же разрывы закрываются. Это километр.
CLOSE = 2
# Отдельный кусок сети короче 30 км не нужен: это карьеры и детские железные дороги.
SHORT = 30_000.0
# Узлы ближе трёх километров друг к другу становятся одним.
MERGE = 3_000.0
SMOOTH = 300.0


@dataclass
class Link:
    a: int  # номер города, а начиная с их количества номер узла
    b: int
    km: float
    points: np.ndarray = field(repr=False)

    @property
    def line(self):
        return shapely.LineString(self.points).simplify(SMOOTH)


def network(lines, towns, reach, barrier=(), cost=None, large=()):
    """Узлы и участки сети, которая соединяет города.

    `towns`: точки городов, важные впереди; `reach`: на каком расстоянии город достаёт до дороги.
    `barrier`: реки и озёра, через которые разрывы не закрываются. Без моста дороги там нет.
    `cost`: цена километра по каждой линии. `large`: сколько первых городов считать большими,
    можно несколько порогов. Между соседними большими городами дорога ищется отдельно, иначе
    шоссе, которое обходит городки стороной, потерялось бы.
    """
    lines = np.asarray(lines)
    roads = _Pixels(lines, barrier, np.ones(len(lines)) if cost is None else np.asarray(cost))
    starts = roads.nearest(towns, reach)
    attached = np.flatnonzero(starts >= 0)
    paths = [roads.paths(starts[attached[attached < first]]) for first in (len(towns), *large)]
    paths = np.unique(np.sort(np.concatenate(paths), axis=1), axis=0)
    return _graph(roads.places, paths, {int(starts[t]): int(t) for t in attached}, len(towns))


class _Pixels:
    """Точки дорог и связи между соседними точками."""

    def __init__(self, lines, barrier, cost):
        west, south, east, north = shapely.total_bounds(lines)
        self.corner = np.array([west, south]) - 5 * PIXEL
        self.size = (int((north - south) / PIXEL) + 11, int((east - west) / PIXEL) + 11)
        painted = self._paint(lines)
        # Линии утолщаются, соседние сливаются, а потом от широкой полосы остаётся середина.
        wide = ndimage.binary_dilation(painted, iterations=CLOSE)
        if len(barrier):
            banks = ndimage.binary_dilation(self._paint(barrier), iterations=CLOSE)
            wide &= painted | ~banks
        row, column = np.nonzero(skeletonize(wide))
        self.places = self.corner + (np.column_stack([column, row]) + 0.5) * PIXEL
        self._connect(row, column, self._cheapest(lines, cost)[row, column])

    def _cheapest(self, lines, cost):
        """Цена километра в каждой точке: если рядом несколько дорог, берётся лучшая."""
        price = np.full(self.size, np.inf)
        for value in np.unique(cost)[::-1]:
            price[ndimage.binary_dilation(self._paint(lines[cost == value]), iterations=CLOSE)] = value
        return price

    def _paint(self, shapes):
        points = shapely.get_coordinates(shapely.segmentize(shapes, 0.45 * PIXEL))
        column, row = ((points - self.corner) // PIXEL).astype(int).T
        inside = (row >= 0) & (row < self.size[0]) & (column >= 0) & (column < self.size[1])
        picture = np.zeros(self.size, bool)
        picture[row[inside], column[inside]] = True
        return picture

    def _connect(self, row, column, price):
        count = len(row)
        number = np.full((self.size[0] + 2, self.size[1] + 2), -1)
        number[row + 1, column + 1] = np.arange(count)
        side = lambda up, right: number[row + 1 + up, column + 1 + right]
        north, east, west = side(1, 0), side(0, 1), side(0, -1)
        # По диагонали точки связаны, только если между ними нет общего соседа.
        neighbours = [
            (north, north >= 0, 1.0),
            (east, east >= 0, 1.0),
            (side(1, 1), (side(1, 1) >= 0) & (north < 0) & (east < 0), 2**0.5),
            (side(1, -1), (side(1, -1) >= 0) & (north < 0) & (west < 0), 2**0.5),
        ]
        self.a = np.concatenate([np.flatnonzero(near) for _, near, _ in neighbours])
        self.b = np.concatenate([other[near] for other, near, _ in neighbours])
        long = np.concatenate([np.full(near.sum(), long * PIXEL) for _, near, long in neighbours])
        self.step = long * (price[self.a] + price[self.b]) / 2
        half = sparse.coo_matrix((self.step, (self.a, self.b)), shape=(count, count)).tocsr()
        self.links = (half + half.T).tocsr()
        _, self.part = csgraph.connected_components(self.links, directed=False)

    def nearest(self, towns, reach):
        """Точка дороги для каждого города или -1. Сначала ищется место на главной сети."""
        size = np.bincount(self.part) * PIXEL
        main = self.part == size.argmax()
        found = np.full(len(towns), -1)
        taken = set()
        at = shapely.get_coordinates(towns)
        for usable in (main, ~main & (size[self.part] >= SHORT)):
            pixels = np.flatnonzero(usable)
            if not len(pixels):
                continue
            far, near = cKDTree(self.places[pixels]).query(at, k=min(16, len(pixels)))
            for town in np.flatnonzero(found < 0):
                for distance, i in zip(np.atleast_1d(far[town]), np.atleast_1d(near[town])):
                    if distance <= reach[town] and pixels[i] not in taken:
                        found[town] = pixels[i]
                        taken.add(pixels[i])
                        break
        return found

    def paths(self, starts):
        """Связи точек, по которым проходят кратчайшие пути между соседними городами."""
        if len(starts) < 2:
            return np.empty((0, 2), int)
        far, back, owner = csgraph.dijkstra(
            self.links, directed=False, indices=starts, min_only=True, return_predecessors=True
        )
        a, b = owner[self.a], owner[self.b]
        meet = np.flatnonzero((a != b) & (a >= 0) & (b >= 0))
        low, high = np.minimum(a[meet], b[meet]), np.maximum(a[meet], b[meet])
        total = (far[self.a] + far[self.b] + self.step)[meet]
        order = np.lexsort((total, high, low))
        change = (np.diff(low[order]) != 0) | (np.diff(high[order]) != 0)
        best = meet[order[np.concatenate([[len(meet) > 0], change])[: len(meet)]]]
        used = np.zeros(len(self.places), bool)
        front = np.unique(np.concatenate([self.a[best], self.b[best]]))
        while len(front):
            used[front] = True
            front = np.unique(back[front])
            front = front[(front >= 0) & ~used[np.maximum(front, 0)]]
        inner = np.flatnonzero(used & (back >= 0))
        return np.concatenate([
            np.column_stack([inner, back[inner]]), np.column_stack([self.a[best], self.b[best]])
        ])


def _graph(places, paths, town_at, towns):
    """Склеивает цепочки точек в участки между городами и узлами."""
    near = defaultdict(list)
    for a, b in paths.tolist():
        near[a].append(b)
        near[b].append(a)
    nodes = dict(town_at)
    position = {town: places[pixel] for pixel, town in town_at.items()}
    for pixel, others in near.items():
        if len(others) != 2 and pixel not in nodes:
            nodes[pixel] = towns + len(nodes) - len(town_at)
            position[nodes[pixel]] = places[pixel]
    links = []
    walked = set()
    for start in nodes:
        for step in near[start]:
            if (start, step) in walked:
                continue
            chain = [start, step]
            while chain[-1] not in nodes:
                one, two = near[chain[-1]]
                chain.append(two if one == chain[-2] else one)
            walked.add((chain[-1], chain[-2]))
            points = _smooth(places[chain])
            links.append(Link(nodes[start], nodes[chain[-1]], _length(points), points))
    links = _merge_junctions(links, position, towns)
    links = _tidy(links, towns)
    names = sorted({node for link in links for node in (link.a, link.b) if node >= towns})
    number = {node: towns + i for i, node in enumerate(names)} | {t: t for t in range(towns)}
    for link in links:
        link.a, link.b = number[link.a], number[link.b]
    links.sort(key=lambda link: (min(link.a, link.b), max(link.a, link.b)))
    return [shapely.Point(position[node]) for node in names], links


def _smooth(points):
    """Убирает лесенку сетки: точка заменяется средним по пяти соседним, концы остаются."""
    if len(points) < 3:
        return points
    padded = np.concatenate([points[:1], points[:1], points, points[-1:], points[-1:]])
    smooth = sum(padded[i : i + len(points)] for i in range(5)) / 5
    smooth[0], smooth[-1] = points[0], points[-1]
    return smooth


def _length(points):
    return float(np.hypot(*np.diff(points, axis=0).T).sum()) / 1000


def _merge_junctions(links, position, towns):
    """Развязка из нескольких близких узлов становится одним узлом или частью города."""
    head = {node: node for node in position}

    def top(node):
        while head[node] != node:
            node = head[node]
        return node

    for link in sorted(links, key=lambda link: (link.km, link.a, link.b)):
        a, b = sorted((top(link.a), top(link.b)))
        # Номер города меньше номера узла, поэтому город поглощает узел. Два города не сливаются.
        near = np.hypot(*(position[a] - position[b])) < MERGE
        if a != b and b >= towns and link.km * 1000 < MERGE and near:
            head[b] = a
    merged = []
    for link in links:
        a, b = top(link.a), top(link.b)
        if a != b:
            points = link.points
            if a != link.a:
                points = np.concatenate([[position[a]], points])
            if b != link.b:
                points = np.concatenate([points, [position[b]]])
            merged.append(Link(a, b, _length(points), points))
    return merged


def _tidy(links, towns):
    """Убирает повторы, тупики и узлы, через которые дорога просто проходит насквозь."""
    best = {}

    def keep(link):
        if link.a == link.b:
            return
        pair = (min(link.a, link.b), max(link.a, link.b))
        if pair not in best or link.km < best[pair].km:
            best[pair] = link

    for link in links:
        keep(link)
    while True:
        at = defaultdict(list)
        for pair in best:
            for node in pair:
                if node >= towns:
                    at[node].append(pair)
        extra = next((pairs for pairs in at.values() if len(pairs) < 3), None)
        if extra is None:
            return list(best.values())
        pieces = [best.pop(pair) for pair in extra]
        if len(pieces) == 2:
            keep(_joined(*pieces))


def _joined(one, two):
    node = ({one.a, one.b} & {two.a, two.b}).pop()
    first = one.points if one.b == node else one.points[::-1]
    second = two.points if two.a == node else two.points[::-1]
    start = one.a if one.b == node else one.b
    end = two.b if two.a == node else two.a
    return Link(start, end, one.km + two.km, np.concatenate([first, second[1:]]))
