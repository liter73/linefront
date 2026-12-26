/** Цвета карты. Обе стороны одинаково насыщены и одинаково светлы: карта ни за кого не болеет. */
export const tones = {
  water: "#c3d6de",
  waterEdge: "#7f9fae",
  waterName: "#3d6478",
  land: "#e5e7e0",
  table: "#cfd5d4",
  paper: "#f2f4f1",
  ink: "#1d2b33",
  plus: "#2a5c9c",
  plusLand: "#b3c9e2",
  plusWon: "#7da5d6",
  minus: "#a43c2b",
  minusLand: "#e4bbae",
  minusWon: "#d58a76",
  mark: "#e0a100",
} as const;

/** Цвет `#rrggbb` тремя числами от 0 до 1. */
export function rgb(tone: string): [number, number, number] {
  const part = (from: number) => parseInt(tone.slice(from, from + 2), 16) / 255;
  return [part(1), part(3), part(5)];
}
