declare module "polylabel" {
  /** Центр самого большого круга, который помещается в многоугольник. */
  export default function polylabel(rings: number[][][], precision?: number): [number, number];
}
