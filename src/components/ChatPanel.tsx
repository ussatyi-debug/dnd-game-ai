import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { stripEngineBlocks, type SheetProposal, type UndoInfo } from "../lib/engine";
import { gamePrefs, subscribeGamePrefs } from "../lib/gamePrefs";
import { goodsNote, goodsPrice } from "../lib/goods";
import { isTaggedSpeech, stripSpeakerTag, ttsPlayer, type TtsState } from "../lib/tts";
import CopyButton from "./CopyButton";
import { PlayIcon } from "./PlayerIcons";

/** Номер «сообщения» для озвучки ответа, который мастер ещё пишет. */
export const LIVE_ID = -2;

export interface ChatMessage {
  id: number;
  /** `engine` — итог действия движка (заклинание, ячейка): в историю мастера не идёт,
   *  мастер видит его в журнале движка. */
  author: "player" | "master" | "system" | "engine";
  text: string;
  time: string;
  /** Модель, давшая ответ мастера. */
  model?: string;
  /** Броски d20 в ответе мастера, которых движок не делал. */
  fabricated?: string[];
  /** Сводка команд движка за ход мастера (подробности — в журнале). */
  engine?: { ok: number; failed: number };
  /** Служебная заявка (вступление мастера в новой игре): уходит мастеру, в чате не видна. */
  hidden?: boolean;
  /** Ход мастера для его же истории (H1, 0.11.3): ответ модели с тегами `[[…]]`, без строки
   *  броска героя, итогов пула и «🎲 Бросок». Нет (старые сохранения) — идёт `text`. */
  forMaster?: string;
}

/** Кто ведёт мастера: приложение (Rust), модель со своим ключом в браузере, Claude, никто. */
export type MasterMode = "provider" | "browser" | "claude" | "none";

interface ChatPanelProps {
  /** Мастер подключён (выбрана модель). Нет — вместо поля ввода кнопка «Подключить мастера». */
  masterReady?: boolean;
  /** Покупка по прайсу (0.13.0): кнопки «Купить» у ответов мастера с id не меньше `buyFrom`
   *  (начало текущей сцены). Нет — кнопок нет. */
  onBuy?: BuyHandler;
  buyFrom?: number;
  messages: ChatMessage[];
  draft: string;
  thinking: boolean;
  /**
   * Двухшаговый ход: движок обновляет данные по рассказу мастера. Поле ввода открыто,
   * закрыта только кнопка «Отправить». `stalled` — ждём дольше минуты, `failed` — шаг не удался.
   */
  updating?: { stalled: boolean; failed: boolean } | null;
  onUpdateRetry?: () => void;
  onUpdateSkip?: () => void;
  masterMode: MasterMode;
  model: string | null;
  modelOptions: { id: string; name: string }[];
  onDraftChange: (text: string) => void;
  /** Курсор (выделение) в поле заявки: сюда лоток вставит бросок. */
  onCaret?: (start: number, end: number) => void;
  onSend: (text: string) => void;
  /**
   * Герой погиб (0.11.3, решение владельца): кампания окончена — вместо поля заявки кнопка
   * эпилога (один раз), дальше — загрузить сохранение или начать новую кампанию из меню.
   */
  heroFallen?: { name: string; epilogueAsked: boolean; onEpilogue: () => void } | null;
  onStop: () => void;
  onModelChange: (model: string) => void;
  onOpenModels: () => void;
  onOpenDice: () => void;
  /** Последний ход мастера, изменивший состояние, — его можно отменить. */
  undo: UndoInfo | null;
  onUndo: () => void;
  /** Повторить последний ход мастера: отменяет его действия и шлёт заявку заново. */
  onRetryTurn?: () => void;
  /** Озвучить ответ мастера. */
  onSpeak: (message: ChatMessage) => void;
  /** Озвучить ответ, который мастер ещё пишет (потоковый ответ). */
  onSpeakLive: (text: string) => void;
  /** Плавающая ▶: у последнего ответа или у любого длинного при прокрутке. */
  floating: "last" | "any";
  /** Заявка, на которую мастер не ответил из-за сбоя, — под ней кнопка повтора. */
  failedId: number | null;
  onRetry: () => void;
  /** Открыть окно «Логирование». */
  onOpenLog: () => void;
  /** Предложения мастера изменить лист — ждут решения игрока. */
  proposals: SheetProposal[];
  onResolveProposal: (id: number, accept: boolean) => void;
}

