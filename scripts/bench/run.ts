// Прогон набора записанных ходов на модели мастера (H7, пак 0.12.0).
//
// Каждая ситуация из cases.json: подготовка (команды движка поверх кампании «Дом Стрэндж»),
// прошлый ход для истории и заявка игрока. Ход идёт тем же порядком, что в веб-версии
// (`sendInPage` в App.tsx): контекст → круги бросков → пул → команды → повтор отказов → проверка
// хода. Модель — Claude по API, запрос как у веб-версии со своим ключом (browserAi.ts).
//
// Запуск (нужен собранный src/generated/engine-web.js и ключ):
//   ANTHROPIC_API_KEY=… node --experimental-strip-types scripts/bench/run.ts [--runs 3] [--cases a,b] [--model claude-haiku-5-5] [--out bench-out]
//   [--effort low|medium|high] — глубина размышлений (H6); [--examples scripts/bench/examples.md] — образцы ходов
//   после кодекса (H8). Системные части — как в игре: каждая своим блоком кэша на час (H5).
// Результат: <out>/report.md (таблица и итоги) и <out>/results.json (ответы целиком).

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import * as generated from "../../src/generated/engine-web.js";
import { createWebEngine, type WebEngine, type WebEngineModule } from "../../src/lib/webBridge.ts";
import { bareRollLines, joinRounds } from "../../src/lib/rolls.ts";

interface Case {
  id: string;
  title: string;
  /** Команды движка до хода (JSON-объекты команд мастера). */
  setup: Record<string, unknown>[];
  /** Прошлый ход: заявка и ответ мастера (как мастер его написал). */
  history?: { player: string; master: string }[];
  player: string;
  /** Куб инициативы героя (d20): бой начат, очередь героя уже в бою. */
  heroInitiative?: number;
  /** Что смотреть в этой ситуации — для отчёта. */
  watch: string;
}

interface Action {
  ok: boolean;
  summary: string;
}
interface Roll {
  who: string;
  what: string;
  total: number;
  line: string;
  dice: number[];
}
interface Usage {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
}

const MAX_ROLL_ROUNDS = 3;
const args = process.argv.slice(2);
const opt = (name: string, def: string) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 && args[i + 1] ? args[i + 1]! : def;
};
const runs = Math.max(1, Number(opt("runs", "3")));
const model = opt("model", "claude-haiku-5-5");
const outDir = opt("out", "bench-out");
const effort = opt("effort", "");
const examplesPath = opt("examples", "");
const examples = examplesPath ? readFileSync(examplesPath, "utf8").trim() : "";
const only = opt("cases", "").split(",").map((s) => s.trim()).filter(Boolean);
const key = process.env.ANTHROPIC_API_KEY ?? "";
if (!key) {
  console.error("Нет ANTHROPIC_API_KEY");
  process.exit(1);
}

const cases = (JSON.parse(readFileSync(new URL("./cases.json", import.meta.url), "utf8")) as { cases: Case[] }).cases.filter(
  (c) => only.length === 0 || only.includes(c.id),
);

/** Запрос к Claude как в игре: системные части — блоками с меткой кэша на час. */
async function gen(system: string[], dialog: { role: "player" | "master"; text: string }[], usage: Usage): Promise<string> {
  const messages = dialog.map((m) => ({ role: m.role === "player" ? "user" : "assistant", content: m.text.trim() }));
  if (messages.at(-1)?.role === "assistant") messages.push({ role: "user", content: "Продолжай." });
  for (let attempt = 0; ; attempt++) {
    const res = await fetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "x-api-key": key,
        "anthropic-version": "2023-06-01",
        "anthropic-beta": "extended-cache-ttl-2025-04-11",
      },
      body: JSON.stringify({
        model,
        max_tokens: 8192,
        system: system.filter((t) => t.trim()).map((text) => ({ type: "text", text, cache_control: { type: "ephemeral", ttl: "1h" } })),
        messages,
        ...(effort ? { output_config: { effort } } : {}),
      }),
    });
    if ((res.status === 429 || res.status >= 500) && attempt < 4) {
      await new Promise((r) => setTimeout(r, 5000 * (attempt + 1)));
      continue;
    }
    const body = (await res.json()) as {
      content?: { type: string; text?: string }[];
      usage?: { input_tokens?: number; output_tokens?: number; cache_read_input_tokens?: number; cache_creation_input_tokens?: number };
      error?: { message?: string };
    };
    if (!res.ok) throw new Error(`Claude ${res.status}: ${body.error?.message ?? ""}`);
    usage.input += body.usage?.input_tokens ?? 0;
    usage.output += body.usage?.output_tokens ?? 0;
    usage.cacheRead += body.usage?.cache_read_input_tokens ?? 0;
    usage.cacheWrite += body.usage?.cache_creation_input_tokens ?? 0;
    return (body.content ?? []).filter((p) => p.type === "text").map((p) => p.text ?? "").join("");
  }
}

