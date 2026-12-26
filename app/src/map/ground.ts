/**
 * Суша: чья она, где спорная зона, что перешло из рук в руки, рельеф.
 *
 * Очертания берутся из фигур сценария, поэтому берег чёткий на любом масштабе. Раскраску считает
 * видеокарта по полю контроля: один байт на клетку, 0 — клетка закрыта, 128 — силы равны.
 */
import type { CustomLayerInterface, CustomRenderMethodInput, Map } from "maplibre-gl";
import type { Mesh } from "../lib/shapes";
import { WORLD_M } from "../lib/plane";
import { rgb, tones } from "./tones";

const VERTEX = `#version 300 es
uniform mat4 u_matrix;
in vec4 a_vertex;
out vec2 v_place;
flat out vec2 v_state;
void main() {
  v_place = a_vertex.xy;
  v_state = a_vertex.zw;
  gl_Position = u_matrix * vec4(a_vertex.xy, 0.0, 1.0);
}`;

const FRAGMENT = `#version 300 es
precision highp float;
precision highp sampler2D;
in vec2 v_place;
flat in vec2 v_state;
uniform sampler2D u_field;
uniform sampler2D u_base;
uniform sampler2D u_light;
uniform float u_cell;
uniform float u_ratio;
uniform bool u_relief;
uniform bool u_contested;
uniform vec3 u_closed;
uniform vec3 u_plus;
uniform vec3 u_minus;
uniform vec3 u_plusWon;
uniform vec3 u_minusWon;
out vec4 color;

// Поле в точке: от −1 до 1. Закрытые клетки не учитываются, иначе у моря земля меняла бы цвет.
float control(sampler2D field) {
  ivec2 size = textureSize(field, 0);
  vec2 at = vec2(v_place.x, -v_place.y) / u_cell + vec2(size) * 0.5 - 0.5;
  ivec2 corner = ivec2(floor(at));
  vec2 part = at - floor(at);
  float sum = 0.0;
  float weight = 0.0;
  for (int i = 0; i < 4; i++) {
    ivec2 step = ivec2(i & 1, i >> 1);
    float value = texelFetch(field, clamp(corner + step, ivec2(0), size - 1), 0).r * 255.0;
    if (value > 0.5) {
      vec2 near = mix(1.0 - part, part, vec2(step));
      float w = near.x * near.y + 1e-4;
      sum += w * (value - 128.0) / 127.0;
      weight += w;
    }
  }
  if (weight > 0.0) return sum / weight;
  // Коса или островок, где нет ни одной своей клетки: берётся ближайшая открытая.
  ivec2 middle = ivec2(floor(at + 0.5));
  for (int r = 1; r <= 4; r++) {
    for (int y = -r; y <= r; y++) {
      for (int x = -r; x <= r; x++) {
        if (max(abs(x), abs(y)) != r) continue;
        ivec2 cell = clamp(middle + ivec2(x, y), ivec2(0), size - 1);
        float value = texelFetch(field, cell, 0).r * 255.0;
        if (value > 0.5) return (value - 128.0) / 127.0;
      }
    }
  }
  return v_state.x;
}

void main() {
  vec3 tone = u_closed;
  if (v_state.x != 0.0) {
    float now = control(u_field);
    float before = control(u_base);
    float pixel = max(fwidth(now), 1e-4);
    float plus = clamp(now / pixel + 0.5, 0.0, 1.0);
    bool won = now * before < 0.0;
    vec3 own = won ? u_plusWon : u_plus;
    vec3 other = won ? u_minusWon : u_minus;
    if (v_state.y > 0.5) other = mix(u_closed, other, 0.5);
    tone = mix(other, own, plus);
    if (u_contested) {
      // Штрих двух цветов: обе стороны здесь сильны. На мелком масштабе он превратился бы в рябь.
      float stripe = fract((gl_FragCoord.x + gl_FragCoord.y) / (9.0 * u_ratio));
      float edge = 1.0 / (9.0 * u_ratio);
      float ink = smoothstep(0.0, edge, stripe) * (1.0 - smoothstep(0.42, 0.42 + edge, stripe));
      float zone = clamp((0.5 - abs(now)) / pixel + 0.5, 0.0, 1.0);
      float room = 1.0 - smoothstep(0.05, 0.12, pixel);
      tone = mix(tone, mix(own, other, plus), ink * zone * room);
    }
  }
  if (u_relief) {
    ivec2 size = textureSize(u_light, 0);
    vec2 at = vec2(v_place.x, -v_place.y) / (u_cell * vec2(size)) + 0.5;
    float light = texture(u_light, at).r * 2.0 - 1.0;
    tone *= light < 0.0 ? 1.0 + light * 0.34 : 1.0 + light * 0.07;
  }
  color = vec4(tone, 1.0);
}`;