/** Текст ответа мастера для показа и копирования: без команд движка и пометок голосов. */
export function masterDisplayText(text: string): string {
  return stripEngineBlocks(text)
    .split("\n")
    .map((line) => {
      if (line.trim().startsWith(">")) {
        return line.replace(/^(\s*>\s?)(.*)$/, (_, q: string, rest: string) => q + stripSpeakerTag(rest));
      }
      // Реплика с пометкой без «>» — показываем как прямую речь, пометку скрываем.
      if (isTaggedSpeech(line)) return `> ${stripSpeakerTag(line.trim())}`;
      return stripSpeakerTag(line);
    })
    .join("\n");
}

/** Покупка по прайсу кнопкой (0.13.0): товар, цена за штуку, количество. */
export type BuyHandler = (item: string, price: string, quantity: number) => void;

/** «Купить» у строки товара с ценой: количество полем, покупку делает движок. */
function BuyButton({ item, price, onBuy }: { item: string; price: string; onBuy: BuyHandler }) {
  const [open, setOpen] = useState(false);
  const [count, setCount] = useState(1);
  if (!open) {
    return (
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="ml-3 mt-0.5 rounded border border-edge px-2 py-0.5 text-xs text-muted hover:border-gold hover:text-gold"
      >
        🪙 Купить
      </button>
    );
  }
  return (
    <span className="ml-3 mt-0.5 inline-flex items-center gap-1 text-xs">
      <input
        type="number"
        min={1}
        max={99}
        value={count}
        onChange={(e) => setCount(Math.max(1, Math.min(99, Number(e.target.value) || 1)))}
        aria-label={`Сколько: ${item}`}
        className="w-12 rounded border border-edge bg-ink px-1 py-0.5 text-parchment"
      />
      <span className="text-muted">× {price}</span>
      <button
        type="button"
        onClick={() => {
          setOpen(false);
          onBuy(item, price, count);
        }}
        className="rounded border border-gold px-2 py-0.5 text-gold hover:bg-gold/10"
      >
        Купить
      </button>
      <button type="button" onClick={() => setOpen(false)} className="px-1 text-muted hover:text-parchment" aria-label="Отмена">
        ✕
      </button>
    </span>
  );
}

/** Текст мастера: строки «> — ...» — прямая речь (формат из кодекса кампании). */
/** Ответ мастера; реплика вне игры перед рассказом (Gemma, 25.11.2026) свёрнута — рассказ виден сразу. */
function MasterText({ text, onBuy }: { text: string; onBuy?: BuyHandler }) {
  const aside = /^\s*\(\(([\s\S]*?)\)\)\s*\n([\s\S]*\S[\s\S]*)$/.exec(text);
  if (!aside) return <MasterLines text={text} onBuy={onBuy} />;
  return (
    <div className="space-y-2">
      <details className="text-sm text-muted">
        <summary className="cursor-pointer select-none">Мастер вне игры ▸</summary>
        <p className="mt-1 whitespace-pre-wrap">{aside[1]!.trim()}</p>
      </details>
      <MasterLines text={aside[2]!} onBuy={onBuy} />
    </div>
  );
}

function MasterLines({ text, onBuy }: { text: string; onBuy?: BuyHandler }) {
  const blocks: ReactNode[] = [];
  text.split("\n").forEach((line, i) => {
    const trimmed = line.trim();
    if (trimmed.startsWith(">")) {
      blocks.push(
        <p key={i} className="border-l-2 border-gold/70 pl-3 text-parchment italic">
          {trimmed.replace(/^>\s?/, "")}
        </p>,
      );
    } else if (trimmed === "") {
      blocks.push(<div key={i} className="h-2" />);
    } else {
      // Товар-оружие или доспех в списке — урон и свойства из таблицы правил (0.11.1).
      const note = goodsNote(line);
      // Строка прайса — «Купить» (0.13.0), пока сцена та же.
      const goods = onBuy ? goodsPrice(line) : null;
      blocks.push(
        <p key={i} className="whitespace-pre-wrap">
          {line.replace(/\*\*(.+?)\*\*/g, "$1")}
          {goods && onBuy && <BuyButton item={goods.item} price={goods.price} onBuy={onBuy} />}
          {note && <span className="block pl-3 text-xs text-muted">⚔ {note}</span>}
        </p>,
      );
    }
  });
  return <div className="space-y-1 leading-relaxed">{blocks}</div>;
}

