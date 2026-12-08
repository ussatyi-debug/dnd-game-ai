// Карточки базы, созданные по ходу игры: форма создания и правки.

import { useState } from "react";
import { KB_BY_ID, KB_ENTRIES, KB_LAYERS, STATUS_LABEL, type KbEntry, type KbLayer, type KbStatus } from "../data/kb/index.ts";
import { createCard, errorText, updateCard, type CustomCard } from "../lib/engine";

const input =
  "w-full rounded-md border border-edge bg-ink px-3 py-1.5 text-sm text-parchment placeholder:text-muted/70 focus:border-gold focus:outline-none";

function isStatus(s: string | null | undefined): s is KbStatus {
  return !!s && s in STATUS_LABEL;
}

/** Группа карточек, созданных по ходу игры, без земли (цели, заметки). */
export const MADE_IN_GAME = "Создано по ходу игры";
/** Люди и места, чью землю не узнать. */
export const OTHER_GROUP = "Прочие";

/** Разделы людей и мест: их карточки раскладываются по землям, как встроенные (06.12.2026). */
const BY_LAND = new Set(["player/known", "world/npc", "world/locations", "world/factions"]);

/** Звания и обращения — не имя: «мастер Бауэр» ищется по «Бауэр». */
const TITLES = new Set(
  "мастер барон баронесса госпожа господин десятник маркшейдер эмир рыцарь сэр леди граф графиня капитан магистр отец брат сестра сержант старик старуха матушка папаша лорд князь княгиня шейх шейха посол адмирал казначей аудитор полковник ротмистр судья прелат архиепископ герцог сенатор вице консул комендант староста"
    .split(" "),
);

function nameWords(text: string): string[] {
  return text
    .toLowerCase()
    .replace(/ё/g, "е")
    .split(/[^a-zа-я0-9-]+/i)
    .filter((w) => w.length >= 3 && !TITLES.has(w));
}

/** Слово имени → земли встроенных карточек людей и мест (строится один раз). */
let landIndex: Map<string, Set<string>> | null = null;
function lands(): Map<string, Set<string>> {
  if (landIndex) return landIndex;
  landIndex = new Map();
  for (const e of KB_ENTRIES) {
    if (!BY_LAND.has(`${e.layer}/${e.section}`) || !e.group) continue;
    for (const w of nameWords(e.title)) {
      const set = landIndex.get(w) ?? new Set<string>();
      set.add(e.group);
      landIndex.set(w, set);
    }
  }
  return landIndex;
}

/** Земли людей (группы встроенных карточек NPC): «Вейденбург», «Нойштадт»… */
let peopleLands: string[] | null = null;
function peopleGroups(): string[] {
  if (peopleLands) return peopleLands;
  const set = new Set<string>();
  for (const e of KB_ENTRIES) if ((e.section === "npc" || e.section === "known") && e.group) set.add(e.group);
  peopleLands = [...set];
  return peopleLands;
}

const stems4 = (t: string) => nameWords(t).filter((w) => w.length >= 4).map((w) => w.slice(0, 4));

/** Земля по месту сцены (0.11.2): встроенная карточка, чьё название или подзаголовок
 *  совпадает с местом хотя бы двумя словами («Нижней Гавани» = «Нижняя Гавань»), — её земля
 *  людей, а если карточка — место (земля мест — край, «Побережье»), — земля людей, названная в
 *  её тексте («…Вейденбурга»). */
function landOfPlace(place: string): string | null {
  const want = stems4(place);
  if (want.length === 0) return null;
  const people = peopleGroups();
  // Земля названа в месте целиком («Вейденбурга»), а не началом слова («Чёрного» ≠ «Черноводье»).
  const words = nameWords(place);
  const exact = people.find((g) => {
    const gw = nameWords(g).filter((w) => w.length >= 4);
    return gw.length > 0 && gw.every((w) => words.some((x) => x.startsWith(w.slice(0, Math.max(4, w.length - 2)))));
  });
  if (exact) return exact;
  let best: { e: (typeof KB_ENTRIES)[number]; score: number } | null = null;
  for (const e of KB_ENTRIES) {
    if (!e.group) continue;
    const own = stems4(`${e.title} ${e.subtitle ?? ""}`);
    const score = want.filter((w) => own.includes(w)).length;
    if (score >= Math.min(2, want.length) && (!best || score > best.score)) best = { e, score };
  }
  if (!best) return null;
  if (people.includes(best.e.group)) return best.e.group;
  const text = stems4(`${best.e.title} ${best.e.subtitle ?? ""} ${best.e.summary}`);
  return people.find((g) => stems4(g).length > 0 && stems4(g).every((w) => text.includes(w))) ?? null;
}