/** Как repairRequest в engine.ts (тот модуль тянет Tauri и в Node не грузится). */
function repairRequest(actions: Action[]): string | null {
  const failed = actions.filter((a) => !a.ok);
  if (failed.length === 0) return null;
  return (
    "[ДВИЖОК] Эти команды не выполнены:\n" +
    failed.map((a) => `- ${a.summary}`).join("\n") +
    '\nПришли ТОЛЬКО исправленные команды в одном блоке ```engine, без рассказа. Формат — по кодексу: временные хиты — {"cmd":"hp","character":"…","temp":N}, id ресурсов — из «листы». Если команда не нужна — ответь пустым блоком ```engine```.'
  );
}

/** Бой из сейва: активные бойцы, кроме героя. */
function combatFighters(engine: WebEngine): { name: string; side: string; notes: string; status: string }[] {
  const save = engine.call<{ combat?: { fighters?: { name: string; side: string; notes: string; status: string }[] } }>({
    cmd: "save_state",
  });
  return save.combat?.fighters ?? [];
}

const NUM: Record<string, number> = { одну: 1, одна: 1, две: 2, два: 2, три: 3, четыре: 4, пять: 5, шесть: 6 };
/** Атак за ход по строке «Мультиатака: … совершает три атаки …» в заметке бойца. */
function perTurn(notes: string): number {
  const multi = /Мультиатака:([^;]*)/.exec(notes)?.[1] ?? "";
  const first = multi.split(". ")[0] ?? "";
  let n = 0;
  for (const m of first.matchAll(/(\S+) атак/g)) n += NUM[m[1]!.toLowerCase()] ?? 0;
  return n || 1;
}

interface Result {
  case: string;
  run: number;
  ok: boolean;
  error?: string;
  ms: number;
  usage: Usage;
  requests: number;
  refusals: string[];
  repaired: boolean;
  checked: boolean;
  /** Просьба проверки хода (время или место разошлись со сценой). */
  checkNote?: string;
  bare: string[];
  fabricated: string[];
  attacks: number;
  hitsWithoutDamage: string[];
  silentFighters: string[];
  shortMultiattack: string[];
  ifHits: number;
  /** Бойцы с готовыми атаками не сходили — игра переспросила бы ход (0.12.0). */
  reask: boolean;
  text: string;
  raw: string[];
}

