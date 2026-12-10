import { useEffect, useRef, useState } from "react";
import { splitPercentile, valuesShowing, type DieKind } from "../dice/geometry";
import { DiceScene } from "../dice/scene";
import { restingLayout } from "../dice/resting";
import { simulateThrow } from "../dice/simulate";
import { errorText, luckyReroll, rollDice, type ResourcePool } from "../lib/engine";
import { DICE, rollCopyText, rollDetail, rollTitle, type DieId, type QueueItem, type RollResult } from "../lib/rolls";
import CopyButton from "./CopyButton";

interface DiceTrayProps {
  enabled: boolean;
  /** Пул «Везунчика» из листа персонажа. */
  lucky: ResourcePool | null;
  onRoll: (roll: RollResult) => void;
  onLuckyChange: (pool: ResourcePool) => void;
  onSendToChat: (text: string) => void;
  /** Очередь бросков, объявленных мастером: группы кубов по порядку. */
  queue: QueueItem[];
  /** Очередь брошена или убрана. */
  onQueueDone: () => void;
}

interface Throw {
  kind: DieKind;
  value: number;
}

/** Кубы для отрисовки: d100 — пара d10 (десятки и единицы). */
function throwsFor(die: DieId, values: number[]): Throw[] {
  if (die === "d100") {
    return values.flatMap((v) => {
      const { tens, units } = splitPercentile(v);
      return [
        { kind: "d10_tens" as const, value: tens },
        { kind: "d10" as const, value: units },
      ];
    });
  }
  return values.map((value) => ({ kind: die, value }));
}

