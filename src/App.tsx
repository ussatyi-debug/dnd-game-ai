import { useCallback, useEffect, useRef, useState } from "react";
import { gamePrefs, readySignal } from "./lib/gamePrefs";
import { joinRounds, rollAskLine, rollQueue, xpLines, type QueueItem } from "./lib/rolls";
import CharacterSheetPanel from "./components/CharacterSheetPanel";
import ChatPanel, { LIVE_ID, type ChatMessage, type MasterMode } from "./components/ChatPanel";
import DiceDrawer from "./components/DiceDrawer";
import KnowledgeBase from "./components/KnowledgeBase";
import GoalsStrip from "./components/GoalsStrip";
import LevelUpWindow from "./components/LevelUpWindow";
import LoadWindow, { parseSave, type ParsedSave } from "./components/LoadWindow";
import MiniPlayer from "./components/MiniPlayer";
import SettingsWindow, { type SettingsTab } from "./components/SettingsWindow";
import ContinueWindow from "./components/ContinueWindow";
import HomeScreen, { type HomeAction } from "./components/HomeScreen";
import ReferenceWindow from "./components/ReferenceWindow";
import LogWindow from "./components/LogWindow";
import HelpWindow from "./components/HelpWindow";
import { devLog } from "./lib/devlog";
import MainMenu, { type MenuAction } from "./components/MainMenu";
import PartyPanel from "./components/PartyPanel";
import SaveWindow from "./components/SaveWindow";
import TreasuryWindow from "./components/TreasuryWindow";
import {
  aiChat,
  aiUpdate,
  masterHistoryText,
  masterNarration,
  preparedReask,
  preparedFill,
  syncChatArchive,
  masterUpdateApply,
  masterUpdateRequest,
  type MasterRequest,
  type MasterTurn,
  canExitApp,
  exitApp,
  aiListModels,
  aiSelectModel,
  aiSettings,
  characterDetails,
  characterSheet,
  inventory as loadInventory,
  masterUndoInfo,
  masterNotes,
  customCards,
  recruitInfo,
  recruitRequests,
  addMember,
  dismissRecruit,
  levelUp,
  setSceneNow,
  xpStatus,
  type XpStatus,
  type RecruitInfo,
  type RecruitRequest,
  resolveProposal,
  sheetProposals,
  type SheetProposal,
  undoMasterTurn,
  errorText,
  expectedRoll,
  playerRoll,
  isAiAvailable,
  isEngineAvailable,
  isWebBuild,
  LUCKY_ID,
  masterApply,
  masterContext,
  masterRepair,
  masterPool,
  masterRolls,
  repairRequest,
  masterTurnCheck,
  masterApplyTurnCheck,
  partyView,
  playerBuy,
  restartDemo,
  setKbCards,
  startCampaign,
  validateHero,
  spellbook,
  setOpeningTurns,
  type InventoryView,
  type LoadReport,
  type MasterAction,
  type MasterRoll,
  type SheetDetails,
  type UndoInfo,
  type SpellbookView,
  type AiSettingsView,
  type CharacterSheet,
  type ModelInfo,
  type PartyView,
  type ResourcePool,
} from "./lib/engine";
import { kbFreshCount } from "./lib/kbState";
import { alignmentTone, startPlaces } from "./data/kb/startPlaces";
import { pickRecruiter, placesByAlignment, recruiterLine } from "./data/kb/recruiters";
import {
  CLAUDE_TIERS,
  claudeMasterReply,
  getSample,
  sampleErrorText,
  type ClaudeTier,
} from "./lib/claude";
import { kbExtraFor, kbIndex, placeName, setKbScope, worldLocations } from "./data/kb/index.ts";
import {
  AUTOSAVE_EVERY,
  listAutosaves,
  deleteAllSaves,
  readAutosave,
  setAutosaveCampaign,
  writeAutosave,
  writeManualSave,
  type AutosaveInfo,
} from "./lib/autosave";
import {
  addCampaign,
  removeCampaign,
  currentCampaignId,
  listCampaigns,
  newCampaignId,
  setCurrentCampaignId,
  STRANGE_ID,
  type CampaignInfo,
} from "./lib/campaigns";
import { CURRENT_DAY, equipment, TIERS, type Draft } from "./lib/creation.ts";
import type { HeroSpec } from "./lib/heroSpec";
import CreationWizard, { type CompanionMode } from "./components/creation/CreationWizard.tsx";
import { heroSpec } from "./lib/sheetExport";
import { invoke as invokeTauri } from "@tauri-apps/api/core";
import { webAiGenerate } from "./lib/browserAi";
import {
  blocksLine,
  compressHistory,
  promptSize,
  recentTurns,
  usageLine,
  narration,
  shortSheet,
  skipEmptyUpdate,
  twoStepFor,
  UPDATE_TIMEOUT_MS,
} from "./lib/masterPrefs";
import { loadTtsSettings, ttsPlayer, type TtsSettings } from "./lib/tts";
import { loadMusicSettings, moodForScene, musicPlayer, type MusicSettings } from "./lib/music";
import type { DieId, RollResult, TrayRoll } from "./lib/rolls";
import { bareRollLines, bareRollNote } from "./lib/rolls";
import { APP_NAME } from "./lib/appName";

const MAX_ROLLS = 200;
/** Раундов запросов бросков мастера за ход (как в движке). */
const MAX_ROLL_ROUNDS = 3;
const STRANGE_PLAYER = "pc.nikis";

/** Скрытая метка в чате: новая игра началась без мастера, вступление ещё впереди. */
const OPENING_PENDING = "[вступление мастера ждёт подключения модели]";