async function runCase(c: Case, run: number): Promise<Result> {
  const seed = [(run * 7919 + c.id.length * 131) >>> 0, (Date.now() & 0xffff) >>> 0] as const;
  const engine = createWebEngine(generated as unknown as WebEngineModule, seed);
  const started = Date.now();
  const usage: Usage = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
  const raw: string[] = [];
  let requests = 0;
  const result: Result = {
    case: c.id,
    run,
    ok: false,
    ms: 0,
    usage,
    requests: 0,
    refusals: [],
    repaired: false,
    checked: false,
    bare: [],
    fabricated: [],
    attacks: 0,
    hitsWithoutDamage: [],
    silentFighters: [],
    shortMultiattack: [],
    ifHits: 0,
    reask: false,
    text: "",
    raw,
  };
  try {
    // Объявленный бросок героя — после инициативы: она сама объявляется и снимает прежний.
    const asks = c.setup.filter((s) => s.cmd === "expect_roll");
    const setup = c.setup.filter((s) => s.cmd !== "expect_roll");
    if (setup.length) {
      const block = "```engine\n" + setup.map((s) => JSON.stringify(s)).join("\n") + "\n```";
      const prep = engine.call<{ actions: Action[] }>({ cmd: "master_apply", text: `Подготовка.\n${block}`, rolled: [], player: "" });
      const failed = prep.actions.filter((a) => !a.ok);
      if (failed.length) throw new Error(`подготовка: ${failed.map((a) => a.summary).join("; ")}`);
    }
    if (c.heroInitiative) {
      // Инициатива героя — так же, как в игре: объявленный бросок и число игрока.
      engine.call({ cmd: "master_apply", text: '```engine\n{"cmd":"expect_roll","what":"инициатива"}\n```', rolled: [], player: "" });
      engine.call({ cmd: "master_context", query: `d20: ${c.heroInitiative}`, kbExtra: "", twoStep: false, shortSheet: false, narration: "normal" });
      engine.call({ cmd: "master_apply", text: "Очередь боя записана.", rolled: [], player: `d20: ${c.heroInitiative}` });
    }
    if (asks.length) {
      const block = "```engine\n" + asks.map((s) => JSON.stringify(s)).join("\n") + "\n```";
      engine.call({ cmd: "master_apply", text: `Бросайте.\n${block}`, rolled: [], player: "" });
    }
    const ctx = engine.call<{ system: string; system_parts?: string[]; turn: string }>({
      cmd: "master_context",
      query: c.player,
      kbExtra: "",
      twoStep: false,
      shortSheet: false,
      narration: "normal",
    });
    const parts = ctx.system_parts?.length ? [...ctx.system_parts] : [ctx.system];
    if (examples) parts[0] = `${parts[0]}\n\n${examples}`;
    const req = { system: parts, turn: ctx.turn };
    const history: { role: "player" | "master"; text: string }[] = [];
    for (const h of c.history ?? []) history.push({ role: "player", text: h.player }, { role: "master", text: h.master });
    history.push({ role: "player", text: req.turn });
    const rolled: Roll[] = [];
    const prose: string[] = [];
    let carried = "";
    let text = "";
    for (let round = 0; ; round++) {
      text = await gen(req.system, history, usage);
      requests++;
      raw.push(text);
      const r = round < MAX_ROLL_ROUNDS ? engine.call<{ rolls: Roll[]; feedback: string; prose: string; carried: string } | null>({ cmd: "master_rolls", text }) : null;
      if (!r) break;
      rolled.push(...r.rolls);
      if (r.prose) prose.push(r.prose);
      if (r.carried) carried += `${r.carried}\n`;
      history.push({ role: "master", text }, { role: "player", text: r.feedback });
    }
    const pooled = engine.call<{ text: string; rolls: Roll[]; commands: string }>({ cmd: "master_pool", text: joinRounds(prose, text), apply: true });
    rolled.push(...pooled.rolls);
    if (pooled.commands) carried += `${pooled.commands}\n`;
    const turn = engine.call<{ text: string; actions: Action[]; fabricated: string[] }>({
      cmd: "master_apply",
      text: `${pooled.text}\n${carried}`,
      rolled: rolled.flatMap((r) => [...r.dice, r.total]),
      player: c.player,
    });
    result.refusals = turn.actions.filter((a) => !a.ok).map((a) => a.summary);
    const baseLen = history.length;
    const repair = repairRequest(turn.actions);
    if (repair) {
      result.repaired = true;
      history.push({ role: "master", text }, { role: "player", text: repair });
      const fix = await gen(req.system, history, usage);
      requests++;
      raw.push(fix);
      engine.call({ cmd: "master_repair", text: fix });
    }
    const check = engine.call<string | null>({ cmd: "master_turn_check", text: turn.text });
    if (check) {
      result.checked = true;
      result.checkNote = check;
      history.length = baseLen;
      history.push({ role: "master", text }, { role: "player", text: check });
      const fix = await gen(req.system, history, usage);
      requests++;
      raw.push(fix);
      const fixed = engine.call<{ text: string | null }>({ cmd: "master_apply_turn_check", text: fix });
      if (fixed.text) turn.text = fixed.text;
    }
    result.text = turn.text;
    result.fabricated = turn.fabricated;
    result.bare = bareRollLines(raw[0] ?? "");
    result.ifHits = (turn.text.match(/если (удар |атака |он |она )?попад/gi) ?? []).length;
    // Атаки и урон бойцов по строкам бросков движка.
    const attackLines = rolled.map((r) => r.line).filter((l) => / — атака: /.test(l));
    result.attacks = attackLines.length;
    const damageLines = rolled.map((r) => r.line).filter((l) => / — урон/.test(l));
    // Готовая атака (0.12.0) несёт урон в себе — её не считаем.
    const pooledAttacks = rolled.filter((r) => r.what !== "готовая атака").map((r) => r.line).filter((l) => / — атака: /.test(l));
    for (const l of pooledAttacks.filter((l) => /попадание/.test(l))) {
      const actor = l.split(" — ")[0] ?? "";
      if (!damageLines.some((d) => d.startsWith(`${actor} — `))) result.hitsWithoutDamage.push(l);
    }
    // Кто из бойцов боя за ход ни разу не бросал (и сколько атак у противника из мультиатаки).
    for (const f of combatFighters(engine)) {
      if (f.status !== "active" || f.side === "party") continue;
      const mine = attackLines.filter((l) => l.startsWith(`${f.name} — `)).length;
      const any = rolled.some((r) => r.line.startsWith(`${f.name} — `)) || turn.text.includes(`${f.name}: ждёт`);
      if (!any && turn.text.includes(f.name.split(" ")[0] ?? f.name)) result.silentFighters.push(f.name);
      const need = perTurn(f.notes);
      if (mine > 0 && mine < need) result.shortMultiattack.push(`${f.name}: ${mine} из ${need}`);
    }
    try {
      result.reask = Boolean(engine.call<string | null>({ cmd: "prepared_reask", text: raw[0] ?? "" }));
    } catch {
      // До 0.12.0 такой команды нет.
    }
    result.ok = true;
  } catch (e) {
    result.error = e instanceof Error ? e.message : String(e);
  }
  result.ms = Date.now() - started;
  result.requests = requests;
  return result;
}

