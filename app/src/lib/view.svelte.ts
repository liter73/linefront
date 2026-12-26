/** Взгляд на карту: масштаб, слои и движение камеры. */
import type { Map } from "maplibre-gl";
import { toMap } from "./plane";

/** Слои, которые можно выключить, в порядке списка. */
export const LAYERS = {
  sites: "Города и объекты",
  road: "Дороги",
  rail: "Железные дороги",
  regions: "Границы областей",
  relief: "Рельеф",
  contested: "Спорная зона",
  base: "Линия в день сравнения",
} as const;
export type LayerName = keyof typeof LAYERS;

export class View {
  zoom = $state(5);
  layers = $state(
    Object.fromEntries(Object.keys(LAYERS).map((name) => [name, true])) as Record<LayerName, boolean>,
  );
  #map: Map | null = null;

  attach(map: Map): void {
    this.#map = map;
    const update = () => (this.zoom = map.getZoom());
    map.on("zoom", update);
    update();
  }

  /** Показывает место, не меняя масштаб без нужды. */
  fly(x: number, y: number): void {
    const zoom = Math.max(this.zoom, 7.5);
    this.#map?.easeTo({ center: toMap(x, y), zoom, duration: 700 });
  }

  scale(step: 1 | -1): void {
    this.#map?.easeTo({ zoom: this.zoom + step, duration: 250 });
  }
}
