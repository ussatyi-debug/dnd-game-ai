// Вербовщики начала кампании (запрос владельца 09.12.2026): мировоззрение героя решает, кто
// первым выйдет на него с делом и где ему проще начать. Фракции — из базы мира (карточки fac.*);
// где подходящей фракции нет — обычные люди мира (храм, стража, наёмники). Механики у
// мировоззрения по правилам 2024 года нет: это опора завязки и отыгрыша, игрок волен отказаться.

import type { StartPlace } from "./startPlaces";

/** Ось «порядок»: законопослушный, хаотичный или нейтральный. */
type Order = "lawful" | "chaotic" | "neutral";
/** Ось «мораль»: добрый, злой или нейтральный. */
type Moral = "good" | "evil" | "neutral";

export interface Recruiter {
  /** Карточка фракции в слое «Мир» (мастер может её прочитать); пусто — люди без карточки. */
  card: string;
  title: string;
  order: Order;
  moral: Moral;
  /** Где действует: названия городов карточек мира; пусто — где угодно. */
  places: string[];
  /** До какого дня существует (по хронике мира). */
  until?: number;
  /** С чем выходит на героя — коротко, для мастера. */
  pitch: string;
}

const WEIDENBURG = "Вольный город Вейденбург";
const MIRRA = "Вольный Город Мирра";
const NEUSTADT = "Нойштадт";
const BLACKWATER = "Черноводье";

export const RECRUITERS: Recruiter[] = [
  {
    card: "fac.council_of_five",
    title: "Совет Пяти Вейденбурга",
    order: "lawful",
    moral: "neutral",
    places: [WEIDENBURG],
    pitch: "писарь магистрата ищет надёжного человека для поручения, о котором не болтают",
  },
  {
    card: "",
    title: "Городская стража",
    order: "lawful",
    moral: "good",
    places: [],
    pitch: "сержант стражи просит помочь с делом, на которое у стражи не хватает людей",
  },
  {
    card: "",
    title: "Имперская канцелярия",
    order: "lawful",
    moral: "neutral",
    places: [NEUSTADT],
    pitch: "чиновник предлагает службу с подорожной и жалованьем — доставить, проверить, сопроводить",
  },
  {
    card: "",
    title: "Храм и приход",
    order: "neutral",
    moral: "good",
    places: [],
    pitch: "священник просит найти пропавших прихожан или защитить тех, кого некому защитить",
  },
  {
    card: "",
    title: "Ополчение округи",
    order: "lawful",
    moral: "good",
    places: ["Цитадель Кроу-Рок", "Замок «Стальной Утёс»", "Копи Семи Слёз"],
    pitch: "старшина ополчения собирает людей против угрозы, на которую у лорда нет войска",
  },
  {
    card: "fac.whistlers",
    title: "«Цех Свистунов»",
    order: "chaotic",
    moral: "good",
    places: [WEIDENBURG],
    pitch: "уличные осведомители зовут в свою сеть: глаза и уши против тех, кто обижает слабых",
  },
  {
    card: "fac.goldsmiths_guild",
    title: "Объединённый Цех Златокузнецов",
    order: "lawful",
    moral: "neutral",
    places: [WEIDENBURG],
    pitch: "старшина цеха платит за охрану груза и тихий поиск фальшивого серебра",
  },
  {
    card: "fac.taranto_navigators",
    title: "Коллегия Семи Навигаторов Таранто",
    order: "lawful",
    moral: "neutral",
    places: [MIRRA, WEIDENBURG],
    pitch: "агент навигаторов нанимает на корабль: охрана, доставка, глаза в чужом порту",
  },
  {
    card: "fac.mirra_council",
    title: "Небесный Совет Семи Лож",
    order: "neutral",
    moral: "neutral",
    places: [MIRRA],
    pitch: "посредник одной из лож ищет человека со стороны для дела между кланами",
  },
  {
    card: "",
    title: "Торговый дом",
    order: "neutral",
    moral: "neutral",
    places: [],
    pitch: "приказчик торгового дома нанимает охрану каравана или вернуть пропавший товар",
  },
  {
    card: "",
    title: "Вольная наёмная ватага",
    order: "chaotic",
    moral: "neutral",
    places: [],
    pitch: "атаман вольной ватаги зовёт в долю: риск, добыча, никаких клятв",
  },
  {
    card: "fac.black_anchor",
    title: "«Чёрный Якорь»",
    order: "neutral",
    moral: "evil",
    places: [WEIDENBURG],
    pitch: "десятник предлагает заработать на пирсе и не задавать вопросов о грузе",
  },
  {
    card: "fac.grain_syndicate",
    title: "Зерновой Синдикат Вейденбурга",
    order: "lawful",
    moral: "evil",
    places: [WEIDENBURG],
    until: 46,
    pitch: "скупщики хлеба ищут крепкие руки и ловкий ум — дело выгодное, совесть не спросят",
  },
  {
    card: "fac.grey_wave",
    title: "Синдикат «Серой Волны»",
    order: "chaotic",
    moral: "evil",
    places: [WEIDENBURG],
    until: 17,
    pitch: "контрабандисты капитана Дорна берут в ночную работу у коллекторов",
  },
  {
    card: "fac.helga_privateers",
    title: "Пиратская эскадра Хельги Однорукой",
    order: "chaotic",
    moral: "evil",
    places: [WEIDENBURG, MIRRA],
    until: 43,
    pitch: "вербовщик Хельги зовёт на борт: доля в добыче, а с кем воевать — не твоё дело",
  },
  {
    card: "fac.grey_cloaks",
    title: "Синдикат Литейщиков и «Серые Плащи»",
    order: "lawful",
    moral: "evil",
    places: [BLACKWATER],
    until: 52,
    pitch: "человек коменданта Фолькмара предлагает службу: следить, доносить, наводить порядок железом",
  },
  {
    card: "fac.black_seal",
    title: "«Клика Чёрного Сургуча»",
    order: "neutral",
    moral: "evil",
    places: [NEUSTADT],
    pitch: "мастер подложных бумаг ищет курьера и того, кто умеет держать язык за зубами",
  },
];