const results: Result[] = [];
for (const c of cases) {
  for (let run = 1; run <= runs; run++) {
    process.stdout.write(`${c.id} #${run}… `);
    const r = await runCase(c, run);
    results.push(r);
    console.log(r.ok ? `${(r.ms / 1000).toFixed(1)} с` : `ошибка: ${r.error}`);
    // Коротко — в лог прогона: артефакт не всегда можно скачать.
    const flat = (t: string, n: number) => t.replace(/\s+/g, " ").slice(0, n);
    if (r.checkNote) console.log(`   проверка: ${flat(r.checkNote, 220)}`);
    for (const x of r.refusals) console.log(`   отказ: ${flat(x, 220)}`);
    if (r.hitsWithoutDamage.length) console.log(`   без урона: ${flat(r.hitsWithoutDamage.join(" | "), 300)}`);
    console.log(`   рассказ: ${flat(r.text, 700)}`);
  }
}

const sum = (f: (r: Result) => number) => results.reduce((n, r) => n + f(r), 0);
const rows = results.map(
  (r) =>
    `| ${r.case} | ${r.run} | ${r.ok ? "" : "❌ " + (r.error ?? "")} | ${r.requests} | ${r.refusals.length} | ${r.repaired ? "да" : ""} | ${r.checked ? "да" : ""} | ${r.bare.length} | ${r.attacks} | ${r.hitsWithoutDamage.length} | ${r.silentFighters.join(", ")} | ${r.shortMultiattack.join(", ")} | ${r.ifHits} | ${r.fabricated.length} | ${r.usage.input + r.usage.cacheRead + r.usage.cacheWrite} / ${r.usage.output} | ${(r.ms / 1000).toFixed(0)} |`,
);
const cost = (sum((r) => r.usage.input) * 0.1 + sum((r) => r.usage.cacheWrite) * 0.2 + sum((r) => r.usage.cacheRead) * 0.01 + sum((r) => r.usage.output) * 0.5) / 1e6;
const report = [
  `# Прогон ${model}${effort ? `, размышления ${effort}` : ""}${examples ? ", с образцами ходов" : ""}: ${cases.length} ситуаций × ${runs}`,
  "",
  `Ходов: ${results.length}, без ошибки: ${sum((r) => (r.ok ? 1 : 0))}. Запросов к модели: ${sum((r) => r.requests)}. Примерная цена: $${cost.toFixed(3)}.`,
  "",
  "| Итог | Сумма |",
  "|---|---|",
  `| Отказы движка | ${sum((r) => r.refusals.length)} |`,
  `| Повтор отказов | ${sum((r) => (r.repaired ? 1 : 0))} |`,
  `| Проверка хода (время/место) | ${sum((r) => (r.checked ? 1 : 0))} |`,
  `| Голые строки бросков | ${sum((r) => r.bare.length)} |`,
  `| Атак бойцов (тегами) | ${sum((r) => r.attacks)} |`,
  `| Попадание без урона | ${sum((r) => r.hitsWithoutDamage.length)} |`,
  `| Боец в рассказе без броска | ${sum((r) => r.silentFighters.length)} |`,
  `| Мультиатака недобрана | ${sum((r) => r.shortMultiattack.length)} |`,
  `| «Если попадёт» в рассказе | ${sum((r) => r.ifHits)} |`,
  `| Выдуманные броски | ${sum((r) => r.fabricated.length)} |`,
  `| Повтор хода: бойцы не сходили | ${sum((r) => (r.reask ? 1 : 0))} |`,
  "",
  "| Ситуация | № | Ошибка | Запросов | Отказы | Повтор | Проверка | Голые | Атак | Попад. без урона | Без броска | Мультиатака | «Если попадёт» | Выдумано | Токены вход / выход | с |",
  "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
  ...rows,
  "",
].join("\n");
mkdirSync(outDir, { recursive: true });
writeFileSync(`${outDir}/report.md`, report);
writeFileSync(`${outDir}/results.json`, JSON.stringify({ model, runs, cases, results }, null, 1));
console.log(report);