function isTauriApp(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Служебная заявка в начале новой игры: мастер встречает игрока и описывает сцену. */
const OPENING_REQUEST =
  "[Начало игры] Поприветствуй игрока как Мастер этой кампании. Коротко напомни, что происходило до этого " +
  "момента (по «сцена», обстановке и записям базы знаний), затем опиши текущую ситуацию: день, время, место, " +
  "погоду, людей и обстановку вокруг героя и кто из спутников рядом. Закончи вопросом, что делает герой. " +
  "Бросков не запрашивай и не решай за героя.";

/** Ответ модели на странице: системный текст, история, показ потока, отмена. */
type PageGenerator = (
  system: string,
  history: { role: "player" | "master"; text: string }[],
  show: (text: string) => void,
  signal: AbortSignal,
  /** Блоки системного текста по отдельности — для кэша Claude (H5, 0.13.0). */
  parts?: string[],
) => Promise<string>;
const HERO_PLAYER = "pc.hero";

/** Включает кампанию до первого обращения к сохранениям и базе знаний. */
function applyCampaign(id: string): void {
  setAutosaveCampaign(id);
  setKbScope(id === STRANGE_ID ? "all" : "world");
}

/** Кампания при запуске: последняя выбранная. */
function initialCampaign(): string {
  const id = currentCampaignId();
  applyCampaign(id);
  return id;
}
/** Сколько последних сообщений чата получает мастер; остальное — в базе знаний. */

type Tab = "party" | "dialog" | "character";
type Overlay = "knowledge" | "save" | "load" | "settings" | "treasury" | "continue" | "reference" | "log" | "help" | null;

const TABS: { id: Tab; label: string }[] = [
  { id: "party", label: "Отряд" },
  { id: "dialog", label: "Диалог" },
  { id: "character", label: "Персонаж" },
];

const now = () => new Date().toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" });

const ROLL_HINT =
  "Броски — кнопкой 🎲 или своими кубами: присылайте только значение на кубе, модификаторы прибавит мастер.";
const WELCOME_APP = `Мастер готов. Выберите модель в меню «Модели ИИ» и опишите, что делает ваш герой. ${ROLL_HINT}`;
const WELCOME_CLAUDE =
  `Мастера ведёт Claude от вашего аккаунта — при первой заявке Claude попросит разрешение. ${ROLL_HINT}`;
const WELCOME_NONE =
  "Мастер ещё не выбран: Меню → Настройки → ИИ-мастер — Gemini, ChatGPT или YandexGPT со своим ключом. " +
  "Отряд, казна, кубы и база знаний работают.";

const TIER_STORAGE_KEY = "dnd.claudeTier";

function loadTier(): ClaudeTier {
  try {
    const saved = window.localStorage.getItem(TIER_STORAGE_KEY);
    if (saved === "quick" || saved === "default" || saved === "complex") return saved;
  } catch {
    // Хранилище браузера может быть недоступно — тогда уровень по умолчанию.
  }
  return "default";
}

function saveTier(tier: ClaudeTier) {
  try {
    window.localStorage.setItem(TIER_STORAGE_KEY, tier);
  } catch {
    // Не критично: выбор просто не запомнится.
  }
}

/** Убрать экранную клавиатуру: снять фокус с поля ввода (при смене вкладки и открытии кубов). */
function hideKeyboard() {
  const el = document.activeElement;
  if (el instanceof HTMLElement) el.blur();
}

/** Ходов мастера во вступлении спокойной кампании (как в движке). */
const OPENING_TURNS = 8;

/** Начало кампании «сразу в дело» — как до 0.11.1. */
const HOT_OPENING =
  "Завязка — приключение, а не служба: место по предыстории — только точка старта. С самого начала есть угроза, тайна с опасностью или зов в дорогу (чудовище, похищение, проклятие, руины, погоня, находка, за которой охотятся); цели героя — действие: найти, спасти, выследить, добыть, защитить, сбежать, — с путём за стены города. Первая опасность или схватка — в первые 3–5 ходов. Бумажное дело (сверка реестров, отчётов, подписей, расхождения в учёте) не может быть целью — разве что зацепкой к действию. " +
  "Сначала скрытая подготовка командами (игрок её не видит): в слой игрока — запись «Предыстория героя», связанная с завязкой, и 2–3 начальные цели (new_card goals с заказчиком и шагами); в слой мастера — зацепки, связанные с героем NPC и тайна героя (secret/plan), 1–2 таймера с угрозой. " +
  "Затем вступление: где герой, что случилось и чем это грозит, какие у него цели; опиши место и людей вокруг и спроси, что делает герой. Спутников пока нет. Время суток во вступлении — строго как в сцене; если завязке нужно другое время, сначала смени его командой scene, а в рассказе назови то же.";

/** Спокойное начало кампании (0.11.1): игрок успевает погрузиться, прежде чем мир позовёт. */
const CALM_OPENING =
  "Начало спокойное: первые ~5 ходов — обычный день героя по предыстории (место, запахи, распорядок, 1–2 знакомых по прошлой жизни, мелкие дела). Никто из незнакомцев не навязывает задание, нет сроков и таймеров, нет схваток, если герой не начнёт сам. Фоном — 1–2 зацепки к будущему приключению (слух, странная деталь, объявление, обрывок разговора): игрок сам решает, тянуть ли за нить. Если за 5–8 ходов он ни за что не взялся — зацепка подходит ближе (к герою обращаются, рядом что-то случается), но с выбором и без угроз «до вечера». Первая опасность — после того, как герой взялся за нить. Бумажное дело (реестры, отчёты, подписи) — не цель, разве что зацепка к действию. " +
  "Сначала скрытая подготовка командами (игрок её не видит): в слой игрока — запись «Предыстория героя» и 1–2 личные цели по предыстории и мировоззрению (new_card goals, без заказчика-незнакомца); в слой мастера — 2–3 зацепки к приключениям и тайна героя (secret/plan) — таймеры с угрозой заведёшь, когда герой возьмётся за зацепку. " +
  "Затем вступление: где герой, какое утро у него сегодня, место и люди вокруг; закончи вопросом, что делает герой. Спутников пока нет. Время суток во вступлении — строго как в сцене.";

/** Заявка эпилога после гибели героя (0.11.3): мастер пишет финал, поле заявки закрыто. */
const EPILOGUE_REQUEST = "Эпилог.";

export default function App() {
  const engineAvailable = isEngineAvailable();
  const aiAvailable = isAiAvailable();
  const [sample, setSample] = useState<Awaited<ReturnType<typeof getSample>>>(null);
  const [tier, setTier] = useState<ClaudeTier>(loadTier);
  const abortRef = useRef<AbortController | null>(null);
  /** Какой старый чат уже передан движку (длина и последний id). */
  const archiveKeyRef = useRef("");
  const [ai, setAi] = useState<AiSettingsView | null>(null);
  /** Веб-версия: мастера ведёт модель со своим ключом (Gemini, ChatGPT, YandexGPT). */
  const browserModel = !aiAvailable && ai !== null && ai.claude === false && Boolean(ai.model);
  const masterMode: MasterMode = aiAvailable ? "provider" : browserModel ? "browser" : sample ? "claude" : "none";
  /** Настройки ИИ ещё грузятся — пока не показываем «Мастер не подключён». */
  const masterKnown = !aiAvailable || ai !== null;
  /** Мастер может ответить: модель выбрана (или мастера ведёт Claude). */
  const masterReady =
    !masterKnown || masterMode === "claude" || masterMode === "browser" || (masterMode === "provider" && Boolean(ai?.model));
  const [tab, setTab] = useState<Tab>("dialog");
  const [openWindow, setOpenWindow] = useState<Overlay>(null);
  const [diceOpen, setDiceOpen] = useState(false);
  const [rollQueueItems, setRollQueueItems] = useState<QueueItem[]>([]);
  const expectedKey = useRef("");

  const [party, setParty] = useState<PartyView | null>(null);
  const [campaignId, setCampaignId] = useState<string>(initialCampaign);
  const [campaigns, setCampaigns] = useState<CampaignInfo[]>([]);
  const [kbFresh, setKbFresh] = useState(0);
  const [recruit, setRecruit] = useState<RecruitInfo | null>(null);
  const [recruits, setRecruits] = useState<RecruitRequest[]>([]);
  const [xp, setXp] = useState<XpStatus | null>(null);
  /** Повышение уровня: лист героя до повышения. */
  const [levelUpSpec, setLevelUpSpec] = useState<HeroSpec | null>(null);
  /** Окно выбора класса при повышении уровня: id героя. */
  const [levelUpId, setLevelUpId] = useState<string | null>(null);
  const [companionMode, setCompanionMode] = useState<CompanionMode | null>(null);
  const [creating, setCreating] = useState(false);
  /** Новая игра началась — мастер должен открыть её вступлением. */
  const [opening, setOpening] = useState(false);
  const PLAYER_ID = campaignId === STRANGE_ID ? STRANGE_PLAYER : HERO_PLAYER;
  const [activeId, setActiveId] = useState(PLAYER_ID);
  const [sheet, setSheet] = useState<CharacterSheet | null>(null);
  const [book, setBook] = useState<SpellbookView | null>(null);
  const [details, setDetails] = useState<SheetDetails | null>(null);
  const [inv, setInv] = useState<InventoryView | null>(null);
  const [undo, setUndo] = useState<UndoInfo | null>(null);
  const [proposals, setProposals] = useState<SheetProposal[]>([]);
  const [kbCharacter, setKbCharacter] = useState<string | null>(null);
  /** Карточка базы знаний, которую нужно открыть сразу (цель из строки целей). */
  const [kbCard, setKbCard] = useState<string | null>(null);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("tts");
  const [tts, setTts] = useState<TtsSettings>(loadTtsSettings);
  const [music, setMusic] = useState<MusicSettings>(loadMusicSettings);
  /** Заявка без ответа из-за сбоя и оборванный ответ мастера, который заменит повтор. */
  const [failed, setFailed] = useState<{ playerId: number; partialId: number | null } | null>(null);
  const [autosaves, setAutosaves] = useState<AutosaveInfo[]>([]);
  /** Главный экран поверх игры. */
  const [home, setHome] = useState(true);
  /** Игра уже начата или загружена в этом запуске. */
  const [played, setPlayed] = useState(false);
  /** Ходов мастера с последнего автосохранения. */
  const [sinceAutosave, setSinceAutosave] = useState<number | null>(null);
  const messagesRef = useRef<ChatMessage[]>([]);
  const rollsRef = useRef<TrayRoll[]>([]);
  const [playerSheet, setPlayerSheet] = useState<CharacterSheet | null>(null);
  const [rolls, setRolls] = useState<TrayRoll[]>([]);
  const [messages, setMessages] = useState<ChatMessage[]>(
    aiAvailable ? [{ id: 0, author: "system", text: WELCOME_APP, time: now() }] : [],
  );
  const [draft, setDraft] = useState("");
  /** Курсор в поле заявки: сюда лоток вставляет бросок. */
  const caret = useRef<{ start: number; end: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [thinking, setThinking] = useState(false);
  /** Второй шаг двухшагового хода идёт: «Отправить» закрыта; `stalled` — ждём дольше минуты. */
  const [updating, setUpdating] = useState<{ stalled: boolean; failed: boolean } | null>(null);
  const updateToken = useRef(0);
  const updateActions = useRef<{ retry: () => void; skip: () => void } | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const nextId = useRef(1);

  const addMessage = useCallback((author: ChatMessage["author"], text: string, model?: string, forMaster?: string) => {
    const message: ChatMessage = { id: nextId.current++, author, text, time: now(), model, ...(forMaster ? { forMaster } : {}) };
    setMessages((prev) => [...prev, message]);
    return message;
  }, []);

  useEffect(() => {
    messagesRef.current = messages;
  }, [messages]);
  useEffect(() => {
    musicPlayer.configure(music);
  }, [music]);
  const sceneMood = party?.scene.mood;
  const sceneTime = party?.scene.time ?? null;
  useEffect(() => {
    if (home) musicPlayer.setMood("menu");
    else if (sceneMood) musicPlayer.setMood(moodForScene(sceneMood, sceneTime));
  }, [home, sceneMood, sceneTime]);
  useEffect(() => {
    rollsRef.current = rolls;
  }, [rolls]);
  // Покупка по прайсу (0.13.0): прайс действует, пока сцена та же (день и место). Сцена сменилась —
  // кнопки «Купить» остаются только у ответа, который её сменил, и у следующих.
  const sceneKey = party ? `${party.scene.day}|${party.scene.location}` : "";
  const [buyFrom, setBuyFrom] = useState(Number.MAX_SAFE_INTEGER);
  useEffect(() => {
    if (!sceneKey) return;
    const lastMaster = [...messagesRef.current].reverse().find((m) => m.author === "master");
    setBuyFrom(lastMaster ? lastMaster.id : nextId.current);
  }, [sceneKey]);

  /** Автосохранение (тихо; ошибка — строкой в чате). */
  const autosaveFailed = useRef("");
  const autosave = useCallback(() => {
    // Сообщения из последнего хода попадают в состояние на следующем кадре.
    window.setTimeout(() => {
      // Герой погиб — автосохранение пропускается: по кругу оно вытеснило бы сохранения, где он
      // жив, а ход до гибели возвращает «Отменить действия мастера» (0.12.0, тест на Sonnet: все
      // пять автосохранений — уже с погибшим героем).
      partyView()
        .then((p) => p.members.some((m) => m.kind === "player" && m.dead))
        .catch(() => false)
        .then((dead) =>
          dead
            ? undefined
            : writeAutosave(messagesRef.current ?? [], rollsRef.current ?? []).then(() => {
                setSinceAutosave(0);
                autosaveFailed.current = "";
              }),
        )
        .catch((e: unknown) => {
          // Та же ошибка — один раз, а не под каждым ходом (0.12.0, тест на Sonnet: память
          // браузера заполнена — строка после каждого ответа мастера).
          const text = `Автосохранение не удалось: ${errorText(e)}`;
          if (autosaveFailed.current === text) return;
          autosaveFailed.current = text;
          addMessage("system", text);
        });
    }, 300);
  }, [addMessage]);

  const ttsError = useCallback((text: string) => addMessage("system", text), [addMessage]);

  /** Строки бросков без кубов в ответе мастера: ход переспрашивается один раз (0.11.3). */
  const bareRolls = useRef<{ playerId: number; note: string } | null>(null);
  const bareRetried = useRef(-1);
  const retryRef = useRef<(note?: string) => void>(() => undefined);
  /** Ответ мастера с голыми строками бросков — запомнить, повтор после конца хода. */
  /** Бойцы с готовыми атаками не сходили, а ход дошёл до героя (пак 0.12.0) — переспросить ход один
   *  раз (решение владельца 10.12.2026). Заметка ждёт конца хода (afterMasterTurn), как и повтор
   *  за голые строки; оба в одном ходу — одной заявкой. */
  const silentCheck = useRef<Promise<void> | null>(null);
  const noteSilentFighters = (playerId: number, raw: string) => {
    // Переспрос уже был — пропущенных доигрывает движок: спутник бьёт сам, противник выжидает
    // (решение владельца 10.12.2026, «смешанный»). Строки — в конец ответа мастера и в его историю.
    if (bareRetried.current === playerId) {
      silentCheck.current = preparedFill(raw)
        .then((lines) => {
          if (lines.length === 0) return;
          const add = `\n\n${lines.join("\n\n")}`;
          devLog.add("engine", `Доиграно движком: ${lines.join(" · ")}`);
          setMessages((prev) => {
            const last = [...prev].reverse().find((m) => m.author === "master");
            if (!last) return prev;
            return prev.map((m) =>
              m.id === last.id
                ? { ...m, text: `${m.text.trimEnd()}${add}`, ...(m.forMaster ? { forMaster: `${m.forMaster.trimEnd()}${add}` } : {}) }
                : m,
            );
          });
          refresh().catch(() => undefined);
        })
        .catch(() => undefined);
      return;
    }
    silentCheck.current = preparedReask(raw)
      .then((note) => {
        if (!note) return;
        devLog.add("warning", note);
        const prev = bareRolls.current;
        bareRolls.current = {
          playerId,
          note: prev && prev.playerId === playerId ? `${prev.note}\n${note}` : note,
        };
      })
      .catch(() => undefined);
  };
  const noteBareRolls = (playerId: number, raw: string) => {
    const lines = bareRollLines(raw);
    if (lines.length === 0 || bareRetried.current === playerId) return;
    bareRolls.current = { playerId, note: bareRollNote(lines) };
    devLog.add("warning", `Броски без кубов: ${lines.join(" · ")}`);
  };
  const afterMasterTurn = useCallback(() => {
    // Мастер объявил бросок — лоток набирает кубы (очередь), кнопка кубов отмечена.
    expectedRoll()
      .then((e) => {
        const key = e ? JSON.stringify(e) : "";
        // Очередь лотка — только при новом объявлении; строка «🎲 Бросок» — под каждым ответом,
        // где бросок объявлен (0.12.0, тест на Sonnet: тот же бросок, объявленный ходом позже, —
        // строки под ответом не было, лоток просил, а игрок не видел).
        if (key !== expectedKey.current) {
          expectedKey.current = key;
          setRollQueueItems(e ? rollQueue(e) : []);
        }
        // Что и какими кубами бросать — строкой под ответом мастера: модель не всегда называет.
        if (e) {
          const line = rollAskLine(e);
          setMessages((prev) => {
            const last = [...prev].reverse().find((m) => m.author === "master");
            if (!last || last.text.includes(line)) return prev;
            // Строку «🎲 Бросок» мастер иногда пишет сам — остаётся одна, от движка (0.11.2).
            const own = last.text
              .split("\n")
              .filter((l) => !l.trimStart().startsWith("🎲 Бросок:"))
              .join("\n")
              .trimEnd();
            return prev.map((m) => (m.id === last.id ? { ...m, text: `${own}\n\n${line}` } : m));
          });
        }
      })
      .catch(() => undefined);
    setSinceAutosave((n) => {
      const next = (n ?? 0) + 1;
      if (next >= AUTOSAVE_EVERY) autosave();
      return next;
    });
    // Мастер написал строки бросков без кубов или пропустил ходы бойцов — переспросить ход один
    // раз (решения владельца 10.12.2026).
    const retryIfNeeded = () => {
      const bare = bareRolls.current;
      if (bare && bareRetried.current !== bare.playerId) {
        bareRolls.current = null;
        bareRetried.current = bare.playerId;
        setTimeout(() => retryRef.current(bare.note), 0);
      }
    };
    const pending = silentCheck.current;
    silentCheck.current = null;
    if (pending) void pending.then(retryIfNeeded);
    else retryIfNeeded();
  }, [autosave]);

  const refresh = useCallback(async () => {
    const [nextParty, nextUndo, nextProposals] = await Promise.all([partyView(), masterUndoInfo(), sheetProposals()]);
    // Герой игрока — по отряду: в «Доме Стрэндж» это Никис, в своей кампании — созданный герой.
    const playerId = nextParty.members.find((m) => m.kind === "player")?.id ?? STRANGE_PLAYER;
    const nextPlayer = await characterSheet(playerId);
    setParty(nextParty);
    setPlayerSheet(nextPlayer);
    setUndo(nextUndo);
    setProposals(nextProposals);
    Promise.all([masterNotes(), customCards()])
      .then(([n, c]) => setKbFresh(kbFreshCount(n, c)))
      .catch(() => undefined);
    Promise.all([recruitInfo(), recruitRequests()])
      .then(([info, list]) => {
        setRecruit(info);
        setRecruits(list);
      })
      .catch(() => undefined);
    xpStatus()
      .then(setXp)
      .catch(() => setXp(null));
  }, []);

  useEffect(() => {
    if (!engineAvailable) return;
    // Указатель базы знаний — чтобы мастер видел оглавление базы и ссылался на карточки.
    setKbCards(kbIndex())
      .catch(() => undefined)
      .then(refresh)
      .catch((e: unknown) => addMessage("system", `Не удалось загрузить отряд: ${errorText(e)}`));
  }, [engineAvailable, refresh, addMessage]);

  useEffect(() => {
    if (!engineAvailable) return;
    characterSheet(activeId)
      .then(setSheet)
      .catch((e: unknown) => addMessage("system", `Не удалось загрузить лист: ${errorText(e)}`));
  }, [engineAvailable, activeId, party, addMessage]);

  useEffect(() => {
    if (!engineAvailable) return;
    let cancelled = false;
    // Ошибка «не владеет магией» — нормальный случай: у персонажа просто нет вкладки заклинаний.
    spellbook(activeId)
      .then((next) => !cancelled && setBook(next))
      .catch(() => !cancelled && setBook(null));
    return () => {
      cancelled = true;
    };
  }, [engineAvailable, activeId, party]);

  useEffect(() => {
    if (!engineAvailable) return;
    let cancelled = false;
    Promise.all([characterDetails(activeId), loadInventory(activeId)])
      .then(([d, i]) => {
        if (cancelled) return;
        setDetails(d);
        setInv(i);
      })
      .catch((e: unknown) => !cancelled && addMessage("system", `Не удалось загрузить полный лист: ${errorText(e)}`));
    return () => {
      cancelled = true;
    };
  }, [engineAvailable, activeId, party, addMessage]);

  useEffect(() => {
    if (!engineAvailable) return;
    listCampaigns()
      .then(setCampaigns)
      .catch(() => undefined);
    // Есть сохранение — игра сразу продолжается с последнего; нет — главный экран.
    listAutosaves()
      .then(async (list) => {
        if (list.length === 0 && currentCampaignId() !== STRANGE_ID) {
          // У своей кампании нет сохранений — вернуться к «Дому Стрэндж».
          applyCampaign(STRANGE_ID);
          setCurrentCampaignId(STRANGE_ID);
          setCampaignId(STRANGE_ID);
          list = await listAutosaves();
        }
        setAutosaves(list);
        const last = list[0];
        if (!last) return;
        continueFrom(await readAutosave(last.slot));
      })
      .catch(() => undefined);
  }, [engineAvailable]);

  /** Куб из формулы броска мастера: первая группа «NdM»; неизвестный — d6. */
  const dieOf = (expression: string): DieId => {
    const sides = /d(\d+)/i.exec(expression)?.[1];
    const die = `d${sides}`;
    return (["d4", "d6", "d8", "d10", "d12", "d20", "d100"] as string[]).includes(die) ? (die as DieId) : "d6";
  };

  /** Открытые броски мастера — в лог кубов; тайные игрок не видит. */
  const logMasterRolls = useCallback((list: MasterRoll[]) => {
    if (list.length === 0) return;
    // Тайные броски тоже в лотке, но свёрнутыми: «🔒 Тайный бросок мастера», числа — по нажатию.
    const entries: TrayRoll[] = list.map((r) => ({
      id: nextId.current++,
      time: now(),
      // Куб — по формуле броска («2d8+3» → d8), а не всегда d6.
      die: r.d20 !== null ? "d20" : dieOf(r.expression),
      values: r.d20 !== null ? [r.d20] : r.dice,
      total: r.total,
      master: { who: r.who, what: r.what, line: r.line, outcome: r.outcome, hidden: r.hidden },
    }));
    setRolls((prev) => [...entries.reverse(), ...prev].slice(0, MAX_ROLLS));
  }, []);

  /** Итог броска игрока, который посчитал движок по листу, — в лог лотка. */
  const logPlayerRoll = useCallback(() => {
    playerRoll()
      .then((line) => {
        if (!line) return;
        const at = line.indexOf(": ");
        const entry: TrayRoll = {
          id: nextId.current++,
          time: now(),
          die: "d20",
          values: [],
          total: 0,
          master: { who: "", what: at > 0 ? line.slice(0, at) : "", line, outcome: null, player: true },
        };
        setRolls((prev) => [entry, ...prev].slice(0, MAX_ROLLS));
      })
      .catch(() => undefined);
  }, []);

  /** Итоги хода мастера — в журнал разбора, под ответом — только краткая сводка. */
  const recordTurn = useCallback(
    (messageId: number, turn: { actions: MasterAction[]; rolls: MasterRoll[]; fabricated: string[]; raw: string[]; model?: string }) => {
      devLog.add(
        "master",
        `${turn.model ?? "Мастер"}: ответ${turn.raw.length > 1 ? ` (${turn.raw.length} запроса к модели)` : ""}`,
        turn.raw.join("\n\n──────── следующий запрос к модели ────────\n\n"),
      );
      // Тайный бросок в журнале свёрнут: подробности — по нажатию на запись.
      for (const r of turn.rolls) {
        if (r.hidden) devLog.add("roll", "🔒 Тайный бросок мастера", r.line);
        else devLog.add("roll", r.line);
      }
      for (const a of turn.actions) devLog.add(a.ok ? "engine" : "refusal", a.summary);
      if (turn.fabricated.length > 0) devLog.add("warning", `Бросок не из движка: ${turn.fabricated.join(", ")}`);
      const ok = turn.actions.filter((a) => a.ok).length;
      const failedCount = turn.actions.length - ok;
      // Опыт начислен — игрок видит это строкой движка под рассказом (мастер о нём молчал, 05.12.2026).
      const xp = xpLines(turn.actions);
      setMessages((prev) =>
        prev.map((m) =>
          m.id === messageId
            ? {
                ...m,
                text: xp && !m.text.includes(xp) ? `${m.text.trimEnd()}\n\n${xp}` : m.text,
                fabricated: turn.fabricated,
                engine: turn.actions.length > 0 ? { ok, failed: failedCount } : undefined,
              }
            : m,
        ),
      );
      // Лист меняют не только команды: урон пула и бросок героя (кость хитов, лечение, урон по
      // цели) движок записывает сам, без команд (09.12.2026). В двухшаговом ходе без команд лист
      // отставал на ход (0.12.0, тест: кость хитов +14 видна только после следующей заявки) —
      // обновляется всегда.
      refresh().catch(() => undefined);
    },
    [refresh],
  );

  useEffect(() => {
    if (aiAvailable) return;
    let cancelled = false;
    getSample().then((fn) => {
      if (cancelled) return;
      setSample(() => fn);
      setMessages((prev) => [
        { id: nextId.current++, author: "system", text: fn ? WELCOME_CLAUDE : WELCOME_NONE, time: now() },
        ...prev,
      ]);
    });
    return () => {
      cancelled = true;
    };
  }, [aiAvailable]);

  useEffect(() => {
    aiSettings()
      .then((settings) => {
        setAi(settings);
        if (settings.has_key && settings.claude !== true) return aiListModels(settings.provider).then(setModels);
        return undefined;
      })
      .catch((e: unknown) => addMessage("system", `ИИ: ${errorText(e)}`));
  }, [aiAvailable, addMessage]);

  const lucky = playerSheet?.resources.find((r) => r.id === LUCKY_ID) ?? null;

  function addRoll(roll: RollResult) {
    setRolls((prev) => [{ ...roll, id: nextId.current++, time: now() }, ...prev].slice(0, MAX_ROLLS));
  }

  function updateLucky(pool: ResourcePool) {
    const patch = (s: CharacterSheet | null) =>
      s && s.id === playerSheet?.id
        ? { ...s, resources: s.resources.map((r) => (r.id === pool.id ? pool : r)) }
        : s;
    setPlayerSheet(patch);
    setSheet(patch);
    refresh().catch(() => undefined);
  }

  // Мастер подключён, а вступление ещё не звучало — открыть сцену сейчас.
  useEffect(() => {
    if (!masterReady || !masterKnown || thinking) return;
    if (!messages.some((m) => m.text === OPENING_PENDING)) return;
    setMessages((prev) => prev.filter((m) => m.text !== OPENING_PENDING));
    setOpening(true);
  }, [masterReady, masterKnown, messages, thinking]);

  // Первый запуск без выбранной модели — сразу настройки ИИ.
  useEffect(() => {
    if (!masterKnown || masterReady) return;
    try {
      if (window.localStorage.getItem("dnd.firstRunDone")) return;
      window.localStorage.setItem("dnd.firstRunDone", "1");
    } catch {
      return;
    }
    setSettingsTab("ai");
    setOpenWindow("settings");
  }, [masterKnown, masterReady]);

  // Окно закрыто — список сохранений мог измениться (удаление, ручное сохранение).
  useEffect(() => {
    if (openWindow === null) listAutosaves().then(setAutosaves).catch(() => undefined);
  }, [openWindow]);

  // Вступление мастера: после отрисовки новой игры, когда чат и отряд уже новые.
  useEffect(() => {
    if (!opening) return;
    setOpening(false);
    if (!masterReady || !masterKnown) {
      // Вступление ждёт мастера: метка уходит в сохранение и срабатывает после подключения модели.
      setMessages((prev) =>
        prev.some((m) => m.text === OPENING_PENDING)
          ? prev
          : [...prev, { id: nextId.current++, author: "system", text: OPENING_PENDING, time: now(), hidden: true }],
      );
      return;
    }
    const message: ChatMessage = { id: nextId.current++, author: "player", text: OPENING_REQUEST, time: now(), hidden: true };
    setMessages((prev) => [...prev, message]);
    request(message);
    // request берёт данные этой отрисовки; эффект срабатывает раз на новую игру.
  }, [opening]);

  function sendToChat(text: string) {
    // Бросок встаёт туда, где стоял курсор в заявке (выделенное заменяется), иначе — в конец.
    setDraft((prev) => {
      const at = caret.current;
      if (!at || !prev.trim() || at.end > prev.length || at.start > at.end) {
        return prev.trim() ? `${prev.trimEnd()} ${text}` : text;
      }
      const before = prev.slice(0, at.start);
      const after = prev.slice(at.end);
      const left = before && !/\s$/.test(before) ? " " : "";
      const right = after && !/^\s/.test(after) ? " " : "";
      const end = before.length + left.length + text.length;
      caret.current = { start: end, end };
      return `${before}${left}${text}${right}${after}`;
    });
    setDiceOpen(false);
    setTab("dialog");
  }

  /**
   * Старый чат вне окна истории — движку для поиска мастером (`query chat`). Отправляется,
   * только когда изменился: окно сдвигается порциями, а не каждый ход.
   */
  function archiveOldChat(old: ChatMessage[]) {
    const key = `${old.length}:${old[old.length - 1]?.id ?? 0}`;
    if (archiveKeyRef.current === key) return;
    archiveKeyRef.current = key;
    void syncChatArchive(old.map((m) => ({ id: m.id, author: m.author, text: m.text }))).catch((e) =>
      devLog.add("warning", `Старый чат не передан движку: ${errorText(e)}`),
    );
  }

  function historyWith(playerMessage: ChatMessage) {
    // Только сообщения до заявки: оборванный ответ после неё при повторе не уходит мастеру.
    // Последние заявки с ответами — раннюю часть диалога мастеру заменяет хроника.
    const prior = messages.filter((m) => m.id < playerMessage.id && (m.author === "player" || m.author === "master"));
    const recent = recentTurns(prior, playerMessage);
    archiveOldChat(prior.slice(0, prior.length - (recent.length - 1)));
    // Мастеру — его ответы как он их написал (теги пула целы), а не текст чата с итогами бросков
    // и строками движка: иначе слабая модель подражает строкам движка (H1, 0.11.3).
    const turns = recent.map((m) => ({
      role: m.author === "player" ? ("player" as const) : ("master" as const),
      text: m.author === "master" && m.forMaster ? m.forMaster : m.text,
    }));
    return compressHistory(turns);
  }

  /** Двухшаговый ход для того, кто сейчас ведёт мастера. */
  function twoStepNow(): boolean {
    return twoStepFor(masterMode === "claude" ? "claude" : (ai?.provider ?? "gemini"));
  }

  /** Размер запроса мастеру — в «Логирование»; переполнение окна — предупреждением. */
  function logPromptSize(
    tokens: number | null,
    chars: number,
    cached: number | null = null,
    cacheWrite: number | null = null,
  ) {
    const limit = models.find((m) => m.id === ai?.model)?.input_token_limit ?? null;
    const size = promptSize(tokens, chars, limit, cached, cacheWrite);
    if (size.overflow) devLog.add("warning", `Запрос мастеру почти заполнил окно модели: ${size.text}`);
    return size.text;
  }

  function send(text: string) {
    const playerMessage = addMessage("player", text);
    setDraft("");
    caret.current = null;
    setFailed(null);
    request(playerMessage);
  }

  function request(playerMessage: ChatMessage) {
    if (masterMode === "claude" && sample) {
      const tierName = CLAUDE_TIERS.find((t) => t.id === tier)?.name ?? "Claude";
      sendInPage(
        (system, history, show, signal) => claudeMasterReply(sample, system, history, tier, show, signal),
        tierName,
        playerMessage,
      );
      return;
    }
    if (masterMode === "browser") {
      sendInPage(
        (system, history, show, signal, parts) => webAiGenerate(system, history, signal, parts, show),
        ai?.model ?? "Мастер",
        playerMessage,
      );
      return;
    }
    if (masterMode !== "provider") return;
    if (!ai?.model) {
      addMessage("system", "Выберите модель мастера: Меню → Настройки → ИИ-мастер.");
      setFailed({ playerId: playerMessage.id, partialId: null });
      return;
    }
    const controller = new AbortController();
    abortRef.current = controller;
    setThinking(true);
    const twoStep = twoStepNow();
    aiChat(historyWith(playerMessage), kbExtraFor(playerMessage.text), twoStep, shortSheet(), narration())
      .then((reply) => {
        if (controller.signal.aborted) {
          setFailed({ playerId: playerMessage.id, partialId: null });
          return;
        }
        const size = logPromptSize(
          reply.prompt_tokens,
          reply.prompt_chars,
          reply.cached_tokens,
          reply.cache_write_tokens,
        );
        const message = addMessage(
          "master",
          reply.hero_roll ? `${reply.hero_roll}\n\n${reply.text}` : reply.text,
          reply.model,
          reply.history_text,
        );
        readySignal();
        devLog.add(
          "engine",
          `Шаг 1 · ${reply.model}: ${usageLine(reply)}`,
          blocksLine(reply),
        );
        logMasterRolls(reply.rolls);
        logPlayerRoll();
        recordTurn(message.id, { ...reply, model: `${reply.model} · ${size}` });
        noteBareRolls(playerMessage.id, reply.raw[0] ?? "");
        noteSilentFighters(playerMessage.id, reply.raw[0] ?? "");
        // Экономия: мастер пометил ход как разговор без изменений — второй запрос не нужен.
        if (!reply.pending_update || (reply.no_changes && skipEmptyUpdate())) {
          if (reply.no_changes) devLog.add("engine", "Ход без изменений — второй шаг пропущен");
          afterMasterTurn();
          return;
        }
        runUpdate(
          message.id,
          () =>
            aiUpdate(playerMessage.text, reply.text, reply.written_commands).then((update) => {
              devLog.add("engine", `Шаг 2 · ${update.model}: ${usageLine(update)}`, blocksLine(update));
              return update;
            }),
          reply.model,
          reply.fabricated,
          reply.written_commands,
        );
      })
      .catch((e: unknown) => {
        setFailed({ playerId: playerMessage.id, partialId: null });
        devLog.add("error", "Мастер не ответил", e instanceof Error ? `${e.name}: ${e.message}\n${e.stack ?? ""}` : errorText(e));
        if (!controller.signal.aborted) addMessage("system", errorText(e));
      })
      .finally(() => setThinking(false));
  }

  /**
   * Второй шаг двухшагового хода: команды движка по рассказу мастера. Пока он идёт, кнопка
   * «Отправить» закрыта (поле ввода — нет). Через минуту ожидание можно пропустить: шаг
   * доработает сам; при сбое — повторить или пропустить. Пропуск после сбоя выполняет
   * команды, которые мастер написал в рассказе сам (`written`), — иначе они терялись.
   */
  function runUpdate(
    messageId: number,
    job: () => Promise<{ actions: MasterAction[]; raw: string[] }>,
    model: string,
    fabricated: string[],
    written = "",
  ) {
    const token = ++updateToken.current;
    let failed = false;
    setUpdating({ stalled: false, failed: false });
    updateActions.current = {
      retry: () => runUpdate(messageId, job, model, fabricated, written),
      skip: () => {
        updateToken.current++;
        setUpdating(null);
        if (failed && written.trim()) {
          void applyWritten(messageId, written, model, fabricated).finally(afterMasterTurn);
          return;
        }
        afterMasterTurn();
      },
    };
    const timer = window.setTimeout(() => {
      if (updateToken.current === token) setUpdating({ stalled: true, failed: false });
    }, UPDATE_TIMEOUT_MS);
    job()
      .then((result) => {
        // Ход записывается, даже если игрок перестал ждать: движок уже выполнил команды.
        recordTurn(messageId, { actions: result.actions, rolls: [], fabricated, raw: result.raw, model: `${model} · обновление данных` });
        if (updateToken.current === token) {
          setUpdating(null);
          afterMasterTurn();
        }
      })
      .catch((e: unknown) => {
        failed = true;
        devLog.add("error", "Обновление данных по рассказу не удалось", typeof e === "string" ? e : errorText(e));
        if (updateToken.current === token) setUpdating({ stalled: true, failed: true });
      })
      .finally(() => window.clearTimeout(timer));
  }

  /** Второй шаг не удался и пропущен: движок выполняет команды, написанные мастером в рассказе. */
  async function applyWritten(messageId: number, written: string, model: string, fabricated: string[]) {
    try {
      const turn = (await masterUpdateApply(written)) as MasterTurn;
      recordTurn(messageId, { actions: turn.actions, rolls: [], fabricated, raw: [written], model: `${model} · команды из рассказа` });
      devLog.add(
        "engine",
        "Второй шаг пропущен — выполнены команды из рассказа мастера",
        turn.actions.map((a) => `${a.ok ? "✓" : "✗"} ${a.summary}`).join("\n"),
      );
    } catch (e) {
      devLog.add("error", "Команды из рассказа мастера не выполнены", errorText(e));
    }
  }

  /** Повтор заявки после сбоя: оборванный ответ убирается, заявка уходит заново. */
  function retry() {
    const f = failed;
    if (!f) return;
    const playerMessage = messages.find((m) => m.id === f.playerId);
    if (!playerMessage) return;
    setFailed(null);
    if (f.partialId !== null) setMessages((prev) => prev.filter((m) => m.id !== f.partialId));
    request(playerMessage);
  }

  /**
   * Ход мастера на стороне страницы (Claude внутри Claude или модель со своим ключом в веб-версии):
   * броски и запросы движка, команды и повтор отклонённых команд — как в приложении.
   */
  function sendInPage(gen: PageGenerator, tierName: string, playerMessage: ChatMessage) {
    const controller = new AbortController();
    abortRef.current = controller;
    const reply: ChatMessage = { id: nextId.current++, author: "master", text: "", time: now(), model: tierName };
    /** Ход для истории мастера: ответ модели с тегами пула (H1, 0.11.3). */
    let forMaster = "";
    // Ответ приходит потоком: первая часть добавляет сообщение, следующие обновляют его.
    const show = (text: string) => {
      const extra = forMaster ? { forMaster } : {};
      setMessages((prev) =>
        prev.some((m) => m.id === reply.id)
          ? prev.map((m) => (m.id === reply.id ? { ...m, text, ...extra } : m))
          : [...prev, { ...reply, text, ...extra }],
      );
    };
    setThinking(true);
    const twoStep = twoStepNow();
    const rolled: MasterRoll[] = [];
    const raw: string[] = [];
    // Рассказ из ответов с запросами бросков — игрок его видит, продолжение дописывается следом.
    const prose: string[] = [];
    let carried = "";
    const showWith = (text: string) => show([...prose, text].filter(Boolean).join("\n\n"));
    /** Есть ли в ответе рассказ помимо блоков команд. */
    const hasProse = (text: string) => text.replace(/```[\s\S]*?```/g, "").trim().length > 0;
    // Мастер оборвал ход на броске: числа есть, а чем кончилось — не написал.
    let brokenTail = false;
    /** Итог броска героя, внесённого движком (атака, урон, лечение), — строкой перед рассказом. */
    let heroLine = "";
    /** Итог хода: пустой рассказ (мастер прислал только команды) заменяется подсказкой. */
    const finish = (text: string) => {
      if (text.trim()) {
        show(heroLine ? `${heroLine}\n\n${text}` : text);
        return;
      }
      setMessages((prev) => prev.filter((m) => m.id !== reply.id));
      addMessage("system", "Мастер прислал ход без рассказа. Нажмите «Повторить ход», чтобы переспросить.");
    };
    /** Подсказка, если мастер не описал итог бросков. */
    const warnBrokenTail = () => {
      if (!brokenTail) return;
      addMessage(
        "system",
        "Мастер не описал, чем кончились броски. Нажмите «Повторить ход», чтобы переспросить.",
      );
    };
    const history = historyWith(playerMessage);
    let system = "";
    let parts: string[] = [];
    const withRolls = async (req: MasterRequest) => {
      system = req.system;
      parts = req.system_parts ?? [];
      heroLine = req.hero_roll ?? "";
      history[history.length - 1] = { role: "player", text: req.turn };
      for (let round = 0; ; round++) {
        const text = await gen(system, history, showWith, controller.signal, parts);
        raw.push(text);
        const r = round < MAX_ROLL_ROUNDS ? await masterRolls(text) : null;
        if (!r) return text;
        rolled.push(...r.rolls);
        if (r.prose) prose.push(r.prose);
        if (r.carried) carried += `${r.carried}\n`;
        showWith("");
        history.push({ role: "master", text }, { role: "player", text: r.feedback });
      }
    };
    masterContext(playerMessage.text, kbExtraFor(playerMessage.text), twoStep, shortSheet(), narration())
      .then(withRolls)
      .then(async (text) => {
        brokenTail = prose.length > 0 && !hasProse(text);
        // Выражения пула [[1d8+3]]: движок считает итог из кубов хода и подставляет числом.
        // Часть до запроса броска, которую продолжение пересказало, — не дважды (0.11.2).
        const joined = joinRounds(prose, text);
        forMaster = await masterHistoryText(joined);
        const pooled = await masterPool(joined, !twoStep);
        rolled.push(...pooled.rolls);
        if (pooled.commands) carried += `${pooled.commands}\n`;
        const full = pooled.text;
        if (twoStep) return { narration: await masterNarration(full), turn: null };
        // Команды движка из ответа (ячейки, заклинания) выполняет движок, в чате остаётся текст.
        const turn = await masterApply(`${full}\n${carried}`, rolled.flatMap((r) => [...r.dice, r.total]), playerMessage.text);
        const baseLen = history.length;
        // Отказы движка: один повтор — мастер присылает исправленные команды.
        const request = repairRequest(turn.actions);
        if (request) {
          history.push({ role: "master", text }, { role: "player", text: request });
          try {
            const fix = await gen(system, history, () => undefined, controller.signal, parts);
            raw.push(fix);
            const fixed = await masterRepair(fix);
            turn.actions.push(...fixed.map((a) => ({ ...a, summary: `исправлено: ${a.summary}` })));
          } catch (e) {
            devLog.add("error", "Повтор команд не удался", errorText(e));
          }
        }
        // Рассказчик сменил время суток или герой ушёл, а сцена — нет: до показа мастер присылает
        // время и место или переписывает ход (время и место двигает только мастер).
        const check = await masterTurnCheck(turn.text);
        if (check) {
          history.length = baseLen;
          history.push({ role: "master", text }, { role: "player", text: check });
          try {
            const fix = await gen(system, history, () => undefined, controller.signal, parts);
            raw.push(fix);
            const fixed = await masterApplyTurnCheck(fix);
            if (fixed.text) {
              turn.text = fixed.text;
              forMaster = await masterHistoryText(fix);
            }
            turn.actions.push(...fixed.actions.map((a) => ({ ...a, summary: `проверка хода: ${a.summary}` })));
          } catch (e) {
            devLog.add("error", "Проверка хода не удалась", errorText(e));
          }
        }
        return { narration: null, turn };
      })
      .then(({ narration, turn }) => {
        const size = logPromptSize(null, system.length + history.reduce((n, m) => n + m.text.length, 0));
        if (turn) {
          finish(turn.text);
          warnBrokenTail();
          logMasterRolls(rolled);
          logPlayerRoll();
          recordTurn(reply.id, { ...turn, rolls: rolled, raw, model: `${tierName} · ${size}` });
          noteBareRolls(playerMessage.id, raw[0] ?? "");
          noteSilentFighters(playerMessage.id, raw[0] ?? "");
          afterMasterTurn();
          return;
        }
        if (!narration) return;
        finish(narration.text);
        warnBrokenTail();
        logMasterRolls(rolled);
        // Ответ вне игры: учёт («начисли опыт») движок уже выполнил — строки ✦, «⚙ движок» и
        // свежая панель отряда, как у игрового хода (0.11.2).
        const oocActions = narration.out_of_game ? (narration.actions ?? []) : [];
        recordTurn(reply.id, { actions: oocActions, fabricated: [], rolls: rolled, raw, model: `${tierName} · ${size}` });
        // Двухшаговый ход: голые строки бросков и несходившие бойцы — так же, как в одношаговом.
        if (!narration.out_of_game) {
          noteBareRolls(playerMessage.id, raw[0] ?? "");
          noteSilentFighters(playerMessage.id, raw[0] ?? "");
        }
        const written = `${carried}${narration.written}`.trim();
        // Ответ вне игры «((…))» — второй шаг не нужен: мир стоит.
        if (narration.out_of_game) {
          devLog.add("engine", "Ответ вне игры — второй шаг пропущен");
          afterMasterTurn();
          return;
        }
        // Экономия: ход-разговор без изменений — второй запрос не отправляется.
        if (narration.no_changes && !written && skipEmptyUpdate()) {
          devLog.add("engine", "Ход без изменений — второй шаг пропущен");
          afterMasterTurn();
          return;
        }
        runUpdate(
          reply.id,
          async () => {
            const req = await masterUpdateRequest(playerMessage.text, narration.text, written);
            const ask = [{ role: "player" as const, text: req.turn }];
            const quiet = new AbortController().signal;
            const out = await gen(req.system, ask, () => undefined, quiet);
            const turnOut = (await masterUpdateApply(out)) as MasterTurn;
            const actions = [...turnOut.actions];
            const rawOut = [out];
            const repair = repairRequest(actions);
            if (repair) {
              try {
                const fix = await gen(
                  req.system,
                  [
                    ...ask,
                    { role: "master", text: out },
                    { role: "player", text: `${repair}\nОтветь JSON {"commands":[...]} только с исправленными командами.` },
                  ],
                  () => undefined,
                  quiet,
                );
                rawOut.push(fix);
                const fixed = (await masterUpdateApply(fix, true)) as MasterAction[];
                actions.push(...fixed.map((a) => ({ ...a, summary: `исправлено: ${a.summary}` })));
              } catch (e) {
                devLog.add("error", "Повтор команд не удался", errorText(e));
              }
            }
            return { actions, raw: rawOut };
          },
          tierName,
          [],
          written,
        );
      })
      .catch((e: unknown) => {
        const partial = typeof e === "object" && e !== null && "text" in e ? (e as { text?: string }).text : undefined;
        if (partial) show(`${partial}\n\n(ответ прерван)`);
        setFailed({ playerId: playerMessage.id, partialId: partial ? reply.id : null });
        // Ошибка не от Claude (исключение движка или кода) — в «Логирование» целиком (0.11.3:
        // «Мастер не ответил» без причины, повтор помогал).
        const detail =
          e instanceof Error
            ? `${e.name}: ${e.message}\n${e.stack ?? ""}`
            : typeof e === "string"
              ? e
              : `${sampleErrorText(e)}\n${JSON.stringify(e)}`;
        devLog.add("error", "Мастер не ответил", detail);
        addMessage("system", typeof e === "string" ? e : sampleErrorText(e));
      })
      .finally(() => setThinking(false));
  }

  function stop() {
    abortRef.current?.abort();
  }

  function changeModel(model: string) {
    const next = CLAUDE_TIERS.find((t) => t.id === model);
    if (next && !aiAvailable) {
      setTier(next.id);
      saveTier(next.id);
      if (sample) {
        addMessage("system", `Мастера ведёт ${next.name}. Контекст сцены сохранён.`);
        return;
      }
      // Доступ к Claude мог появиться после загрузки страницы (разрешение, медленный ответ
      // платформы) — спрашиваем ещё раз, а не молчим.
      void getSample().then((fn) => {
        if (fn) {
          setSample(() => fn);
          addMessage("system", `Мастера ведёт ${next.name}. Контекст сцены сохранён.`);
        } else {
          addMessage(
            "system",
            "Claude недоступен на этой странице: платформа не дала доступ к модели. Обновите страницу; если не поможет — откройте артефакт заново из списка артефактов.",
          );
        }
      });
      return;
    }
    if (!ai || !model) return;
    aiSelectModel(ai.provider, model)
      .then((settings) => {
        setAi(settings);
        // Кэш запроса у каждой модели свой: первый ход новой модели пишет его заново.
        const cached = ["anthropic", "openai", "gemini"].includes(settings.provider);
        addMessage(
          "system",
          `Мастера ведёт модель ${model}. Контекст сцены сохранён.${
            cached && messages.length > 2
              ? " Первый ход новой модели дороже обычного: кэш запроса пишется заново (у Claude — около +40 тыс. токенов)."
              : ""
          }`,
        );
      })
      .catch((e: unknown) => addMessage("system", errorText(e)));
  }

  /** Покупка по прайсу кнопкой у строки товара (0.13.0): деньги и предмет — движком, мастер
   *  узнает из журнала движка в следующем ходу. */
  function buy(item: string, price: string, quantity: number) {
    setBusy(true);
    playerBuy(item, price, quantity)
      .then(async (lines) => {
        await refresh();
        addMessage("engine", lines.join("\n"));
        autosave();
      })
      .catch((e: unknown) => addMessage("system", errorText(e)))
      .finally(() => setBusy(false));
  }

  /** Повтор хода: отменяет действия мастера и шлёт последнюю заявку игрока заново.
   *  Нужен, когда мастер прислал пустой или оборванный рассказ. */
  function retryTurn(note?: string) {
    const last = [...messages].reverse().find((m) => m.author === "player" && !m.hidden);
    if (!last) return;
    undoMasterTurn()
      .then(async (actions) => {
        if (note) {
          addMessage(
            "engine",
            note.includes("не сходили")
              ? "Мастер пропустил ходы бойцов — ход переспрошен, чтобы рассказ сошёлся с движком"
              : note.includes("не по инициативе")
                ? "Мастер нарушил очерёдность ходов — ход переспрошен по инициативе"
                : "Мастер записал броски без кубов — ход переспрошен, чтобы рассказ сошёлся с движком",
          );
        } else if (actions.length > 0) {
          addMessage("engine", `Отменены действия мастера (${actions.length}) — спрашиваю заново`);
        }
        await refresh();
        setMessages((prev) => prev.filter((m) => m.author !== "master" || m.id < last.id));
        // Пометка — только в запросе мастеру, в чате заявка прежняя.
        request(note ? { ...last, text: `${last.text}\n${note}` } : last);
      })
      .catch((e: unknown) => {
        addMessage("system", errorText(e));
        refresh().catch(() => undefined);
      });
  }

  retryRef.current = retryTurn;

  function undoMaster() {
    undoMasterTurn()
      .then(async (actions) => {
        addMessage(
          "engine",
          actions.length > 0
            ? `Отменены действия мастера (${actions.length}): ${actions.join("; ")}`
            : "Ход мастера отменён: команд не было, откатились броски этого хода",
        );
        await refresh();
      })
      .catch((e: unknown) => {
        addMessage("system", errorText(e));
        refresh().catch(() => undefined);
      });
  }

  function loaded(save: ParsedSave, report: LoadReport, fromFile = false) {
    const maxId = Math.max(0, ...save.chat.map((m) => m.id), ...save.rolls.map((r) => r.id));
    nextId.current = maxId + 1;
    // Загрузка очищает старый чат в движке — при следующем ходе он уйдёт заново.
    archiveKeyRef.current = "";
    setMessages(save.chat);
    setRolls(save.rolls);
    partyView()
      .then((p) => setActiveId(p.members.find((m) => m.kind === "player")?.id ?? STRANGE_PLAYER))
      .catch(() => undefined);
    setOpenWindow(null);
    setCreating(false);
    setHome(false);
    setPlayed(true);
    const extra =
      report.supplemented.length > 0 ? ` Дополнено из приложения: ${report.supplemented.join("; ")}.` : "";
    addMessage("system", `Загружено сохранение: День ${report.day}, ${placeName(report.location)}.${extra}`);
    setFailed(null);
    refresh().catch((e: unknown) => addMessage("system", errorText(e)));
    adoptCampaign(save.engine as Record<string, unknown>);
    if (fromFile) {
      // Сейв из файла — отдельной ручной ячейкой: автосохранения по кругу его не вытеснят.
      window.setTimeout(() => {
        writeManualSave(messagesRef.current ?? [], rollsRef.current ?? [], `Из файла · День ${report.day}`)
          .then(() => listAutosaves().then(setAutosaves))
          .catch((e: unknown) => addMessage("system", `Сейв из файла не записан в ячейку: ${errorText(e)}`));
      }, 300);
    }
    autosave();
  }

  /**
   * Сохранение (в том числе из файла) принадлежит своей кампании: автосохранения пишутся в неё,
   * а если кампании нет на устройстве — она добавляется в список, чтобы сейв не потерялся.
   */
  function adoptCampaign(engine: Record<string, unknown>) {
    const c = (engine.campaign ?? null) as { id?: unknown; title?: unknown; heroes?: unknown } | null;
    const id = c && typeof c.id === "string" && c.id ? c.id : STRANGE_ID;
    if (id !== campaignId) {
      applyCampaign(id);
      setCurrentCampaignId(id);
      setCampaignId(id);
      setKbCards(kbIndex()).catch(() => undefined);
    }
    if (id === STRANGE_ID || campaigns.some((x) => x.id === id)) return;
    const hero = (Array.isArray(c?.heroes) ? c.heroes[0] : null) as Partial<HeroSpec> | null;
    const scene = (engine.scene ?? {}) as { day?: unknown };
    const cls = hero?.classes?.[0];
    const info: CampaignInfo = {
      id,
      title: typeof c?.title === "string" && c.title ? c.title : `Путь героя ${hero?.name ?? ""}`.trim(),
      createdAt: new Date().toISOString(),
      startDay: typeof scene.day === "number" ? scene.day : CURRENT_DAY,
      hero: {
        name: hero?.name ?? "Герой",
        summary: [hero?.species, cls ? `${cls.name} ${cls.level}` : null].filter(Boolean).join(" · "),
        portrait: hero?.portrait ?? "",
      },
    };
    addCampaign(info).catch(() => undefined);
    setCampaigns((prev) => [info, ...prev.filter((x) => x.id !== id)]);
  }

  function openFullSheet(id: string) {
    setKbCharacter(id);
    setOpenWindow("knowledge");
  }

  function menu(action: MenuAction) {
    if (action === "home") {
      setHome(true);
      return;
    }
    if (action === "knowledge") {
      setKbCharacter(null);
      setKbFresh(0);
    }
    if (action === "settings") setSettingsTab("game");
    setOpenWindow(action);
  }

  function homeAction(action: HomeAction) {
    switch (action) {
      case "continue": {
        const last = autosaves[0];
        if (played || !last) {
          // Без сохранений «Продолжить» начинает игру с начала — мастер её открывает.
          if (!played) setOpening(true);
          setHome(false);
          setPlayed(true);
          return;
        }
        readAutosave(last.slot)
          .then(continueFrom)
          .catch((e: unknown) => addMessage("system", `Автосохранение не загрузилось: ${errorText(e)}`));
        return;
      }
      case "campaign":
        switchCampaign(STRANGE_ID, "ask");
        return;
      case "new":
        setCreating(true);
        return;
      case "load":
        setOpenWindow("load");
        return;
      case "settings":
        setSettingsTab("game");
        setOpenWindow("settings");
        return;
      case "reference":
        setOpenWindow("reference");
        return;
      case "exit":
        void exitApp();
        return;
    }
  }

  /**
   * Переход к другой кампании: сохранения и база знаний переключаются, игра продолжается
   * с последнего автосохранения кампании. `then`: "ask" — показать окно сохранений «Дома Стрэндж»,
   * "stay" — остаться в главном меню (игра загрузится по «Продолжить»).
   */
  function switchCampaign(id: string, then: "load" | "ask" | "stay" = "load") {
    const same = id === campaignId;
    applyCampaign(id);
    setCurrentCampaignId(id);
    setCampaignId(id);
    if (!same) setPlayed(false);
    setKbCards(kbIndex()).catch(() => undefined);
    listAutosaves()
      .then(async (list) => {
        setAutosaves(list);
        if (then === "stay") return;
        if (then === "ask") {
          setOpenWindow("continue");
          return;
        }
        const last = list[0];
        if (last) continueFrom(await readAutosave(last.slot));
        else addMessage("system", "У этой кампании нет сохранений.");
      })
      .catch((e: unknown) => addMessage("system", errorText(e)));
  }

  /** Удаляет свою кампанию: все её сохранения и запись в списке. */
  async function deleteCampaign(id: string) {
    try {
      if (isTauriApp()) await invokeTauri("campaign_delete_saves", { campaign: id });
      else {
        setAutosaveCampaign(id);
        await deleteAllSaves();
        setAutosaveCampaign(campaignId);
      }
      await removeCampaign(id);
      setCampaigns((prev) => prev.filter((c) => c.id !== id));
      if (id === campaignId) {
        // Удалена кампания, в которой играли: игрок остаётся в главном меню, текущей становится
        // «Дом Стрэндж» — без загрузки (раньше сразу открывалась её игра с музыкой, 23.11.2026).
        await restartDemo();
        nextId.current = 1;
        setMessages([]);
        setRolls([]);
        setActiveId(STRANGE_PLAYER);
        switchCampaign(STRANGE_ID, "stay");
        await refresh();
      }
    } catch (e) {
      setAutosaveCampaign(campaignId);
      addMessage("system", errorText(e));
    }
  }

  /** Мастер создания для уровня в своём классе: лист героя из сохранения своей кампании. */
  async function openLevelUpWizard(id: string) {
    try {
      const spec = await heroSpec(id);
      if (!spec) throw new Error("Лист героя не найден в кампании.");
      setLevelUpSpec(spec);
    } catch (e) {
      addMessage("system", errorText(e));
    }
  }

  /** Повышение уровня: движок проверяет лист нового уровня, мастер описывает, как герой вырос. */
  async function confirmLevelUp(_draft: Draft, spec: HeroSpec) {
    const line = await levelUp(spec);
    setLevelUpSpec(null);
    await announceLevelUp(line);
  }

  /** Новый уровень принят движком: обновить экран и дать мастеру описать рост героя. */
  async function announceLevelUp(line: string) {
    setLevelUpId(null);
    await refresh();
    addMessage("system", `Повышение уровня — ${line}.`);
    if (masterReady && masterKnown) {
      const message: ChatMessage = {
        id: nextId.current++,
        author: "player",
        text: `[Повышение уровня] ${line}. Коротко опиши, как герой ощущает новую силу, и продолжай сцену.`,
        time: now(),
        hidden: true,
      };
      setMessages((prev) => [...prev, message]);
      request(message);
    }
  }

  /** Новый член отряда: движок проверяет правила и лист, мастер описывает появление спутника. */
  async function confirmCompanion(_draft: Draft, spec: HeroSpec) {
    const id = await addMember(spec, companionMode?.request?.id ?? null);
    setCompanionMode(null);
    await refresh();
    addMessage("system", `${spec.name} вступает в отряд.`);
    setActiveId(id);
    if (masterReady && masterKnown) {
      const message: ChatMessage = {
        id: nextId.current++,
        author: "player",
        text: `[Новый член отряда] В отряд вступил(а) ${spec.name}. Опиши появление спутника в новой сцене, опираясь на предыдущую.`,
        time: now(),
        hidden: true,
      };
      setMessages((prev) => [...prev, message]);
      request(message);
    }
  }

  /** «Эльф · Волшебник 3» по описанию героя (подходит и для импортированного листа). */
  function specSummary(spec: HeroSpec): string {
    const cls = spec.classes.map((c) => `${c.name} ${c.level}`).join(" / ");
    return [spec.species, cls].filter(Boolean).join(" · ");
  }

  async function startNewCampaign(draft: Draft, spec: HeroSpec) {
    const errors = await validateHero(spec);
    if (errors.length > 0) throw new Error(`Движок не принял лист: ${errors.join("; ")}`);
    const tier = TIERS.find((t) => t.id === draft.tier);
    const day = tier?.days ? tier.days[0] + Math.floor(Math.random() * (tier.days[1] - tier.days[0] + 1)) : CURRENT_DAY;
    // Место начала: выбор по предыстории (шаг «Личность») или случайное из подходящих —
    // с 0.11.3 из двух лучших под мировоззрение (где есть свой вербовщик).
    const byBackground = placesByAlignment(startPlaces(draft.backgroundId), spec.alignment, day);
    const chosenId = draft.picks["start.place"]?.[0];
    const start =
      byBackground.find((p) => p.id === chosenId) ??
      (byBackground.length ? byBackground[Math.floor(Math.random() * Math.min(2, byBackground.length))] : null);
    const places = worldLocations();
    const location = start?.location ?? places[Math.floor(Math.random() * places.length)]?.title ?? "Тракт";
    const spot = start ? `${start.spot}, ${location}` : location;
    const id = newCampaignId();
    const title = `Путь героя ${spec.name}`;
    const gold = equipment(draft).gold;
    const summary = specSummary(spec);
    // Начало кампании: спокойное (погружение, решение владельца 08.12.2026) или сразу в дело.
    const calm = gamePrefs().calmOpening;
    // Кто выходит на героя с делом — по мировоззрению (0.11.3).
    const recruiter = pickRecruiter(spec.alignment, location, day);
    applyCampaign(id);
    await startCampaign(
      { id, title, heroes: [spec] },
      {
        day,
        time: "утро",
        location,
        situation:
          `Начало новой кампании. ${spec.name} (${summary}, предыстория «${spec.background}», мировоззрение «${spec.alignment || "не указано"}») — ${spot}. ` +
          `Тон начальных целей по мировоззрению: ${alignmentTone(spec.alignment)}. ` +
          recruiterLine(recruiter, calm) +
          (calm ? CALM_OPENING : HOT_OPENING),
        mood: "calm",
      },
      gold,
    ).catch((e: unknown) => {
      applyCampaign(campaignId);
      throw e;
    });
    const info: CampaignInfo = {
      id,
      title,
      createdAt: new Date().toISOString(),
      startDay: day,
      hero: { name: spec.name, summary, portrait: spec.portrait },
    };
    await setOpeningTurns(calm ? OPENING_TURNS : 0).catch(() => undefined);
    await addCampaign(info).catch(() => undefined);
    setCampaigns((prev) => [info, ...prev.filter((c) => c.id !== id)]);
    setCurrentCampaignId(id);
    setCampaignId(id);
    await setKbCards(kbIndex()).catch(() => undefined);
    nextId.current = 1;
    setMessages([
      {
        id: nextId.current++,
        author: "system",
        text: `Новая кампания: ${title}. День ${day}, ${location}. ${aiAvailable ? WELCOME_APP : ""}`.trim(),
        time: now(),
      },
    ]);
    setRolls([]);
    setActiveId(HERO_PLAYER);
    setCreating(false);
    setOpenWindow(null);
    setHome(false);
    setPlayed(true);
    setFailed(null);
    await refresh();
    setOpening(true);
    autosave();
  }

  function speak(m: ChatMessage) {
    void ttsPlayer.play(m.id, `Мастер · ${m.time}`, m.text, tts);
  }

  /** Продолжить игру из автосохранения. */
  function continueFrom(text: string) {
    let save: ParsedSave;
    try {
      save = parseSave(text);
    } catch (e) {
      addMessage("system", e instanceof Error ? e.message : String(e));
      setOpenWindow(null);
      return;
    }
    import("./lib/engine")
      .then(({ loadState }) => loadState(save.engine))
      .then((report) => loaded(save, report))
      .catch((e: unknown) => {
        addMessage("system", `Автосохранение не загрузилось: ${errorText(e)}`);
        setOpenWindow(null);
      });
  }

  const shown = (id: Tab) => (tab === id ? "flex" : "hidden");

  return (
    <div className="flex h-dvh flex-col">
      <header className="flex items-center justify-between gap-2 border-b border-edge px-3 py-2">
        <div className="flex items-center gap-3">
          <MainMenu onAction={menu} kbFresh={kbFresh} />
          <h1 className="font-serif text-lg text-parchment">{APP_NAME}</h1>
        </div>
        <span className="text-right text-xs text-muted">
          {sinceAutosave !== null && (
            <span className="mr-2" title="Автосохранение после каждого хода мастера (5 последних)">
              💾 {sinceAutosave === 0 ? "сохранено" : `${sinceAutosave} ход. назад`}
            </span>
          )}
          v{__APP_VERSION__}
          {isWebBuild ? " · веб" : ""}
        </span>
      </header>
      <MiniPlayer onError={ttsError} />

      {!engineAvailable && (
        <p role="alert" className="border-b border-gold/40 bg-gold/10 px-4 py-2 text-sm">
          Движок работает внутри приложения: запустите <code className="font-mono">npm run tauri dev</code> или
          веб-сборку <code className="font-mono">npm run build:web</code>.
        </p>
      )}

      <main className="grid min-h-0 flex-1 grid-cols-1 gap-3 p-3 lg:grid-cols-[20rem_minmax(0,1fr)_24rem]">
        <div className={`${shown("party")} min-h-0 flex-col lg:flex`}>
          <PartyPanel
            party={party}
            activeId={activeId}
            onSelect={setActiveId}
            onOpenTreasury={() => setOpenWindow("treasury")}
            recruit={recruit}
            recruits={recruits}
            onAddMember={(req) => recruit && setCompanionMode({ maxLevel: recruit.max_level, request: req })}
            onDismissRecruit={(id) => void dismissRecruit(id).then(() => refresh())}
            xp={xp}
            onLevelUp={(id) => setLevelUpId(id)}
            onSceneNow={(text) => void setSceneNow(text).then(setParty).catch(() => undefined)}
          />
        </div>

        <div className={`${shown("dialog")} min-h-0 flex-col lg:flex`}>
          <GoalsStrip
            stamp={party}
            today={party?.scene.day}
            onOpen={(id) => {
              setKbCharacter(null);
              setKbCard(id);
              setOpenWindow("knowledge");
            }}
          />
          <ChatPanel
            masterReady={masterReady}
            onBuy={engineAvailable && !busy ? buy : undefined}
            buyFrom={buyFrom}
            messages={messages}
            draft={draft}
            thinking={thinking}
            updating={updating}
            onUpdateRetry={() => updateActions.current?.retry()}
            onUpdateSkip={() => updateActions.current?.skip()}
            masterMode={masterMode}
            model={masterMode === "claude" ? tier : (ai?.model ?? null)}
            modelOptions={masterMode === "claude" ? CLAUDE_TIERS : models}
            onDraftChange={setDraft}
            onCaret={(start, end) => {
              caret.current = { start, end };
            }}
            onSend={send}
            heroFallen={(() => {
              // Меньше минуты после гибели — окно «Возрождения», игра идёт (решение владельца
              // 11.12.2026).
              const hero = party?.members.find((m) => m.kind === "player" && m.dead && !m.revivable);
              if (!hero) return null;
              return {
                name: hero.name,
                epilogueAsked: messages.some((m) => m.author === "player" && m.text === EPILOGUE_REQUEST),
                onEpilogue: () => send(EPILOGUE_REQUEST),
              };
            })()}
            onStop={stop}
            onModelChange={changeModel}
            onOpenModels={() => {
              setSettingsTab("ai");
              setOpenWindow("settings");
            }}
            onOpenDice={() => {
              hideKeyboard();
              setDiceOpen(true);
            }}
            undo={undo}
            onUndo={undoMaster}
            onRetryTurn={() => retryTurn()}
            onSpeak={speak}
            onSpeakLive={(text) => void ttsPlayer.playLive(LIVE_ID, "Мастер пишет…", text, tts)}
            floating={tts.floating ?? "last"}
            failedId={failed?.playerId ?? null}
            onRetry={retry}
            onOpenLog={() => setOpenWindow("log")}
            proposals={proposals}
            onResolveProposal={(id, accept) => {
              resolveProposal(id, accept)
                .then(() => {
                  addMessage("engine", accept ? "Правка листа принята" : "Правка листа отклонена");
                  return refresh();
                })
                .catch((e: unknown) => addMessage("system", errorText(e)));
            }}
          />
        </div>

        <div className={`${shown("character")} min-h-0 flex-col lg:flex`}>
          <CharacterSheetPanel
            sheet={sheet}
            book={book}
            details={details}
            inventory={inv}
            onOpenFullSheet={openFullSheet}
            onOpenTreasury={() => setOpenWindow("treasury")}
            onSpellsChanged={() => {
              refresh().catch((e: unknown) => addMessage("system", errorText(e)));
            }}
            onEngineNote={(text) => addMessage("engine", text)}
          />
        </div>
      </main>

      <nav className="grid grid-cols-[1fr_1fr_1fr_auto] border-t border-edge bg-panel lg:hidden" aria-label="Окна">
        {TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            onClick={() => {
              hideKeyboard();
              setTab(t.id);
            }}
            aria-current={tab === t.id ? "page" : undefined}
            className={`py-3 text-sm ${tab === t.id ? "text-gold" : "text-muted"}`}
          >
            {t.label}
          </button>
        ))}
        <button
          type="button"
          onClick={() => {
            hideKeyboard();
            setDiceOpen(true);
          }}
          className="relative border-l border-edge px-4 text-lg text-gold"
          aria-label={rollQueueItems.length > 0 ? "Открыть кубы — мастер просит бросок" : "Открыть кубы"}
        >
          🎲
          {rollQueueItems.length > 0 && (
            <span className="absolute right-2 top-2 h-2.5 w-2.5 rounded-full bg-gold" title="Мастер просит бросок" />
          )}
        </button>
      </nav>

      <DiceDrawer
        open={diceOpen}
        onClose={() => setDiceOpen(false)}
        enabled={engineAvailable}
        lucky={lucky}
        rolls={rolls}
        onRoll={addRoll}
        onLuckyChange={updateLucky}
        onClearLog={() => setRolls([])}
        onSendToChat={sendToChat}
        queue={rollQueueItems}
        onQueueDone={() => setRollQueueItems([])}
      />

      {openWindow === "knowledge" && (
        <KnowledgeBase
          key={kbCharacter ?? kbCard ?? "kb"}
          initialCharacterId={kbCharacter}
          initialCardId={kbCard}
          onClose={() => {
            setKbCard(null);
            setOpenWindow(null);
          }}
          onOpenTreasury={() => setOpenWindow("treasury")}
          onChanged={() => {
            refresh().catch(() => undefined);
          }}
        />
      )}
      {openWindow === "load" && (
        <LoadWindow onClose={() => setOpenWindow(null)} onSaveFirst={() => setOpenWindow("save")} onLoaded={(save, report) => loaded(save, report, true)} />
      )}
      {openWindow === "save" && (
        <SaveWindow
          onClose={() => setOpenWindow(null)}
          messages={messages}
          rolls={rolls}
          onSaved={() => void listAutosaves().then(setAutosaves)}
        />
      )}
      {openWindow === "treasury" && (
        <TreasuryWindow
          onClose={() => setOpenWindow(null)}
          onChanged={() => {
            refresh().catch(() => undefined);
          }}
        />
      )}
      {openWindow === "settings" && (
        <SettingsWindow
          initialTab={settingsTab}
          onClose={() => setOpenWindow(null)}
          tts={tts}
          onTtsChange={setTts}
          music={music}
          onMusicChange={setMusic}
          ai={{
            masterMode,
            tier,
            onTierChange: changeModel,
            models,
            onModelsLoaded: setModels,
            onSettingsChange: setAi,
          }}
        />
      )}
      {openWindow === "continue" && (
        <ContinueWindow
          autosaves={autosaves}
          onContinue={continueFrom}
          canStartNew={!played}
          onClose={() => setOpenWindow(null)}
          onNewGame={() => {
            restartDemo()
              .then(async () => {
                nextId.current = 1;
                setMessages(aiAvailable ? [{ id: nextId.current++, author: "system", text: WELCOME_APP, time: now() }] : []);
                setRolls([]);
                setActiveId(STRANGE_PLAYER);
                setOpenWindow(null);
                setHome(false);
                setPlayed(true);
                await refresh();
                setOpening(true);
              })
              .catch((e: unknown) => addMessage("system", errorText(e)));
          }}
        />
      )}
      {creating && <CreationWizard onClose={() => setCreating(false)} onConfirm={startNewCampaign} />}
      {levelUpId && (
        <LevelUpWindow
          id={levelUpId}
          wizard={xp?.members.find((m) => m.id === levelUpId)?.wizard ?? false}
          onClose={() => setLevelUpId(null)}
          onOpenWizard={() => {
            const id = levelUpId;
            setLevelUpId(null);
            void openLevelUpWizard(id);
          }}
          onDone={(line) => void announceLevelUp(line)}
        />
      )}
      {levelUpSpec && (
        <CreationWizard onClose={() => setLevelUpSpec(null)} onConfirm={confirmLevelUp} levelUp={levelUpSpec} />
      )}
      {companionMode && (
        <CreationWizard onClose={() => setCompanionMode(null)} onConfirm={confirmCompanion} companion={companionMode} />
      )}
      {openWindow === "reference" && <ReferenceWindow onClose={() => setOpenWindow(null)} />}
      {openWindow === "log" && <LogWindow onClose={() => setOpenWindow(null)} />}
      {openWindow === "help" && <HelpWindow onClose={() => setOpenWindow(null)} />}
      {home && (
        <HomeScreen
          last={autosaves[0] ?? null}
          inGame={played}
          canExit={canExitApp()}
          onAction={homeAction}
          campaignTitle={campaignId === STRANGE_ID ? "Кампания «Дом Стрэндж»" : (campaigns.find((c) => c.id === campaignId)?.title ?? "Своя кампания")}
          campaigns={campaigns}
          currentCampaign={campaignId}
          onOpenCampaign={(id) => switchCampaign(id)}
          onDeleteCampaign={(id) => void deleteCampaign(id)}
          masterReady={masterReady}
          onConnectMaster={() => {
            setSettingsTab("ai");
            setOpenWindow("settings");
          }}
        />
      )}
    </div>
  );
}
