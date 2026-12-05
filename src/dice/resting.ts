// Кубы в лотке до броска: спокойная раскладка набранных кубов, сверху — наибольшее значение
// (решение 30.11.2026). Пирамидка рядами от игрока вглубь лотка: пять кубов — четыре и один.
// d100 — две одинаковые пирамидки: единицы и, отдельно рядом, кубы десятков.

import { createDieShape, upIndex, valuesShowing, type DieKind, type DieShape, type Quat, type Vec3 } from "./geometry.ts";
import type { TrayBounds } from "./simulate.ts";

/** Ряды пирамидки для 1–10 кубов: первый ряд — ближний к игроку. */
const ROWS: Record<number, number[]> = {
  1: [1],
  2: [2],
  3: [2, 1],
  4: [3, 1],
  5: [4, 1],
  6: [3, 2, 1],
  7: [4, 2, 1],
  8: [4, 3, 1],
  9: [4, 3, 2],
  10: [4, 3, 2, 1],
};

export interface RestingDie {
  shape: DieShape;
  position: Vec3;
  quaternion: Quat;
  /** Разметка значений: сверху — наибольшее. */
  values: number[];
}

function multiply(a: Quat, b: Quat): Quat {
  const [ax, ay, az, aw] = a;
  const [bx, by, bz, bw] = b;
  return [
    aw * bx + ax * bw + ay * bz - az * by,
    aw * by - ax * bz + ay * bw + az * bx,
    aw * bz + ax * by - ay * bx + az * bw,
    aw * bw - ax * bx - ay * by - az * bz,
  ];
}

/** Поворот, переводящий единичный вектор `from` в `to`. */
function between(from: Vec3, to: Vec3): Quat {
  const dot = from[0] * to[0] + from[1] * to[1] + from[2] * to[2];
  if (dot < -0.9999) return [1, 0, 0, 0];
  const c: Vec3 = [from[1] * to[2] - from[2] * to[1], from[2] * to[0] - from[0] * to[2], from[0] * to[1] - from[1] * to[0]];
  const q: Quat = [c[0], c[1], c[2], 1 + dot];
  const n = Math.hypot(...q);
  return [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
}

/** Куб лежит на грани 0 (d4 — гранью вниз), чуть повёрнут вокруг вертикали. */
function lying(kind: DieKind, yaw: number, top: number): Omit<RestingDie, "position"> & { lift: number } {
  const shape = createDieShape(kind);
  const normal = shape.normals[0] ?? [0, 1, 0];
  const center = shape.centers[0] ?? [0, 1, 0];
  const target: Vec3 = kind === "d4" ? [0, -1, 0] : [0, 1, 0];
  const turn: Quat = [0, Math.sin(yaw / 2), 0, Math.cos(yaw / 2)];
  const quaternion = multiply(turn, between(normal, target));
  // Высота центра над полом — расстояние от центра до плоскости грани.
  const lift = Math.abs(center[0] * normal[0] + center[1] * normal[1] + center[2] * normal[2]);
  const up = upIndex(shape, quaternion);
  return { shape, quaternion, values: valuesShowing(shape, up, top), lift };
}

/** Позиции пирамидки из `count` кубов с центром в (cx, cz). */
function pyramid(count: number, cx: number, cz: number, step: number): [number, number][] {
  const rows = ROWS[Math.min(10, Math.max(1, count))] ?? [1];
  // Ряды плотно, как укладываются шары: со сдвигом на полкуба — ближе (0,87), без сдвига — на куб.
  const gaps = rows.slice(1).map((n, r) => ((rows[r] ?? 0) - n) % 2 === 1 ? 0.87 : 1);
  const depth = gaps.reduce((a, b) => a + b, 0) * step;
  const out: [number, number][] = [];
  let z = cz + depth / 2;
  rows.forEach((n, r) => {
    if (r > 0) z -= (gaps[r - 1] ?? 1) * step;
    for (let i = 0; i < n; i++) out.push([cx + (i - (n - 1) / 2) * step, z]);
  });
  return out.slice(0, count);
}

/**
 * Раскладка набранных кубов. `kinds` — как для броска: у d100 пары «десятки, единицы».
 * Наибольшее значение сверху: у d20 — 20, у d100 — «00» и «0» (100).
 */
export function restingLayout(kinds: DieKind[], bounds: TrayBounds): RestingDie[] {
  const tens = kinds.filter((k) => k === "d10_tens").length;
  const units = kinds.filter((k) => k !== "d10_tens");
  const groups: { kind: DieKind; count: number }[] = [];
  if (units.length > 0) groups.push({ kind: units[0] as DieKind, count: units.length });
  if (tens > 0) groups.push({ kind: "d10_tens", count: tens });
  const width = bounds.halfWidth * 2 - 1.2;
  const deep = bounds.halfDepth * 2 - 1.2;
  const rowsOf = (n: number) => ROWS[Math.min(10, Math.max(1, n))] ?? [1];
  const widest = Math.max(...groups.map((g) => rowsOf(g.count)[0] ?? 1));
  const tallest = Math.max(...groups.map((g) => rowsOf(g.count).length));
  // Две группы (d100) — рядом, а если тесно — единицы ближе к игроку, десятки за ними.
  const side = Math.min(1.8, width / (groups.length * widest + (groups.length - 1) * 0.6), deep / (tallest + 0.3));
  const stacked =
    groups.length > 1 ? Math.min(1.8, width / widest, deep / (groups.length * tallest + 0.6)) : 0;
  const behind = stacked > side;
  const step = behind ? stacked : side;
  const out: RestingDie[] = [];
  groups.forEach((g, gi) => {
    const cx = groups.length === 1 || behind ? 0 : (gi === 0 ? -1 : 1) * (width / 4);
    const groupDepth = tallest * step;
    const cz = behind ? (gi === 0 ? 1 : -1) * (groupDepth / 2 + step * 0.2) : 0.6;
    pyramid(g.count, cx, cz, step).forEach(([x, z], i) => {
      const top = g.kind === "d10_tens" || g.kind === "d10" ? 10 : createDieShape(g.kind).sides;
      const die = lying(g.kind, ((i * 37 + gi * 11) % 30 - 15) * (Math.PI / 180), top);
      out.push({ shape: die.shape, quaternion: die.quaternion, values: die.values, position: [x, die.lift, z] });
    });
  });
  return out;
}