/** Земля карточки: своя (мастер указал), у связанной встроенной карточки, по месту сцены, где
 *  карточку создали (0.11.2), или у встроенной карточки с тем же именем целиком. Догадка по
 *  одному слову имени («стражник») уводила в чужую землю. */
function landOf(c: CustomCard): string {
  const own = c.group?.trim();
  if (own) return own;
  const linked = c.link ? KB_BY_ID.get(c.link) : undefined;
  if (linked?.group && BY_LAND.has(`${linked.layer}/${linked.section}`)) return linked.group;
  const place = c.place?.trim();
  const byPlace = place ? landOfPlace(KB_BY_ID.get(place)?.title ?? place) : null;
  if (byPlace) return byPlace;
  const words = nameWords(c.title);
  if (words.length > 0) {
    const found = words.map((w) => lands().get(w));
    const first = found[0];
    if (first && first.size === 1 && found.every((f) => f && f.size === 1 && [...f][0] === [...first][0])) {
      const group = [...first][0];
      const exact = KB_ENTRIES.some((e) => e.group === group && nameWords(e.title).join(" ") === words.join(" "));
      if (exact && group) return group;
    }
  }
  return OTHER_GROUP;
}

/** Карточка из движка в виде карточки базы. */
export function customEntry(c: CustomCard): KbEntry {
  return {
    id: c.id,
    layer: c.layer as KbLayer,
    section: c.section,
    group: BY_LAND.has(`${c.layer}/${c.section}`) ? landOf(c) : MADE_IN_GAME,
    title: c.title,
    subtitle: c.subtitle || undefined,
    summary: c.summary,
    status: isStatus(c.status) ? c.status : undefined,
    facts: c.facts,
    body: c.text ? [{ paragraphs: c.text.split(/\n\s*\n/).map((p) => p.trim()).filter(Boolean) }] : undefined,
    parent: c.parent ?? undefined,
    goal: c.goal ?? undefined,
    source: `${c.by_player ? "создали вы" : "создал мастер"}, День ${c.day}`,
  };
}