const UNIFORMS = [
  "u_matrix",
  "u_field",
  "u_base",
  "u_light",
  "u_cell",
  "u_ratio",
  "u_relief",
  "u_contested",
  "u_closed",
  "u_plus",
  "u_minus",
  "u_plusWon",
  "u_minusWon",
] as const;

type Picture = { bytes: Uint8Array; changed: boolean };

export class Ground implements CustomLayerInterface {
  readonly id = "ground";
  readonly type = "custom";
  #relief = true;
  #contested = true;
  #map: Map | null = null;
  #program: WebGLProgram | null = null;
  #uniforms = {} as Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>;
  #array: WebGLVertexArrayObject | null = null;
  #buffers: (WebGLBuffer | null)[] = [];
  #textures: (WebGLTexture | null)[] = [];
  /** Поле в показанный день, поле в день сравнения, освещённость склонов. */
  #pictures: [Picture, Picture, Picture];

  constructor(
    readonly mesh: Mesh,
    readonly columns: number,
    readonly rows: number,
    readonly cellM: number,
    light: Uint8Array | null,
  ) {
    const blank = () => ({ bytes: new Uint8Array(columns * rows), changed: true });
    this.#pictures = [blank(), blank(), blank()];
    if (light) this.#pictures[2].bytes = light;
    else this.#relief = false;
  }

  switch(on: { relief: boolean; contested: boolean }): void {
    this.#relief = on.relief && this.#pictures[2].bytes.some((light) => light > 0);
    this.#contested = on.contested;
    this.#map?.triggerRepaint();
  }

  show(field: Uint8Array, base: Uint8Array): void {
    [field, base].forEach((bytes, i) => {
      const picture = this.#pictures[i]!;
      if (picture.bytes !== bytes) this.#pictures[i] = { bytes, changed: true };
    });
    this.#map?.triggerRepaint();
  }

  onAdd(map: Map, gl: WebGL2RenderingContext): void {
    this.#map = map;
    const program = gl.createProgram();
    for (const [kind, text] of [
      [gl.VERTEX_SHADER, VERTEX],
      [gl.FRAGMENT_SHADER, FRAGMENT],
    ] as const) {
      const shader = gl.createShader(kind)!;
      gl.shaderSource(shader, text);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      const log = gl.getAttachedShaders(program)?.map((s) => gl.getShaderInfoLog(s));
      throw new Error(`суша не рисуется: ${gl.getProgramInfoLog(program)} ${log?.join(" ")}`);
    }
    this.#program = program;
    for (const name of UNIFORMS) this.#uniforms[name] = gl.getUniformLocation(program, name);

    this.#array = gl.createVertexArray();
    gl.bindVertexArray(this.#array);
    this.#buffers = [gl.createBuffer(), gl.createBuffer()];
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#buffers[0]!);
    gl.bufferData(gl.ARRAY_BUFFER, this.mesh.vertices, gl.STATIC_DRAW);
    const at = gl.getAttribLocation(program, "a_vertex");
    gl.enableVertexAttribArray(at);
    gl.vertexAttribPointer(at, 4, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, this.#buffers[1]!);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, this.mesh.triangles, gl.STATIC_DRAW);
    gl.bindVertexArray(null);
    this.#textures = this.#pictures.map((picture) => {
      picture.changed = true;
      return gl.createTexture();
    });
  }

