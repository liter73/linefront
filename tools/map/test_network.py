"""Проверяет сборку сети на придуманных дорогах, где ответ известен заранее.

    python -m unittest test_network
"""

import math
import unittest

import shapely

from network import network

KM = 1000.0


def road(*points):
    return shapely.LineString([(x * KM, y * KM) for x, y in points])


def run(lines, towns, reach=5.0, barrier=(), **more):
    places = [shapely.Point(x * KM, y * KM) for x, y in towns]
    return network(lines, places, [reach * KM] * len(towns), barrier, **more)


def pairs(links):
    return sorted((min(link.a, link.b), max(link.a, link.b)) for link in links)


def distance(links, start, end):
    """Кратчайший путь по участкам, км."""
    best = {start: 0.0}
    for _ in links:
        for link in links:
            for a, b in ((link.a, link.b), (link.b, link.a)):
                if a in best and best[a] + link.km < best.get(b, math.inf):
                    best[b] = best[a] + link.km
    return best[end]


class Network(unittest.TestCase):
    def test_crossing_becomes_one_junction(self):
        lines = [road((0, 30), (60, 30)), road((30, 0), (30, 60))]
        junctions, links = run(lines, [(0, 30), (60, 30), (30, 0), (30, 60)])
        self.assertEqual(len(junctions), 1)
        self.assertLess(junctions[0].distance(shapely.Point(30 * KM, 30 * KM)), KM)
        self.assertEqual(pairs(links), [(0, 4), (1, 4), (2, 4), (3, 4)])
        for link in links:
            self.assertAlmostEqual(link.km, 30, delta=0.6)

    def test_parallel_tracks_are_one_road(self):
        lines = [road((0, 0), (50, 0)), road((0, 0.4), (50, 0.4)), road((0, 0.8), (50, 0.8))]
        junctions, links = run(lines, [(0, 0), (50, 0)])
        self.assertEqual((junctions, pairs(links)), ([], [(0, 1)]))

    def test_small_gap_is_closed(self):
        lines = [road((0, 0), (25, 0)), road((25.6, 0), (50, 0))]
        _, links = run(lines, [(0, 0), (50, 0)])
        self.assertEqual(pairs(links), [(0, 1)])

    def test_river_is_not_crossed_without_a_bridge(self):
        river = [road((25.3, -30), (25.3, 30))]
        banks = [road((0, 0), (25, 0)), road((25.6, 0), (50, 0))]
        _, links = run(banks, [(0, 0), (50, 0)], barrier=river)
        self.assertEqual(links, [])
        _, links = run([road((0, 0), (50, 0))], [(0, 0), (50, 0)], barrier=river)
        self.assertEqual(pairs(links), [(0, 1)])

    def test_town_aside_joins_only_within_reach(self):
        line = [road((0, 0), (80, 0))]
        towns = [(0, 0), (80, 0), (40, 4)]
        _, links = run(line, towns, reach=5)
        self.assertEqual(pairs(links), [(0, 2), (1, 2)])
        _, links = run(line, towns, reach=3)
        self.assertEqual(pairs(links), [(0, 1)])

    def test_length_does_not_depend_on_direction(self):
        for degrees in (0, 10, 22.5, 45, 70):
            with self.subTest(degrees=degrees):
                x, y = (100 * f(math.radians(degrees)) for f in (math.cos, math.sin))
                _, links = run([road((0, 0), (x, y))], [(0, 0), (x, y)])
                self.assertAlmostEqual(links[0].km, 100, delta=1)

    def test_branch_to_nowhere_is_dropped(self):
        lines = [road((0, 0), (60, 0)), road((30, 0), (30, 20))]
        junctions, links = run(lines, [(0, 0), (60, 0)])
        self.assertEqual((junctions, pairs(links)), ([], [(0, 1)]))

    def test_every_side_of_a_triangle_stays(self):
        towns = [(0, 0), (60, 0), (30, 50)]
        lines = [road(towns[i], towns[(i + 1) % 3]) for i in range(3)]
        _, links = run(lines, towns)
        self.assertEqual(pairs(links), [(0, 1), (0, 2), (1, 2)])

    def test_close_junctions_become_one(self):
        lines = [road((0, 0), (60, 0)), road((30, 0), (30, 30)), road((31.5, 0), (31.5, -30))]
        junctions, links = run(lines, [(0, 0), (60, 0), (30, 30), (31.5, -30)])
        self.assertEqual(len(junctions), 1)
        self.assertEqual(pairs(links), [(0, 4), (1, 4), (2, 4), (3, 4)])

    def test_main_road_is_preferred_unless_it_is_much_longer(self):
        for height, chosen in ((14, 57.3), (30, 50)):
            with self.subTest(height=height):
                lines = [road((0, 0), (50, 0)), road((0, 0), (25, height), (50, 0))]
                _, links = run(lines, [(0, 0), (50, 0)], cost=[1.4, 1.0])
                self.assertEqual(pairs(links), [(0, 1)])
                self.assertAlmostEqual(links[0].km, chosen, delta=1.5)

    def test_highway_past_a_small_town_stays(self):
        # Городок в стороне от шоссе ближе к его середине, чем оба больших города.
        towns = [(0, 0), (200, 0), (100, 30)]
        lines = [
            road((0, 0), (200, 0)), road((0, 0), (100, 30)), road((200, 0), (100, 30)),
            road((100, 0), (100, 30)),
        ]
        _, links = run(lines, towns)
        self.assertAlmostEqual(distance(links, 0, 1), 208.8, delta=2)
        _, links = run(lines, towns, large=[2])
        self.assertAlmostEqual(distance(links, 0, 1), 200, delta=2)


if __name__ == "__main__":
    unittest.main()
