// Проверка строк бросков без кубов в ответе мастера (0.11.3): `npm test`.
import assert from "node:assert/strict";
import { bareRollLines, bareRollNote } from "../src/lib/rolls.ts";

const raw = [
  "Он бьёт.",
  "атака: Незнакомец в зелёном плаще → Рейнар",
  "Удар попадает.",
  "урон: Незнакомец в зелёном плаще",
  "**урон:** Йост получает 5",
  "[[1d20+4 | атака: Вор → Брам]]",
  "🎲 Бросок: атака: Булава — d20",
  "Бросайте атаку Мистическим зарядом.",
  '```engine\n{"cmd":"x","note":"атака: y"}\n```',
].join("\n\n");
const lines = bareRollLines(raw);
assert.deepEqual(lines, [
  "атака: Незнакомец в зелёном плаще → Рейнар",
  "урон: Незнакомец в зелёном плаще",
  "урон: Йост получает 5",
]);
assert.match(bareRollNote(lines), /Перепиши ход/);
assert.deepEqual(bareRollLines("Он рубит [[1d8+3 | урон: Вор]] и уходит."), []);
// Обычная фраза рассказа — не строка броска.
assert.deepEqual(bareRollLines("Атака не удалась: он промахнулся словами."), []);
console.log("rolls: ok");
