/** Знаки объектов. Форма рисуется белым по прозрачному, цвет задаёт карта. */
import type { SiteKind } from "../lib/desk";

const SIZE = 40;

const drawings: Partial<Record<SiteKind, (c: CanvasRenderingContext2D) => void>> = {
  // Якорь.
  Port(c) {
    c.lineWidth = 3.6;
    c.beginPath();
    c.arc(20, 9.5, 3.4, 0, 7);
    c.moveTo(20, 13);
    c.lineTo(20, 33);
    c.moveTo(13, 18);
    c.lineTo(27, 18);
    c.stroke();
    c.beginPath();
    c.arc(20, 21.5, 11.5, 0.12 * Math.PI, 0.88 * Math.PI);
    c.stroke();
  },
  // Молния.
  PowerPlant(c) {
    c.beginPath();
    for (const [x, y] of [
      [23, 5],
      [10, 23],
      [18.5, 23],
      [16, 35],
      [30, 16],
      [21, 16],
    ] as const) {
      c.lineTo(x, y);
    }
    c.closePath();
    c.fill();
  },
  // Цех с пилообразной крышей.
  Industry(c) {
    c.beginPath();
    for (const [x, y] of [
      [6, 32],
      [6, 14],
      [15, 21],
      [15, 14],
      [24, 21],
      [24, 14],
      [34, 21],
      [34, 32],
    ] as const) {
      c.lineTo(x, y);
    }
    c.closePath();
    c.fill();
  },
};

/** Знаки в виде полей расстояний: так карта может перекрашивать их и обводить. */
export function icons(): [SiteKind, ImageData][] {
  return Object.entries(drawings).map(([kind, draw]) => {
    const canvas = new OffscreenCanvas(SIZE, SIZE);
    const c = canvas.getContext("2d")!;
    c.fillStyle = c.strokeStyle = "#fff";
    c.lineJoin = c.lineCap = "round";
    draw(c as unknown as CanvasRenderingContext2D);
    return [kind as SiteKind, distances(c.getImageData(0, 0, SIZE, SIZE))];
  });
}

/** Поле расстояний до края знака: 192 на самом краю, больше внутри, 8 точек на весь разброс. */
function distances(image: ImageData): ImageData {
  const { width, height, data } = image;
  const inside = (x: number, y: number) =>
    x >= 0 && y >= 0 && x < width && y < height && data[(y * width + x) * 4 + 3]! > 127;
  const out = new ImageData(width, height);
  const reach = 8;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const own = inside(x, y);
      let nearest = reach;
      for (let dy = -reach; dy <= reach; dy++) {
        for (let dx = -reach; dx <= reach; dx++) {
          if (inside(x + dx, y + dy) !== own) nearest = Math.min(nearest, Math.hypot(dx, dy));
        }
      }
      const signed = (own ? nearest - 0.5 : 0.5 - nearest) / reach;
      out.data[(y * width + x) * 4 + 3] = Math.max(0, Math.min(255, 192 + signed * 255));
    }
  }
  return out;
}