export default function DiceTray({ enabled, lucky, onRoll, onLuckyChange, onSendToChat, queue, onQueueDone }: DiceTrayProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const sceneRef = useRef<DiceScene | null>(null);
  const [die, setDie] = useState<DieId>("d20");
  const [count, setCount] = useState(1);
  const [rolling, setRolling] = useState(false);
  const [last, setLast] = useState<RollResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sceneError, setSceneError] = useState<string | null>(null);

  /** Номер текущей группы очереди; за концом очереди — лоток свободен. */
  const [step, setStep] = useState(0);
  const current = queue[step];
  const queueDoneRef = useRef(false);
  /** Брошенные группы очереди: «В чат» — все заходы одной строкой, когда очередь добросили
   *  (решение владельца 10.12.2026: 12d6 в два захода — первый уходил в чат один). */
  const [parts, setParts] = useState<RollResult[]>([]);
  // Новая очередь от мастера: лоток набирает первую группу.
  useEffect(() => {
    setStep(0);
    const first = queue[0];
    if (first) {
      setParts([]);
      setDie(first.die);
      setCount(first.count);
    } else if (queueDoneRef.current) {
      // Очередь только что добросили — кубы лежат как упали, набор не трогаем.
      queueDoneRef.current = false;
    } else {
      // Мастер ответил без новой просьбы — лоток снова 1 × d20: кубы прошлой просьбы (1d8
      // урона) не путают следующий бросок (0.11.2: спасбросок от смерти брошен d6).
      setParts([]);
      setDie("d20");
      setCount(1);
    }
  }, [queue]);

  const maxCount = DICE.find((d) => d.id === die)?.maxCount ?? 10;
  const sides = DICE.find((d) => d.id === die)?.sides ?? 20;

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    try {
      sceneRef.current = new DiceScene(container);
    } catch (e) {
      setSceneError(`3D недоступно на этом устройстве: ${errorText(e)}`);
    }
    return () => {
      sceneRef.current?.dispose();
      sceneRef.current = null;
    };
  }, []);

  useEffect(() => {
    setCount((c) => Math.min(c, maxCount));
  }, [maxCount]);

  // Набранные кубы лежат в лотке до броска: пирамидка, сверху — наибольшее значение.
  useEffect(() => {
    if (rolling) return;
    const scene = sceneRef.current;
    if (!scene) return;
    const kinds: DieKind[] =
      die === "d100" ? Array.from({ length: count }, () => ["d10_tens", "d10"] as DieKind[]).flat() : Array(count).fill(die);
    scene.showResting(restingLayout(kinds, scene.getBounds()));
    // После броска кубы лежат как упали — раскладка возвращается при смене набора.
  }, [die, count]);

  /** Брошена группа очереди — набирается следующая. */
  function nextInQueue() {
    if (!current) return;
    const next = queue[step + 1];
    setStep(step + 1);
    if (next) {
      setDie(next.die);
      setCount(next.count);
    } else {
      queueDoneRef.current = true;
      onQueueDone();
    }
  }

  async function animate(throws: Throw[]) {
    const scene = sceneRef.current;
    if (!scene || !scene.isVisible()) return;
    const simulation = simulateThrow(
      throws.map((t) => t.kind),
      scene.getBounds(),
    );
    const values = simulation.dice.map((track, i) =>
      valuesShowing(track.shape, track.up, throws[i]?.value ?? 1),
    );
    await scene.play(simulation, values);
  }

  async function roll() {
    setRolling(true);
    setError(null);
    try {
      const result = await rollDice(count, sides);
      const values = result.groups[0]?.values ?? [];
      await animate(throwsFor(die, values));
      const entry = { die, values, total: result.total };
      setLast(entry);
      onRoll(entry);
      if (current && current.die === die && current.count === count) {
        setParts((p) => [...p, entry]);
        nextInQueue();
      } else {
        // Бросок вне очереди — прежние заходы в чат уже не идут.
        setParts([]);
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setRolling(false);
    }
  }

  async function reroll() {
    if (!last) return;
    setRolling(true);
    setError(null);
    try {
      // «Везунчик» по правилам 2024 года: второй куб, берётся больший.
      const result = await luckyReroll();
      onLuckyChange(result.lucky);
      await animate([{ kind: "d20", value: result.value }]);
      const best = Math.max(last.total, result.value);
      const entry = {
        die: "d20" as const,
        values: [best],
        total: best,
        luckyFrom: last.total,
        luckySecond: result.value,
      };
      setLast(entry);
      setParts((p) => (p.length > 0 ? [...p.slice(0, -1), entry] : p));
      onRoll(entry);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setRolling(false);
    }
  }

  /** Преимущество или помеха для любого героя: второй d20, итог — больший или меньший куб. */
  async function pair(mode: "adv" | "dis") {
    if (!last) return;
    setRolling(true);
    setError(null);
    try {
      const result = await rollDice(1, 20);
      const second = result.groups[0]?.values[0] ?? result.total;
      await animate([{ kind: "d20", value: second }]);
      const first = last.total;
      const kept = mode === "adv" ? Math.max(first, second) : Math.min(first, second);
      const entry = { die: "d20" as const, values: [kept], total: kept, pairMode: mode, pairFrom: first, pairSecond: second };
      setLast(entry);
      setParts((p) => (p.length > 0 ? [...p.slice(0, -1), entry] : p));
      onRoll(entry);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setRolling(false);
    }
  }

  const canReroll =
    last !== null &&
    last.die === "d20" &&
    last.values.length === 1 &&
    last.luckyFrom === undefined &&
    last.pairMode === undefined;
  const luckyLeft = lucky?.current ?? 0;
  // Очередь добросили в несколько групп — в чат все сразу.
  const sendText =
    !current && parts.length > 1 ? parts.map(rollCopyText).join(" ") : last ? rollCopyText(last) : "";

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-edge bg-panel">
      <div className="grid grid-cols-7 gap-1 border-b border-edge p-2" role="radiogroup" aria-label="Куб">
        {DICE.map((d) => (
          <button
            key={d.id}
            type="button"
            role="radio"
            aria-checked={die === d.id}
            disabled={rolling}
            onClick={() => setDie(d.id)}
            className={`rounded-md py-2 text-sm font-medium ${
              die === d.id ? "bg-gold text-ink" : "text-muted hover:bg-edge/60 hover:text-parchment"
            }`}
          >
            {d.id}
          </button>
        ))}
      </div>

      <div className="relative min-h-40 flex-1">
        <div ref={containerRef} className="absolute inset-0" />
        {sceneError && (
          <p className="absolute inset-0 grid place-items-center p-4 text-center text-sm text-muted">
            {sceneError}
          </p>
        )}
        {last && !rolling && (
          <div className="absolute inset-x-2 bottom-2 flex items-center justify-between gap-2 rounded-lg bg-ink/85 px-3 py-2 backdrop-blur">
            <div className="min-w-0">
              <div className="text-xs text-muted">{rollTitle(last)}</div>
              <div className="font-mono text-xl break-words">{rollDetail(last)}</div>
            </div>
            <div className="flex shrink-0 gap-1.5">
              <CopyButton text={sendText} />
              {current && parts.length > 0 ? (
                <span className="self-center text-xs text-gold">дальше: заход {step + 1} из {queue.length}</span>
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    onSendToChat(sendText);
                    setParts([]);
                  }}
                  className="rounded-md border border-edge px-2 py-1 text-xs text-muted hover:border-gold hover:text-parchment"
                >
                  В чат
                </button>
              )}
            </div>
          </div>
        )}
      </div>

      {error && <p className="border-t border-edge px-3 py-2 text-sm text-fumble">{error}</p>}

      {current && (
        <div className="flex items-center justify-between gap-2 border-t border-gold/40 bg-gold/5 px-3 py-1.5 text-xs">
          <span className="min-w-0 truncate text-gold" title={current.label}>
            🎲 Мастер просит: {current.label}
            {queue.length > 1 ? ` · ${step + 1} из ${queue.length}` : ""}
          </span>
          <button type="button" onClick={onQueueDone} className="shrink-0 text-muted hover:text-parchment">
            Убрать
          </button>
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2 border-t border-edge p-2">
        <div className="flex items-center rounded-md border border-edge" aria-label="Количество кубов">
          <button
            type="button"
            disabled={rolling || count <= 1}
            onClick={() => setCount((c) => Math.max(1, c - 1))}
            className="px-3 py-2 text-lg text-parchment disabled:opacity-30"
            aria-label="Меньше кубов"
          >
            −
          </button>
          <span className="min-w-14 text-center font-mono" aria-live="polite">
            {count}×{die}
          </span>
          <button
            type="button"
            disabled={rolling || count >= maxCount}
            onClick={() => setCount((c) => Math.min(maxCount, c + 1))}
            className="px-3 py-2 text-lg text-parchment disabled:opacity-30"
            aria-label="Больше кубов"
          >
            +
          </button>
        </div>
        <button
          type="button"
          disabled={!enabled || rolling}
          onClick={() => void roll()}
          className="flex-1 rounded-md bg-blood px-4 py-2.5 font-medium text-parchment hover:bg-blood/80 disabled:opacity-40"
        >
          {rolling ? "Кубы катятся…" : "Бросить"}
        </button>
        {canReroll && (
          <div className="flex w-full gap-2 sm:w-auto">
            <button
              type="button"
              disabled={rolling}
              onClick={() => void pair("adv")}
              className="flex-1 rounded-md border border-edge px-3 py-2 text-sm text-parchment hover:border-gold disabled:opacity-40"
            >
              С преимуществом
            </button>
            <button
              type="button"
              disabled={rolling}
              onClick={() => void pair("dis")}
              className="flex-1 rounded-md border border-edge px-3 py-2 text-sm text-parchment hover:border-gold disabled:opacity-40"
            >
              С помехой
            </button>
          </div>
        )}
        {canReroll && lucky && (
          <button
            type="button"
            disabled={rolling || luckyLeft === 0}
            onClick={() => void reroll()}
            className="w-full rounded-md border border-gold px-4 py-2 text-sm text-gold hover:bg-gold/10 disabled:opacity-40 sm:w-auto"
          >
            Преимущество — Везунчик ({luckyLeft}/{lucky?.max ?? luckyLeft})
          </button>
        )}
      </div>
    </section>
  );
}