  render(gl: WebGL2RenderingContext, input: CustomRenderMethodInput): void {
    const uniforms = this.#uniforms;
    gl.useProgram(this.#program);
    this.#pictures.forEach((picture, i) => {
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, this.#textures[i]!);
      if (!picture.changed) return;
      picture.changed = false;
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      const size = [this.columns, this.rows] as const;
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, ...size, 0, gl.RED, gl.UNSIGNED_BYTE, picture.bytes);
      const smooth = i === 2 ? gl.LINEAR : gl.NEAREST;
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, smooth);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, smooth);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    });
    gl.uniform1i(uniforms.u_field, 0);
    gl.uniform1i(uniforms.u_base, 1);
    gl.uniform1i(uniforms.u_light, 2);
    gl.uniformMatrix4fv(uniforms.u_matrix, false, placed(input.defaultProjectionData.mainMatrix));
    gl.uniform1f(uniforms.u_cell, this.cellM);
    gl.uniform1f(uniforms.u_ratio, this.#map?.getPixelRatio() ?? 1);
    gl.uniform1i(uniforms.u_relief, Number(this.#relief));
    gl.uniform1i(uniforms.u_contested, Number(this.#contested));
    gl.uniform3fv(uniforms.u_closed, rgb(tones.land));
    gl.uniform3fv(uniforms.u_plus, rgb(tones.plusLand));
    gl.uniform3fv(uniforms.u_minus, rgb(tones.minusLand));
    gl.uniform3fv(uniforms.u_plusWon, rgb(tones.plusWon));
    gl.uniform3fv(uniforms.u_minusWon, rgb(tones.minusWon));
    // Проверку глубины включает карта: иначе суша закрыла бы озёра, нарисованные раньше неё.
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(this.#array);
    gl.drawElements(gl.TRIANGLES, this.mesh.triangles.length, gl.UNSIGNED_INT, 0);
    gl.bindVertexArray(null);
  }

  onRemove(_map: Map, gl: WebGL2RenderingContext): void {
    gl.deleteProgram(this.#program);
    gl.deleteVertexArray(this.#array);
    for (const buffer of this.#buffers) gl.deleteBuffer(buffer);
    for (const texture of this.#textures) gl.deleteTexture(texture);
    this.#map = null;
  }
}

/** Матрица для метров театра вместо координат Меркатора: X = 0,5 + x / S, Y = 0,5 − y / S. */
function placed(matrix: ArrayLike<number>): Float32Array {
  const m = Array.from(matrix);
  for (let row = 0; row < 4; row++) {
    const [x, y] = [m[row]!, m[4 + row]!];
    m[row] = x / WORLD_M;
    m[4 + row] = -y / WORLD_M;
    m[12 + row] = m[12 + row]! + (x + y) / 2;
  }
  return new Float32Array(m);
}

/**
 * Освещённость склонов с северо-запада, 128 у ровного места.
 *
 * Клетка в километр сглаживает рельеф, поэтому уклоны усилены, а у самых крутых ограничены.
 */
export function light(heights: Int16Array, columns: number, rows: number, cellM: number) {
  const bytes = new Uint8Array(columns * rows);
  const at = (x: number, y: number) =>
    heights[Math.min(Math.max(y, 0), rows - 1) * columns + Math.min(Math.max(x, 0), columns - 1)]!;
  for (let y = 0; y < rows; y++) {
    for (let x = 0; x < columns; x++) {
      const east = (at(x + 1, y) - at(x - 1, y)) / (2 * cellM);
      const south = (at(x, y + 1) - at(x, y - 1)) / (2 * cellM);
      bytes[y * columns + x] = 128 + 127 * Math.tanh((east + south) * 14);
    }
  }
  return bytes;
}
