// Фоновая музыка: треки из public/music (скачивает scripts/fetch-music.mjs), выбор по
// настроению сцены, плавная смена треков, приглушение на время озвучки мастера.
// Веб-версия внутри Claude музыку не получает (нет файлов) — плеер просто молчит.

import { ttsPlayer } from "./tts";
import { isNight } from "./dayParts.ts";
import { gamePrefs } from "./gamePrefs.ts";

export type MusicMood = "menu" | "calm" | "travel_day" | "travel_night" | "battle";

export interface MusicTrack {
  id: string;
  mood: MusicMood;
  title: string;
  author: string;
  page: string;
  license: string;
  file: string;
  /** С какой секунды играть трек (пропуск вступления). */
  start?: number;
  /** Множитель громкости трека относительно остальных. */
  gain?: number;
}

export interface MusicSettings {
  enabled: boolean;
  /** Громкость 0…1. */
  volume: number;
}

export const DEFAULT_MUSIC: MusicSettings = { enabled: true, volume: 0.35 };

const SETTINGS_KEY = "dnd.music";
const BASE = "music/";
const FADE_MS = 2000;
/** Во сколько раз тише музыка, пока мастер читает ответ голосом. */
const DUCK = 0.3;

export function loadMusicSettings(): MusicSettings {
  try {
    const raw = window.localStorage.getItem(SETTINGS_KEY);
    if (!raw) return DEFAULT_MUSIC;
    const parsed = JSON.parse(raw) as Partial<MusicSettings>;
    const volume = typeof parsed.volume === "number" ? Math.min(1, Math.max(0, parsed.volume)) : DEFAULT_MUSIC.volume;
    return { enabled: parsed.enabled !== false, volume };
  } catch {
    return DEFAULT_MUSIC;
  }
}

export function saveMusicSettings(settings: MusicSettings) {
  try {
    window.localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
  } catch {
    // Не критично: настройка просто не запомнится.
  }
}


/** Настроение музыки по настроению сцены и времени суток. */
export function moodForScene(mood: "calm" | "travel" | "battle", time: string | null): MusicMood {
  if (mood === "battle") return "battle";
  if (mood === "travel") return isNight(time) ? "travel_night" : "travel_day";
  return "calm";
}

type Listener = (state: MusicState) => void;

export interface MusicState {
  available: boolean;
  track: MusicTrack | null;
  mood: MusicMood | null;
}

class MusicPlayer {
  private tracks: Promise<MusicTrack[]> | null = null;
  private settings: MusicSettings = DEFAULT_MUSIC;
  private mood: MusicMood | null = null;
  private current: { el: HTMLAudioElement; track: MusicTrack } | null = null;
  private ducked = false;
  private unlocked = false;
  private listeners = new Set<Listener>();
  private state: MusicState = { available: false, track: null, mood: null };
  private fades = new Map<HTMLAudioElement, number>();
  /** Все запущенные треки: «опоздавший» не должен играть мимо плеера (две музыки сразу, 23.11.2026). */
  private live = new Set<HTMLAudioElement>();
  /**
   * Звук через Web Audio: усиление трека может быть больше 1 (тихие треки поднимаются до общей
   * громкости), пики срезает ограничитель. Нет Web Audio — громкость элемента, не выше 1.
   */
  private audio: { ctx: AudioContext; out: AudioNode } | null = null;
  private gains = new Map<HTMLAudioElement, GainNode>();
  private hidden = false;

