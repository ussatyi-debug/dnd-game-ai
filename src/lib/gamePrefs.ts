// Настройки игры (меню «Настройки» → «Игра»): ввод заявки, броски, вид чата, сигнал готовности,
// поведение звука при сворачивании. Хранятся на устройстве, действуют сразу.

export type ReadySignal = "off" | "sound" | "vibrate";

export interface GamePrefs {
  /** Enter отправляет заявку (перенос строки — Shift+Enter). */
  enterSends: boolean;
  /** Броски игрока — только из записей лотка; число, набранное рукой, — не бросок. */
  rollsFromTray: boolean;
  /** Служебная строка «⚙ движок: N команд» под ответом мастера. */
  serviceLine: boolean;
  /** Сигнал, когда ответ мастера готов. */
  readySignal: ReadySignal;
  /** Потоковый текст сильных моделей Claude, пока мастер пишет. */
  streaming: boolean;
  /** Подтверждение перед «Отменить действия мастера». */
  confirmUndo: boolean;
  /** Музыка играет, когда приложение свёрнуто или экран погашен (иначе — пауза). */
  musicInBackground: boolean;
  /** Озвучка мастера дочитывает в фоне (музыка при этом приглушена); иначе — пауза. */
  ttsInBackground: boolean;
  /** Начало новой кампании: спокойное (погружение, зацепки) или сразу в дело. */
  calmOpening: boolean;
}

export const DEFAULT_GAME_PREFS: GamePrefs = {
  enterSends: false,
  rollsFromTray: false,
  serviceLine: true,
  readySignal: "off",
  streaming: true,
  confirmUndo: true,
  musicInBackground: false,
  ttsInBackground: true,
  calmOpening: true,
};

const KEY = "dnd.game";
/** Прежнее место настройки Enter (до 0.11.0 — в настройках озвучки). */
const OLD_ENTER_KEY = "dnd.enterSends";

let prefs: GamePrefs = load();
const listeners = new Set<(p: GamePrefs) => void>();

function load(): GamePrefs {
  if (typeof window === "undefined") return DEFAULT_GAME_PREFS;
  try {
    const raw = window.localStorage.getItem(KEY);
    if (raw) {
      const stored = JSON.parse(raw) as Partial<GamePrefs>;
      const signal = stored.readySignal;
      return {
        ...DEFAULT_GAME_PREFS,
        ...stored,
        readySignal: signal === "sound" || signal === "vibrate" ? signal : "off",
      };
    }
    const oldEnter = window.localStorage.getItem(OLD_ENTER_KEY);
    return { ...DEFAULT_GAME_PREFS, enterSends: oldEnter === "true" };
  } catch {
    return DEFAULT_GAME_PREFS;
  }
}

export function gamePrefs(): GamePrefs {
  return prefs;
}

export function setGamePrefs(patch: Partial<GamePrefs>): GamePrefs {
  prefs = { ...prefs, ...patch };
  try {
    window.localStorage.setItem(KEY, JSON.stringify(prefs));
  } catch {
    // Хранилище недоступно — настройка действует до перезапуска.
  }
  for (const fn of listeners) fn(prefs);
  return prefs;
}

export function subscribeGamePrefs(fn: (p: GamePrefs) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Короткий сигнал «ответ готов»: звук или вибрация (где её нет — звук). */
export function readySignal() {
  const kind = prefs.readySignal;
  if (kind === "off") return;
  if (kind === "vibrate" && typeof navigator !== "undefined" && "vibrate" in navigator) {
    try {
      if (navigator.vibrate([60, 80, 60])) return;
    } catch {
      // Вибрации нет — звук.
    }
  }
  try {
    const ctx = new AudioContext();
    const tone = (freq: number, at: number) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.frequency.value = freq;
      osc.type = "sine";
      gain.gain.setValueAtTime(0.0001, ctx.currentTime + at);
      gain.gain.exponentialRampToValueAtTime(0.25, ctx.currentTime + at + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + at + 0.25);
      osc.connect(gain).connect(ctx.destination);
      osc.start(ctx.currentTime + at);
      osc.stop(ctx.currentTime + at + 0.3);
    };
    tone(660, 0);
    tone(880, 0.16);
    window.setTimeout(() => void ctx.close().catch(() => undefined), 800);
  } catch {
    // Звук недоступен — без сигнала.
  }
}