/** Оси мировоззрения по названию («Законопослушный добрый», «Нейтральный», «Хаотичный злой»). */
export function alignmentAxes(alignment: string): { order: Order; moral: Moral } {
  const a = alignment.toLowerCase();
  const order: Order = a.includes("законопослуш") ? "lawful" : a.includes("хаотич") ? "chaotic" : "neutral";
  const moral: Moral = a.includes("добр") ? "good" : a.includes("зл") ? "evil" : "neutral";
  return { order, moral };
}

/** Насколько вербовщик подходит мировоззрению: мораль весит больше порядка, противоположность — минус. */
function fit(r: Recruiter, alignment: string): number {
  const { order, moral } = alignmentAxes(alignment);
  const opposite = (x: string, y: string) =>
    (x === "good" && y === "evil") || (x === "evil" && y === "good") || (x === "lawful" && y === "chaotic") || (x === "chaotic" && y === "lawful");
  let score = 0;
  score += r.moral === moral ? 3 : opposite(r.moral, moral) ? -4 : 0;
  score += r.order === order ? 2 : opposite(r.order, order) ? -2 : 0;
  return score;
}

/** Вербовщики, подходящие герою в этом месте и в этот день, лучшие первыми. */
export function recruitersFor(alignment: string, location: string, day: number): Recruiter[] {
  return RECRUITERS.filter((r) => (r.until === undefined || day < r.until) && (r.places.length === 0 || r.places.includes(location)))
    .map((r) => ({ r, score: fit(r, alignment) + (r.places.length ? 1 : 0) }))
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score)
    .map((x) => x.r);
}

/** Вербовщик для начала кампании: случайный из лучших. */
export function pickRecruiter(alignment: string, location: string, day: number): Recruiter | null {
  const list = recruitersFor(alignment, location, day);
  const first = list[0];
  if (!first) return null;
  const score = (r: Recruiter) => fit(r, alignment) + (r.places.length ? 1 : 0);
  const best = list.filter((r) => score(r) >= score(first) - 1);
  return best[Math.floor(Math.random() * best.length)] ?? first;
}

/** Места начала по предыстории, отсортированные под мировоззрение: где есть свой вербовщик — выше. */
export function placesByAlignment(places: StartPlace[], alignment: string, day: number): StartPlace[] {
  if (!alignment) return places;
  const score = (p: StartPlace) => {
    const best = recruitersFor(alignment, p.location, day).find((r) => r.places.length > 0);
    return best ? fit(best, alignment) : 0;
  };
  return [...places].sort((a, b) => score(b) - score(a));
}

/** Строка для мастера: кто выходит на героя и когда. */
export function recruiterLine(r: Recruiter | null, calm: boolean): string {
  if (!r) return "";
  const card = r.card ? ` (карточка ${r.card})` : "";
  const when = calm
    ? "в спокойном начале — когда зацепка подходит ближе (не раньше 5-го хода), как одна из нитей"
    : "он может быть тем, кто зовёт героя в дело";
  return `Вербовщик по мировоззрению: ${r.title}${card} — ${r.pitch}; ${when}. Игрок волен отказаться — тогда мир найдёт другую нить. `;
}