  constructor() {
    if (typeof window === "undefined") return;
    // Браузер разрешает звук только после действия пользователя.
    const unlock = () => {
      if (this.unlocked) return;
      this.unlocked = true;
      window.removeEventListener("pointerdown", unlock);
      window.removeEventListener("keydown", unlock);
      this.audio = createGraph();
      void this.apply();
    };
    window.addEventListener("pointerdown", unlock);
    window.addEventListener("keydown", unlock);
    // Приложение свёрнуто или экран погашен — музыка на паузе (настройка игры может оставить её
    // играть). При возврате: настроение сцены сменилось, пока приложение было в фоне (бой кончился,
    // 30.11.2026), — играет трек нового настроения, иначе прежний продолжается.
    document.addEventListener("visibilitychange", () => {
      const hidden = document.visibilityState === "hidden";
      const el = this.current?.el;
      if (hidden) {
        if (gamePrefs().musicInBackground) return;
        this.hidden = true;
        el?.pause();
        void this.audio?.ctx.suspend().catch(() => undefined);
        return;
      }
      const wasHidden = this.hidden;
      this.hidden = false;
      void this.audio?.ctx.resume().catch(() => undefined);
      if (this.current && this.mood && this.current.track.mood !== this.mood) void this.apply();
      else if (el && wasHidden) void el.play().catch(() => undefined);
      else if (!el) void this.apply();
    });
    ttsPlayer.subscribe((s) => {
      const ducked = s.status === "playing" || s.status === "loading";
      if (ducked !== this.ducked) {
        this.ducked = ducked;
        if (this.current) this.fadeTo(this.current.el, this.target(), 600);
      }
    });
  }

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    fn(this.state);
    return () => this.listeners.delete(fn);
  }

  private emit(patch: Partial<MusicState>) {
    this.state = { ...this.state, ...patch };
    for (const fn of this.listeners) fn(this.state);
  }

  /** Список треков из манифеста (пустой, если музыки в сборке нет). */
  list(): Promise<MusicTrack[]> {
    if (!this.tracks) {
      this.tracks = fetch(`${BASE}manifest.json`)
        .then((r) => (r.ok ? (r.json() as Promise<{ tracks: MusicTrack[] }>) : { tracks: [] }))
        .then((m) => m.tracks)
        .catch(() => []);
      void this.tracks.then((t) => this.emit({ available: t.length > 0 }));
    }
    return this.tracks;
  }

  configure(settings: MusicSettings) {
    this.settings = settings;
    if (!settings.enabled) {
      this.stopCurrent();
      return;
    }
    if (this.current) this.fadeTo(this.current.el, this.target(), 300);
    else void this.apply();
  }

  setMood(mood: MusicMood) {
    if (mood === this.mood) return;
    this.mood = mood;
    this.emit({ mood });
    void this.apply();
  }

  private target(): number {
    const gain = this.current?.track.gain ?? 1;
    const level = this.settings.volume * gain * (this.ducked ? DUCK : 1);
    return this.audio ? level : Math.min(1, level);
  }

  private async apply() {
    if (!this.unlocked || this.hidden || !this.settings.enabled || !this.mood) return;
    const tracks = await this.list();
    const pool = tracks.filter((t) => t.mood === this.mood);
    if (pool.length === 0) return;
    // Тот же набор уже играет — не перебиваем трек.
    if (this.current && this.current.track.mood === this.mood) return;
    this.start(this.pick(pool));
  }

  private pick(pool: MusicTrack[]): MusicTrack {
    const others = pool.filter((t) => t.id !== this.current?.track.id);
    const from = others.length > 0 ? others : pool;
    return from[Math.floor(Math.random() * from.length)] ?? (pool[0] as MusicTrack);
  }

  private start(track: MusicTrack) {
    this.stopCurrent();
    const el = new Audio(`${BASE}${track.file}`);
    el.volume = 0;
    this.live.add(el);
    if (this.audio) {
      try {
        const source = this.audio.ctx.createMediaElementSource(el);
        const gain = this.audio.ctx.createGain();
        gain.gain.value = 0;
        source.connect(gain).connect(this.audio.out);
        this.gains.set(el, gain);
        el.volume = 1;
      } catch {
        // Без Web Audio — громкость самого элемента.
      }
    }
    const start = track.start ?? 0;
    if (start > 0) {
      // Перемотка надёжна только после загрузки длительности.
      el.addEventListener("loadedmetadata", () => {
        if (el.currentTime < start) el.currentTime = start;
      }, { once: true });
    }
    el.preload = "auto";
    // Следующий трек — по настроению сцены сейчас, а не закончившегося трека.
    const pool = async () => (await this.list()).filter((t) => t.mood === (this.mood ?? track.mood));
    // Сбой файла или декодера — через пару секунд следующий трек того же настроения.
    el.addEventListener("error", () => {
      window.setTimeout(() => {
        if (this.current?.el !== el) return;
        void pool().then((p) => p.length > 0 && this.start(this.pick(p.length > 1 ? p.filter((t) => t.id !== track.id) : p)));
      }, 2000);
    });
    el.addEventListener("ended", () => {
      void pool().then((p) => {
        if (this.current?.el !== el) return;
        if (p.length === 0) return;
        if (p.length === 1 && p[0]?.id === track.id) {
          el.currentTime = track.start ?? 0;
          void el.play().catch(() => undefined);
        } else {
          this.start(this.pick(p));
        }
      });
    });
    this.current = { el, track };
    this.emit({ track });
    void el.play().then(
      () => {
        // Пока трек загружался, настроение сменилось: громкость поднимается только у текущего,
        // «опоздавший» останавливается сразу.
        if (this.current?.el === el) this.fadeTo(el, this.target(), FADE_MS);
        else this.release(el);
      },
      () => {
        // Воспроизведение не разрешено или файла нет — молчим без ошибок.
        if (this.current?.el === el) {
          this.current = null;
          this.emit({ track: null });
        }
        this.release(el);
      },
    );
  }

  /** Гасит все прежние треки, а не только текущий. */
  private stopCurrent() {
    if (this.current) {
      this.current = null;
      this.emit({ track: null });
    }
    for (const el of this.live) this.fadeTo(el, 0, FADE_MS, () => this.release(el));
  }

  /** Останавливает трек и освобождает его. */
  private release(el: HTMLAudioElement) {
    const fade = this.fades.get(el);
    if (fade !== undefined) {
      window.clearInterval(fade);
      window.clearTimeout(fade);
      this.fades.delete(el);
    }
    el.pause();
    el.src = "";
    this.gains.get(el)?.disconnect();
    this.gains.delete(el);
    this.live.delete(el);
  }

  private fadeTo(el: HTMLAudioElement, volume: number, ms: number, done?: () => void) {
    const prev = this.fades.get(el);
    if (prev !== undefined) window.clearInterval(prev);
    const node = this.gains.get(el);
    if (node && this.audio) {
      const now = this.audio.ctx.currentTime;
      node.gain.cancelScheduledValues(now);
      node.gain.setValueAtTime(node.gain.value, now);
      node.gain.linearRampToValueAtTime(Math.max(0, volume), now + ms / 1000);
      const id = window.setTimeout(() => {
        this.fades.delete(el);
        done?.();
      }, ms);
      this.fades.set(el, id);
      return;
    }
    const from = el.volume;
    const steps = Math.max(1, Math.round(ms / 50));
    let i = 0;
    const id = window.setInterval(() => {
      i++;
      el.volume = Math.min(1, Math.max(0, from + ((volume - from) * i) / steps));
      if (i >= steps) {
        window.clearInterval(id);
        this.fades.delete(el);
        done?.();
      }
    }, 50);
    this.fades.set(el, id);
  }
}

/** Web Audio: общий выход с ограничителем пиков (после выравнивающего усиления). */
/** Телефон: WebView Android потрескивает на графе Web Audio с ограничителем (тест 29.11.2026). */
function isMobile(): boolean {
  return typeof navigator !== "undefined" && /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);
}

function createGraph(): { ctx: AudioContext; out: AudioNode } | null {
  // На телефоне музыка играет самим элементом: громкость треков уже выровнена в файлах.
  if (isMobile()) return null;
  try {
    const Ctx = window.AudioContext;
    if (!Ctx) return null;
    // «playback» — крупный буфер: без недогрузок и щелчков, задержка музыке не важна.
    const ctx = new Ctx({ latencyHint: "playback" });
    const limiter = ctx.createDynamicsCompressor();
    limiter.threshold.value = -3;
    limiter.knee.value = 0;
    limiter.ratio.value = 20;
    limiter.attack.value = 0.003;
    limiter.release.value = 0.25;
    limiter.connect(ctx.destination);
    return { ctx, out: limiter };
  } catch {
    return null;
  }
}

export const musicPlayer = new MusicPlayer();