export function CardForm({
  layer,
  section,
  card,
  onDone,
  onCancel,
  parents = [],
}: {
  layer: KbLayer;
  section: string;
  card?: CustomCard;
  onDone: (id: string) => void;
  onCancel: () => void;
  /** Карточки, внутри которых может лежать эта (для мест): id и название. */
  parents?: { id: string; title: string }[];
}) {
  const sections = KB_LAYERS.find((l) => l.id === layer)?.sections ?? [];
  const [sectionId, setSectionId] = useState(card?.section ?? section);
  const [title, setTitle] = useState(card?.title ?? "");
  const [subtitle, setSubtitle] = useState(card?.subtitle ?? "");
  const [summary, setSummary] = useState(card?.summary ?? "");
  const [facts, setFacts] = useState((card?.facts ?? []).map((f) => `${f.label}: ${f.value}`).join("\n"));
  const [status, setStatus] = useState(card?.status ?? "");
  const [text, setText] = useState(card?.text ?? "");
  const [parent, setParent] = useState(card?.parent ?? "");
  const [giver, setGiver] = useState(card?.goal?.giver ?? "");
  const [reward, setReward] = useState(card?.goal?.reward ?? "");
  const [dueDay, setDueDay] = useState(card?.goal?.due_day ? String(card.goal.due_day) : "");
  const [steps, setSteps] = useState((card?.goal?.steps ?? []).map((s) => s.text).join("\n"));
  const isGoal = layer === "player" && sectionId === "goals";
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  function save() {
    setBusy(true);
    setError(null);
    const draft = {
      layer,
      section: sectionId,
      title,
      subtitle,
      summary,
      status,
      text,
      parent,
      goal: isGoal
        ? {
            giver,
            reward,
            due_day: Math.max(0, Math.round(Number(dueDay) || 0)),
            steps: steps.split("\n").map((l) => l.trim()).filter(Boolean),
          }
        : undefined,
      facts: facts
        .split("\n")
        .map((l) => l.trim())
        .filter(Boolean)
        .map((l) => {
          const i = l.indexOf(":");
          return i > 0 ? { label: l.slice(0, i).trim(), value: l.slice(i + 1).trim() } : { label: "Примечание", value: l };
        }),
    };
    const request = card ? updateCard(card.id, draft).then(() => card.id) : createCard(draft);
    request
      .then(onDone)
      .catch((e: unknown) => setError(errorText(e)))
      .finally(() => setBusy(false));
  }

  return (
    <div className="space-y-2 rounded-lg border border-gold/50 p-3 text-sm">
      <select value={sectionId} onChange={(e) => setSectionId(e.target.value)} aria-label="Раздел" className={input}>
        {sections.map((s) => (
          <option key={s.id} value={s.id}>
            {s.title}
          </option>
        ))}
      </select>
      <input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Название" aria-label="Название карточки" className={input} />
      <input value={subtitle} onChange={(e) => setSubtitle(e.target.value)} placeholder="Подзаголовок (роль, место)" aria-label="Подзаголовок" className={input} />
      <textarea value={summary} onChange={(e) => setSummary(e.target.value)} rows={3} placeholder="Кратко" aria-label="Описание" className={input} />
      <textarea
        value={text}
        onChange={(e) => setText(e.target.value)}
        rows={4}
        placeholder="Подробное описание (необязательно)"
        aria-label="Подробное описание"
        className={input}
      />
      {isGoal && (
        <>
          <input value={giver} onChange={(e) => setGiver(e.target.value)} placeholder="Кто поручил" aria-label="Кто поручил" className={input} />
          <input value={reward} onChange={(e) => setReward(e.target.value)} placeholder="Награда" aria-label="Награда" className={input} />
          <input
            value={dueDay}
            onChange={(e) => setDueDay(e.target.value.replace(/\D/g, ""))}
            inputMode="numeric"
            placeholder="Срок: день кампании (необязательно)"
            aria-label="Срок, день кампании"
            className={input}
          />
          <textarea
            value={steps}
            onChange={(e) => setSteps(e.target.value)}
            rows={3}
            placeholder={"Шаги — по одному в строке\nРасспросить в доках"}
            aria-label="Шаги цели"
            className={input}
          />
        </>
      )}
      {parents.length > 0 && (
        <select value={parent} onChange={(e) => setParent(e.target.value)} aria-label="Находится внутри" className={input}>
          <option value="">Не внутри другого места</option>
          {parents
            .filter((p) => p.id !== card?.id)
            .map((p) => (
              <option key={p.id} value={p.id}>
                Внутри: {p.title}
              </option>
            ))}
        </select>
      )}
      <textarea
        value={facts}
        onChange={(e) => setFacts(e.target.value)}
        rows={3}
        placeholder={"Поле: значение\nГде: казематы Шпиля"}
        aria-label="Факты"
        className={`${input} font-mono text-xs`}
      />
      <select value={status} onChange={(e) => setStatus(e.target.value)} aria-label="Статус" className={input}>
        <option value="">Без статуса</option>
        {(Object.keys(STATUS_LABEL) as KbStatus[]).map((s) => (
          <option key={s} value={s}>
            {STATUS_LABEL[s]}
          </option>
        ))}
      </select>
      {error && <p className="text-xs text-fumble">{error}</p>}
      <div className="flex justify-end gap-2">
        <button type="button" onClick={onCancel} className="rounded-md px-3 py-1.5 text-muted hover:text-parchment">
          Отмена
        </button>
        <button
          type="button"
          disabled={busy || !title.trim()}
          onClick={save}
          className="rounded-md bg-gold px-3 py-1.5 text-ink disabled:opacity-40"
        >
          {card ? "Сохранить" : "Создать"}
        </button>
      </div>
    </div>
  );
}