export default function ChatPanel({
  messages,
  draft,
  thinking,
  updating = null,
  onUpdateRetry,
  onUpdateSkip,
  masterMode,
  model,
  modelOptions,
  onDraftChange,
  onCaret,
  onSend,
  heroFallen = null,
  onStop,
  onModelChange,
  onOpenModels,
  onOpenDice,
  undo,
  onUndo,
  onRetryTurn,
  onSpeak,
  onSpeakLive,
  floating,
  failedId,
  onRetry,
  onOpenLog,
  proposals,
  onResolveProposal,
  masterReady = true,
  onBuy,
  buyFrom = Number.MAX_SAFE_INTEGER,
}: ChatPanelProps) {
  const listRef = useRef<HTMLOListElement>(null);
  const [showJump, setShowJump] = useState(false);
  const [prefs, setPrefs] = useState(gamePrefs);
  useEffect(() => subscribeGamePrefs(setPrefs), []);
  const [confirmingUndo, setConfirmingUndo] = useState(false);
  const [tts, setTts] = useState<TtsState | null>(null);
  useEffect(() => ttsPlayer.subscribe(setTts), []);
  /** Кому плавающая ▶: ответу, который мастер пишет, или ответу, чья «▶ Озвучить» не видна. */
  const [floatTarget, setFloatTarget] = useState<number | "stream" | null>(null);
  // Потоковый ответ сильных моделей Claude (приложение): рассказ по мере написания.
  const [streamed, setStreamed] = useState("");
  useEffect(() => {
    setStreamed("");
    if (!thinking || !prefs.streaming || typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
    let alive = true;
    let stop: (() => void) | undefined;
    void listen<string>("master-stream", (event) => setStreamed(event.payload))
      .then((unlisten) => {
        if (alive) stop = unlisten;
        else unlisten();
      })
      .catch(() => undefined);
    return () => {
      alive = false;
      stop?.();
    };
  }, [thinking, prefs.streaming]);
  // Озвучка потока: новые фразы — плееру; ответ готов — дочитывает по итоговому тексту.
  useEffect(() => {
    if (streamed) ttsPlayer.feedLive(LIVE_ID, streamed);
  }, [streamed]);
  const lastMaster = [...messages].reverse().find((m) => m.author === "master");
  useEffect(() => {
    if (thinking || ttsPlayer.liveId() !== LIVE_ID) return;
    if (lastMaster) ttsPlayer.finishLive(LIVE_ID, lastMaster.id, `Мастер · ${lastMaster.time}`, lastMaster.text);
    else ttsPlayer.stop();
    // Ответ пришёл (thinking снят) — один раз на ход.
  }, [thinking]);
  const lastId = messages.at(-1)?.id;
  const lastAuthor = messages.at(-1)?.author;
  const seenLast = useRef<number | undefined>(undefined);
  // Сообщения пришли, пока окно диалога было скрыто (вкладка на телефоне): прокрутить при показе.
  const pendingScroll = useRef(false);

  // Опорное сообщение для кнопки — последний ответ мастера после последней заявки игрока
  // (строки ⚙ движка после ответа не в счёт), иначе просто последнее сообщение.
  const anchorId = (() => {
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i];
      if (!m || m.author === "player") break;
      if (m.author === "master") return m.id;
    }
    return lastId;
  })();

  /** Элемент последнего сообщения в ленте. */
  const lastElement = useCallback((): HTMLElement | null => {
    const list = listRef.current;
    if (!list || lastId === undefined) return null;
    return list.querySelector<HTMLElement>(`[data-message-id="${lastId}"]`);
  }, [lastId]);

  const anchorElement = useCallback((): HTMLElement | null => {
    const list = listRef.current;
    if (!list || anchorId === undefined) return null;
    return list.querySelector<HTMLElement>(`[data-message-id="${anchorId}"]`);
  }, [anchorId]);

  /**
   * Плавающая ▶ (решение 30.11.2026): пока мастер пишет — у пишущегося ответа; иначе у последнего
   * ответа (или у длинного ответа на экране — настройка озвучки), пока его «▶ Озвучить» не видна.
   * Прокрутка до кнопки — плавающая уходит к ней и прячется.
   */
  const updateFloat = useCallback(() => {
    const list = listRef.current;
    if (!list) return;
    if (thinking && streamed) {
      setFloatTarget("stream");
      return;
    }
    const box = list.getBoundingClientRect();
    const visible = (el: Element | null) => {
      if (!el) return false;
      const r = el.getBoundingClientRect();
      return r.bottom > box.top && r.top < box.bottom;
    };
    const masters = messages.filter((m) => m.author === "master");
    const target =
      floating === "any"
        ? [...masters]
            .reverse()
            .find((m) => m.text.length > 600 && visible(list.querySelector(`[data-message-id="${m.id}"]`)))
        : masters.at(-1);
    if (!target) {
      setFloatTarget(null);
      return;
    }
    setFloatTarget(visible(list.querySelector(`[data-speak="${target.id}"]`)) ? null : target.id);
  }, [messages, thinking, streamed, floating]);
  useEffect(() => {
    updateFloat();
    window.addEventListener("resize", updateFloat);
    return () => window.removeEventListener("resize", updateFloat);
  }, [updateFloat]);

  /**
   * Кнопка «к последнему сообщению» — только когда последний ответ целиком ушёл ниже экрана
   * (игрок листает старые сообщения). Пока видна хоть часть ответа, кнопки нет.
   */
  const updateJump = useCallback(() => {
    const list = listRef.current;
    const anchor = anchorElement();
    if (!list || !anchor || list.clientHeight === 0) {
      setShowJump(false);
      return;
    }
    const belowScreen = anchor.offsetTop - (list.scrollTop + list.clientHeight);
    setShowJump(belowScreen > list.clientHeight * 0.25);
  }, [anchorElement]);

  const jumpToLast = useCallback(() => {
    const list = listRef.current;
    const anchor = anchorElement();
    if (list && anchor) list.scrollTo({ top: Math.max(0, anchor.offsetTop - 8), behavior: "smooth" });
  }, [anchorElement]);

  // Лента не прилипает к концу ответа: она прокручивается один раз — когда игрок
  // отправил заявку (к его сообщению) и когда начался ответ мастера (к началу ответа),
  // и только если игрок в этот момент не читает старые сообщения выше.
  useEffect(() => {
    const list = listRef.current;
    if (!list || lastId === undefined || seenLast.current === lastId) {
      updateJump();
      return;
    }
    const firstRender = seenLast.current === undefined;
    seenLast.current = lastId;
    if (list.clientHeight === 0) {
      pendingScroll.current = true;
      return;
    }
    const last = lastElement();
    const nearBottom = list.scrollHeight - list.scrollTop - list.clientHeight < list.clientHeight;
    if (firstRender || lastAuthor === "player") {
      list.scrollTop = list.scrollHeight;
    } else if (last && nearBottom) {
      list.scrollTo({ top: Math.max(0, last.offsetTop - 8), behavior: "smooth" });
    }
    updateJump();
  }, [lastId, lastAuthor, messages, lastElement, updateJump]);

  // Окно диалога стало видимым или изменило размер — пересчитать кнопку и, если нужно,
  // показать последние сообщения.
  useEffect(() => {
    const list = listRef.current;
    if (!list || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (list.clientHeight === 0) return;
      if (pendingScroll.current) {
        pendingScroll.current = false;
        list.scrollTop = list.scrollHeight;
      }
      updateJump();
    });
    observer.observe(list);
    return () => observer.disconnect();
  }, [updateJump]);

  function submit(event: FormEvent) {
    event.preventDefault();
    const text = draft.trim();
    if (text && !thinking && !updating) onSend(text);
  }

  // Быстрое переключение модели прямо в диалоге — без перезапуска и потери контекста.
  const options =
    modelOptions.some((m) => m.id === model) || !model
      ? modelOptions
      : [{ id: model, name: model }, ...modelOptions];

  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border border-edge bg-panel">
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-edge px-4 py-2">
        <h2 className="font-serif text-lg text-gold">Диалог</h2>
        <div className="flex items-center gap-2">
          {masterMode !== "none" && options.length > 0 ? (
            <select
              value={model ?? ""}
              onChange={(e) => onModelChange(e.target.value)}
              aria-label="Модель мастера"
              className="max-w-48 rounded-md border border-edge bg-ink px-2 py-1 text-xs text-muted"
            >
              {!model && <option value="">Модель не выбрана</option>}
              {options.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))}
            </select>
          ) : (
            <button
              type="button"
              onClick={onOpenModels}
              className="rounded-md border border-edge px-2 py-1 text-xs text-muted hover:border-gold"
            >
              {masterMode === "provider" || masterMode === "browser" ? "Выбрать модель" : "Мастер недоступен"}
            </button>
          )}
        </div>
      </header>

      <div className="relative flex min-h-0 flex-1 flex-col">
      <ol
        ref={listRef}
        onScroll={() => {
          updateJump();
          updateFloat();
        }}
        className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4">
        {messages.filter((m) => !m.hidden).map((m) => (
          <li
            key={m.id}
            data-message-id={m.id}
            className={
              m.author === "player" ? "flex justify-end" : m.author === "master" ? "flex" : "flex justify-center"
            }
          >
            {m.author === "player" && (
              <div className="flex max-w-[85%] flex-col items-end gap-1">
                <div className="rounded-2xl rounded-br-sm bg-blood/70 px-3 py-2">
                  <p className="whitespace-pre-wrap break-words">{m.text}</p>
                  <time className="mt-0.5 block text-right text-[10px] text-parchment/60">{m.time}</time>
                </div>
                {failedId === m.id && !thinking && (
                  <button
                    type="button"
                    onClick={onRetry}
                    className="rounded-md border border-gold px-3 py-1.5 text-sm text-gold hover:bg-gold/10"
                  >
                    ↻ Отправить снова
                  </button>
                )}
              </div>
            )}
            {m.author === "master" && (
              <div className="max-w-[92%] rounded-2xl rounded-bl-sm border border-edge bg-ink px-4 py-3">
                <MasterText
                  text={masterDisplayText(m.text)}
                  onBuy={onBuy && m.id >= buyFrom && !thinking ? onBuy : undefined}
                />
                {m.engine && prefs.serviceLine && (
                  <button
                    type="button"
                    onClick={onOpenLog}
                    title="Подробности — в окне «Логирование»"
                    className="mt-2 block text-[11px] text-muted hover:text-parchment"
                  >
                    ⚙ движок: {m.engine.ok} {m.engine.ok === 1 ? "команда" : "команд(ы)"}
                    {m.engine.failed > 0 && <span className="text-fumble"> · отказов: {m.engine.failed}</span>}
                  </button>
                )}
                {m.fabricated && m.fabricated.length > 0 && (
                  <p className="mt-2 text-xs text-fumble" title="Мастер назвал значение куба, которого движок не бросал">
                    ⚠ Бросок не из движка: {m.fabricated.join(", ")}
                  </p>
                )}
                <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[10px] text-muted">
                  <span className="flex items-center gap-1.5">
                    <button
                      type="button"
                      data-speak={m.id}
                      onClick={() => onSpeak(m)}
                      aria-label="Озвучить ответ"
                      className="inline-flex items-center gap-1 rounded-md border border-edge px-2 py-1 text-xs text-muted hover:border-gold hover:text-parchment"
                    >
                      <PlayIcon size={11} /> Озвучить
                    </button>
                    <CopyButton text={masterDisplayText(m.text)} label="📋 Копировать" />
                  </span>
                  <span>
                    {m.model ?? "Мастер"} · <time>{m.time}</time>
                  </span>
                </div>
              </div>
            )}
            {m.author === "engine" && (
              <p
                className={`max-w-[90%] rounded-lg border px-3 py-1.5 text-sm ${
                  m.text.startsWith("Отказ") ? "border-fumble/60 text-fumble" : "border-arcane/50 text-arcane"
                }`}
              >
                ⚙ {m.text}
              </p>
            )}
            {m.author === "system" && (
              <p className="max-w-[90%] rounded-lg border border-edge px-3 py-2 text-center text-sm text-muted">
                {m.text}
              </p>
            )}
          </li>
        ))}
        {thinking && streamed && (
          <li>
            {/* Поток — тем же видом, что готовый ответ: реплики без пометок «[Имя, м]» и «>». */}
            <div className="max-w-[92%] rounded-2xl rounded-bl-sm border border-edge bg-ink px-4 py-3">
              <MasterText text={masterDisplayText(streamed.replace(/\[[^\]\n]*$/, ""))} />
            </div>
          </li>
        )}
        {thinking && (
          <li className="flex items-center gap-2">
            <p className="rounded-2xl border border-edge px-4 py-2 text-sm text-muted">Мастер пишет…</p>
            <button
              type="button"
              onClick={onStop}
              className="rounded-md border border-edge px-2 py-1 text-xs text-muted hover:border-fumble hover:text-fumble"
            >
              Стоп
            </button>
          </li>
        )}
      </ol>
      {(() => {
        const busy =
          tts !== null &&
          tts.status !== "idle" &&
          (floatTarget === "stream" ? ttsPlayer.liveId() === LIVE_ID : tts.messageId === floatTarget);
        const show = floatTarget !== null && !busy;
        return (
          <button
            type="button"
            aria-label="Озвучить ответ мастера"
            aria-hidden={!show}
            tabIndex={show ? 0 : -1}
            onClick={() => {
              if (floatTarget === "stream") onSpeakLive(streamed);
              else {
                const m = messages.find((x) => x.id === floatTarget);
                if (m) onSpeak(m);
              }
            }}
            className={`absolute bottom-3 right-3 z-10 flex h-11 w-11 items-center justify-center rounded-full border border-gold/70 bg-panel text-lg text-gold shadow-lg transition-all duration-300 hover:bg-gold/10 ${
              show ? "translate-y-0 opacity-100" : "pointer-events-none translate-y-4 opacity-0"
            }`}
          >
            <PlayIcon size={18} />
          </button>
        );
      })()}
      {showJump && (
        <button
          type="button"
          onClick={jumpToLast}
          className="absolute bottom-3 left-1/2 -translate-x-1/2 rounded-full border border-gold/70 bg-panel px-4 py-2 text-sm text-gold shadow-lg hover:bg-gold/10"
        >
          ↓ К последнему сообщению
        </button>
      )}
      </div>

      {proposals.map((p) => (
        <div key={p.id} className="flex flex-wrap items-center gap-2 border-t border-gold/40 bg-gold/5 px-3 py-1.5 text-xs">
          <span className="min-w-0 flex-1">
            <span className="text-gold">Мастер предлагает изменить лист</span> · {p.character_name}: {p.summary}
            {p.reason && <span className="text-muted"> — {p.reason}</span>}
          </span>
          <button type="button" onClick={() => onResolveProposal(p.id, true)} className="rounded-md bg-gold px-2 py-1 text-ink">
            Принять
          </button>
          <button type="button" onClick={() => onResolveProposal(p.id, false)} className="rounded-md border border-edge px-2 py-1 text-muted hover:text-parchment">
            Отклонить
          </button>
        </div>
      ))}

      {updating && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-arcane/40 bg-arcane/5 px-3 py-1.5 text-xs">
          <span className="flex min-w-0 items-center gap-1.5 text-arcane" role="status">
            {updating.failed ? (
              "⚠ Данные по рассказу не обновились"
            ) : (
              <>
                <span className="inline-block animate-spin" aria-hidden>
                  ⟳
                </span>
                Движок обновляет данные…{updating.stalled ? " (дольше минуты)" : ""}
              </>
            )}
          </span>
          {updating.stalled && (
            <span className="flex shrink-0 gap-1.5">
              {updating.failed && (
                <button
                  type="button"
                  onClick={onUpdateRetry}
                  className="rounded-md border border-arcane/60 px-2 py-1 text-arcane hover:bg-arcane/10"
                >
                  Повторить
                </button>
              )}
              <button
                type="button"
                onClick={onUpdateSkip}
                className="rounded-md border border-edge px-2 py-1 text-muted hover:text-parchment"
              >
                {updating.failed ? "Пропустить" : "Не ждать"}
              </button>
            </span>
          )}
        </div>
      )}

      {undo?.available && !thinking && !updating && (
        <div className="flex items-center justify-between gap-2 border-t border-arcane/40 bg-arcane/5 px-3 py-1.5 text-xs">
          <span className="min-w-0 truncate text-arcane" title={undo.actions.join("\n")}>
            ⚙ Мастер изменил состояние: действий — {undo.actions.length}
          </span>
          <span className="flex shrink-0 gap-2">
            {onRetryTurn && (
              <button
                type="button"
                onClick={onRetryTurn}
                title="Отменить действия мастера и переспросить его по той же заявке"
                className="rounded-md border border-gold/60 px-2 py-1 text-gold hover:bg-gold/10"
              >
                Повторить ход
              </button>
            )}
            {confirmingUndo ? (
              <>
                <span className="self-center text-arcane">Точно отменить?</span>
                <button
                  type="button"
                  onClick={() => {
                    setConfirmingUndo(false);
                    onUndo();
                  }}
                  className="rounded-md border border-arcane/60 px-2 py-1 text-arcane hover:bg-arcane/10"
                >
                  Да
                </button>
                <button
                  type="button"
                  onClick={() => setConfirmingUndo(false)}
                  className="rounded-md border border-edge px-2 py-1 text-muted hover:text-parchment"
                >
                  Нет
                </button>
              </>
            ) : (
              <button
                type="button"
                onClick={() => (prefs.confirmUndo ? setConfirmingUndo(true) : onUndo())}
                className="rounded-md border border-arcane/60 px-2 py-1 text-arcane hover:bg-arcane/10"
              >
                Отменить действия мастера
              </button>
            )}
          </span>
        </div>
      )}

      {!masterReady ? (
        <div className="space-y-1 border-t border-edge p-2 text-center">
          <button
            type="button"
            onClick={onOpenModels}
            className="w-full rounded-md border border-gold px-4 py-2.5 text-gold hover:bg-gold/10"
          >
            🔌 Подключить мастера
          </button>
          <p className="text-xs text-muted">Мастер откроет сцену сразу после подключения модели.</p>
        </div>
      ) : heroFallen ? (
        <div className="space-y-2 border-t border-edge p-3 text-center">
          <p className="font-serif text-blood">☠ {heroFallen.name} погиб. Кампания окончена.</p>
          {!heroFallen.epilogueAsked && (
            <button
              type="button"
              disabled={thinking}
              onClick={heroFallen.onEpilogue}
              className="w-full rounded-md border border-gold px-4 py-2.5 text-gold hover:bg-gold/10 disabled:opacity-40"
            >
              Эпилог
            </button>
          )}
          <p className="text-xs text-muted">
            Загрузите сохранение или начните новую кампанию через Меню. «Отменить действия мастера» вернёт ход
            до гибели.
          </p>
        </div>
      ) : (
      <form onSubmit={submit} className="flex items-end gap-2 border-t border-edge p-2">
        {/* На телефоне кубы — в углу нижней панели вкладок; здесь кнопка только на широком экране. */}
        <button
          type="button"
          onClick={onOpenDice}
          className="hidden rounded-md border border-gold/60 px-3 py-2.5 text-gold hover:bg-gold/10 lg:block"
          aria-label="Открыть кубы"
          title="Кубы"
        >
          🎲
        </button>
        <textarea
          value={draft}
          onChange={(e) => {
            onDraftChange(e.target.value);
            onCaret?.(e.target.selectionStart, e.target.selectionEnd);
          }}
          onSelect={(e) => onCaret?.(e.currentTarget.selectionStart, e.currentTarget.selectionEnd)}
          onKeyDown={(e) => {
            // Отправка — кнопкой, Ctrl+Enter, а при включённой настройке — простым Enter.
            if (e.key !== "Enter") return;
            const send = e.ctrlKey || e.metaKey || (gamePrefs().enterSends && !e.shiftKey);
            if (!send) return;
            e.preventDefault();
            const text = draft.trim();
            if (text && !thinking && !updating) onSend(text);
          }}
          rows={2}
          placeholder="Заявка мастеру…"
          title="Enter — новая строка, Ctrl+Enter — отправить"
          aria-label="Сообщение мастеру"
          className="max-h-40 min-h-11 flex-1 resize-none rounded-md border border-edge bg-ink px-3 py-2 text-parchment [field-sizing:content] placeholder:text-muted/70 focus:border-gold focus:outline-none"
        />
        <button
          type="submit"
          disabled={draft.trim() === "" || thinking || Boolean(updating)}
          title={updating ? "Движок обновляет данные по рассказу мастера" : undefined}
          className="rounded-md bg-blood px-4 py-2.5 font-medium text-parchment hover:bg-blood/80 disabled:opacity-40"
        >
          Отправить
        </button>
      </form>
      )}
    </section>
  );
}
