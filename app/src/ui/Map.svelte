<script lang="ts">
  import "maplibre-gl/dist/maplibre-gl.css";
  import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?url";
  import * as maplibre from "maplibre-gl";
  import type { GeoJSONSource, LayerSpecification, MapMouseEvent } from "maplibre-gl";
  import { untrack } from "svelte";
  import type { World } from "../lib/world.svelte";
  import { boxOf, toMap } from "../lib/plane";
  import { landMesh } from "../lib/shapes";
  import { Ground, light } from "../map/ground";
  import { icons } from "../map/icons";
  import { lines, mapStyle, nothing, pieces } from "../map/style";
  import type { LayerName, View } from "../lib/view.svelte";

  let { world, view }: { world: World; view: View } = $props();

  maplibre.setWorkerUrl(new URL(workerUrl, location.href).href);

  /** Слои карты, которыми управляет каждая строка списка «Слои». */
  const PARTS: Partial<Record<LayerName, string[]>> = {
    sites: ["junctions", "towns", "works", "town-names", "junction-names"],
    road: ["road"],
    rail: ["rail", "rail-ties"],
    regions: ["regions"],
    base: ["base"],
  };

  /** Сколько раз карта подготовлена к рисованию: после сбоя видеокарты она готовится заново. */
  let prepared = $state(0);
  let map: maplibre.Map;
  let ground: Ground;
  /** Кто держит объекты на уже нарисованной карте. */
  let shown: number[] = [];

  function create(container: HTMLDivElement) {
    return untrack(() => {
      const { columns, rows, cellM, states } = world.map;
      const [halfWidth, halfHeight] = [(columns * cellM) / 2, (rows * cellM) / 2];
      const heights = world.heights;
      const shade = heights.length > 0 ? light(heights, columns, rows, cellM) : null;
      ground = new Ground(landMesh(states), columns, rows, cellM, shade);
      // Первый взгляд — на линию фронта: ради неё карту и открывают.
      const [west, south, east, north] = boxOf(world.day.line.length ? world.day.line : [[-halfWidth, -halfHeight, halfWidth, halfHeight]]);
      const margin = 1.12;
      const [x, y] = [(west + east) / 2, (south + north) / 2];
      const [dx, dy] = [((east - west) / 2) * margin, ((north - south) / 2) * margin];
      const settings: maplibre.MapOptions = {
        container,
        style: mapStyle(world.map),
        bounds: [toMap(x - dx, y - dy), toMap(x + dx, y + dy)],
        maxBounds: [toMap(-halfWidth * 1.6, -halfHeight * 1.6), toMap(halfWidth * 1.6, halfHeight * 1.6)],
        maxZoom: 11.5,
        renderWorldCopies: false,
        attributionControl: false,
        dragRotate: false,
        pitchWithRotate: false,
        touchPitch: false,
        canvasContextAttributes: { antialias: true },
        fadeDuration: 120,
      };
      try {
        map = new maplibre.Map(settings);
      } catch {
        // Остальное окно работает и без карты, поэтому это не повод закрывать мир.
        world.problem =
          "Карту нарисовать не удалось: видеокарта или её драйвер не поддерживает WebGL 2. " +
          "Обновите драйвер видеокарты. Площади, события и лента дат работают и без карты.";
        return;
      }
      world.drawing = true;
      map.touchZoomRotate.disableRotation();
      map.keyboard.disableRotation();
      for (const [name, image] of icons()) map.addImage(name, image, { sdf: true });
      map.on("style.load", () => {
        map.addLayer(ground as unknown as LayerSpecification, "regions");
        shown = [];
        prepared += 1;
      });
      for (const start of ["render", "movestart"] as const) map.on(start, () => (world.drawing = true));
      map.on("idle", () => (world.drawing = false));
      map.on("click", (event) => (world.site = siteAt(event)));
      map.on("mousemove", (event) => {
        map.getCanvas().style.cursor = siteAt(event) === null ? "" : "pointer";
      });
      view.attach(map);
      return () => map.remove();
    });
  }

  /** Объект под указателем. Попадать точно в кружок не обязательно. */
  function siteAt({ point }: MapMouseEvent): number | null {
    if (!prepared || !view.layers.sites) return null;
    for (const reach of [1, 7]) {
      const [x, y] = [point.x, point.y];
      const box: [[number, number], [number, number]] = [
        [x - reach, y - reach],
        [x + reach, y + reach],
      ];
      const [found] = map.queryRenderedFeatures(box, { layers: PARTS.sites! });
      if (found) return Number(found.id);
    }
    return null;
  }

  /** Карте показали новое. Первый кадр будет позже, но занята она уже сейчас. */
  function redraw() {
    world.drawing = true;
    map.triggerRepaint();
  }

  $effect(() => {
    if (!prepared) return;
    const { day, base } = world;
    redraw();
    ground.show(day.field, base.field);
    const source = (name: string) => map.getSource(name) as GeoJSONSource;
    source("front").setData(pieces(day.line));
    source("edges").setData(lines([...day.edges[0], ...day.edges[1]]));
    source("base").setData(day === base ? nothing : lines(base.line));
  });

  $effect(() => {
    if (!prepared) return;
    world.day.control.forEach((control, id) => {
      if (shown[id] !== control) map.setFeatureState({ source: "sites", id }, { control });
    });
    shown = world.day.control;
    redraw();
  });

  $effect(() => {
    if (!prepared) return;
    for (const [name, parts] of Object.entries(PARTS)) {
      const visibility = view.layers[name as LayerName] ? "visible" : "none";
      for (const part of parts) map.setLayoutProperty(part, "visibility", visibility);
    }
    ground.switch({ relief: view.layers.relief, contested: view.layers.contested });
    redraw();
  });

  $effect(() => {
    if (!prepared) return;
    const filter = ["==", ["id"], world.site ?? -1] as unknown as maplibre.FilterSpecification;
    map.setFilter("picked", filter);
    map.setFilter("picked-dot", filter);
    redraw();
  });
</script>

<div class="map" aria-busy={world.drawing} {@attach create}></div>

<style>
  .map {
    position: absolute;
    inset: 0;
  }
</style>
