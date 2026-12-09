// Быстрый старт: готовые герои для новой кампании (решение владельца 11.11.2026).
//
// Набор постоянный: по два героя на каждый класс — один на ступени 1 (3 уровень), второй
// на ступени 2 (5 уровень), с разными мировоззрениями, злые тоже (решение владельца 09.12.2026).
// Лист собирается мастером создания из черновика:
// заданы вид, класс, предыстория, характеристики и предпочтения выбора, остальное
// заполняется первым подходящим вариантом. Лист, как обычно, проверяет движок.

import { BACKGROUNDS } from "../data/rules/backgrounds.ts";
import { CLASSES } from "../data/rules/classes/index.ts";
import { SPECIES } from "../data/rules/species.ts";
import {
  choiceSlots,
  featOptions,
  featSlots,
  newDraft,
  slotFeat,
  spellChoices,
  type Draft,
  type Gender,
} from "./creation.ts";

type AbilityId = "strength" | "dexterity" | "constitution" | "intelligence" | "wisdom" | "charisma";

export interface QuickHero {
  id: string;
  tier: 1 | 2;
  level: number;
  name: string;
  gender: Gender;
  speciesId: string;
  classId: string;
  subclassId: string;
  backgroundId: string;
  alignment: string;
  appearance: string;
  /** Одна строка для карточки выбора. */
  pitch: string;
  /** Стандартный набор 27 очков. */
  base: Record<AbilityId, number>;
  /** Происхождение вида (эльф, тифлинг, гном), если есть выбор. */
  lineage?: string;
  /** Предпочтения в выборах (навыки, стиль боя, заклинания) — по названию варианта. */
  prefer: string[];
}

const FIGHTER = { strength: 15, constitution: 14, dexterity: 13, wisdom: 12, charisma: 10, intelligence: 8 };
const ROGUE = { dexterity: 15, constitution: 14, wisdom: 13, intelligence: 12, charisma: 10, strength: 8 };
const CLERIC = { wisdom: 15, constitution: 14, strength: 13, charisma: 12, dexterity: 10, intelligence: 8 };
const WIZARD = { intelligence: 15, constitution: 14, dexterity: 13, wisdom: 12, charisma: 10, strength: 8 };

const BARBARIAN = { strength: 15, constitution: 14, dexterity: 13, wisdom: 12, charisma: 10, intelligence: 8 };
const BARD = { charisma: 15, dexterity: 14, constitution: 13, wisdom: 12, intelligence: 10, strength: 8 };
const DRUID = { wisdom: 15, constitution: 14, dexterity: 13, intelligence: 12, charisma: 10, strength: 8 };
const MONK = { dexterity: 15, wisdom: 14, constitution: 13, strength: 12, intelligence: 10, charisma: 8 };
const PALADIN = { strength: 15, charisma: 14, constitution: 13, wisdom: 12, dexterity: 10, intelligence: 8 };
const RANGER = { dexterity: 15, wisdom: 14, constitution: 13, strength: 12, intelligence: 10, charisma: 8 };
const CHARISMA_CASTER = { charisma: 15, constitution: 14, dexterity: 13, wisdom: 12, intelligence: 10, strength: 8 };

/** Характеристика заклинаний для выборов вида и таланта «Посвящённый в магию». */
const CAST_ABILITY: Record<string, AbilityId> = {
  barbarian: "wisdom",
  bard: "charisma",
  cleric: "wisdom",
  druid: "wisdom",
  monk: "wisdom",
  paladin: "charisma",
  ranger: "wisdom",
  sorcerer: "charisma",
  warlock: "charisma",
};
/** Вторая характеристика класса для +1 предыстории — раньше общего порядка. */
const SECOND_ABILITY: Record<string, AbilityId> = { monk: "wisdom", paladin: "charisma", ranger: "wisdom" };

const FIGHTER_PREFS = ["Оборона", "Внимательность", "Выживание", "Двуручный меч", "Длинный меч", "Копьё", "Алебарда"];
const ROGUE_PREFS = [
  "Скрытность",
  "Ловкость рук",
  "Внимательность",
  "Акробатика",
  "Обман",
  "Анализ",
  "Короткий меч",
  "Кинжал",
  "Воровской жаргон",
];
const CLERIC_PREFS = [
  "Священное пламя",
  "Указание",
  "Свет",
  "Лечение ран",
  "Благословение",
  "Щит веры",
  "Направленный снаряд",
  "Духовное оружие",
  "Малое восстановление",
  "Духовные стражи",
  "Возрождение",
  "Медицина",
  "Проницательность",
];
const WIZARD_PREFS = [
  "Огненный снаряд",
  "Волшебная рука",
  "Свет",
  "Волшебная стрела",
  "Щит",
  "Доспехи мага",
  "Усыпление",
  "Обнаружение магии",
  "Громовая волна",
  "Туманный шаг",
  "Палящий луч",
  "Паутина",
  "Огненный шар",
  "Контрзаклинание",
  "Магия",
  "Анализ",
];

const BARBARIAN_PREFS = ["Атлетика", "Запугивание", "Внимательность", "Выживание", "Секира", "Двуручный топор", "Ручной топор", "Двуручный меч"];
const BARD_PREFS = [
  "Злая насмешка",
  "Малая иллюзия",
  "Сообщение",
  "Лечащее слово",
  "Диссонирующие шёпоты",
  "Очарование личности",
  "Усыпление",
  "Героизм",
  "Огонь фей",
  "Удержание личности",
  "Внушение",
  "Невидимость",
  "Дребезги",
  "Гипнотический узор",
  "Убеждение",
  "Выступление",
  "Обман",
  "Проницательность",
  "Скрытность",
  "Магия",
  "История",
  "Анализ",
  "Лютня",
  "Рапира",
];
const DRUID_PREFS = [
  "Дубинка",
  "Указание",
  "Сотворение пламени",
  "Лечащее слово",
  "Лечение ран",
  "Опутывание",
  "Огонь фей",
  "Чудо-ягоды",
  "Лунный луч",
  "Пылающий шар",
  "Дубовая кора",
  "Призыв животных",
  "Призыв молнии",
  "Природа",
  "Выживание",
  "Медицина",
  "Уход за животными",
];
const MONK_PREFS = ["Акробатика", "Скрытность", "Внимательность", "Проницательность", "История", "Религия", "Атлетика", "Короткий меч", "Копьё"];
const PALADIN_PREFS = [
  "Оборона",
  "Благословение",
  "Божественная кара",
  "Щит веры",
  "Лечение ран",
  "Героизм",
  "Вызов на дуэль",
  "Сияющий удар",
  "Поиск скакуна",
  "Магическое оружие",
  "Атлетика",
  "Убеждение",
  "Запугивание",
  "Проницательность",
  "Религия",
  "Медицина",
  "История",
  "Длинный меч",
  "Боевой молот",
];
const RANGER_PREFS = [
  "Стрельба",
  "Метка охотника",
  "Лечение ран",
  "Опутывание",
  "Град шипов",
  "Кордон стрел",
  "Бесследное передвижение",
  "Указание",
  "Сотворение пламени",
  "Внимательность",
  "Скрытность",
  "Выживание",
  "Природа",
  "Длинный лук",
  "Короткий меч",
];
const SORCERER_PREFS = [
  "Огненный снаряд",
  "Луч холода",
  "Волшебная рука",
  "Расщепление разума",
  "Свет",
  "Волшебная стрела",
  "Щит",
  "Огненные ладони",
  "Хроматический шар",
  "Палящий луч",
  "Туманный шаг",
  "Психический шип",
  "Огненный шар",
  "Молния",
  "Ускорение",
  "Ускоренное заклинание",
  "Неуловимое заклинание",
  "Магия",
  "Запугивание",
  "Обман",
];
const WARLOCK_PREFS = [
  "Мистический заряд",
  "Малая иллюзия",
  "Волшебная рука",
  "Мучительный взрыв",
  "Отталкивающий взрыв",
  "Дьявольское зрение",
  "Маска многих лиц",
  "Туманные видения",
  "Ведьмин снаряд",
  "Порча",
  "Адское возмездие",
  "Очарование личности",
  "Туманный шаг",
  "Удержание личности",
  "Тьма",
  "Голод Хадара",
  "Ужас",
  "Обман",
  "Запугивание",
  "Убеждение",
  "Магия",
];

export const QUICK_HEROES: QuickHero[] = [
  {
    id: "q1-fighter",
    tier: 1,
    level: 3,
    name: "Хельмут Варг",
    gender: "m",
    speciesId: "human",
    classId: "fighter",
    subclassId: "champion",
    backgroundId: "soldier",
    alignment: "Законопослушный нейтральный",
    appearance: "Широкоплечий, с короткой седеющей бородой и старым шрамом через бровь; кольчуга чинена не раз.",
    pitch: "Ветеран пограничных гарнизонов: щит, меч и привычка держать строй.",
    base: FIGHTER,
    prefer: FIGHTER_PREFS,
  },
  {
    id: "q1-rogue",
    tier: 1,
    level: 3,
    name: "Лисса Тёрн",
    gender: "f",
    speciesId: "halfling",
    classId: "rogue",
    subclassId: "thief",
    backgroundId: "criminal",
    alignment: "Хаотичный нейтральный",
    appearance: "Маленькая и юркая, рыжие волосы стянуты в хвост, на поясе — связка отмычек и два ножа.",
    pitch: "Воровка из речных доков: замки, крыши и чужие кошельки.",
    base: ROGUE,
    prefer: ROGUE_PREFS,
  },
  {
    id: "q1-cleric",
    tier: 1,
    level: 3,
    name: "Брам Камнелоб",
    gender: "m",
    speciesId: "dwarf",
    classId: "cleric",
    subclassId: "life",
    backgroundId: "acolyte",
    alignment: "Законопослушный добрый",
    appearance: "Коренастый, с заплетённой в две косы бородой; на груди — потёртый священный символ.",
    pitch: "Храмовый лекарь: лечит, благословляет и не боится взяться за молот.",
    base: CLERIC,
    prefer: CLERIC_PREFS,
  },
  {
    id: "q1-wizard",
    tier: 1,
    level: 3,
    name: "Эйлин Морвен",
    gender: "f",
    speciesId: "elf",
    lineage: "high",
    classId: "wizard",
    subclassId: "evoker",
    backgroundId: "sage",
    alignment: "Нейтральный добрый",
    appearance: "Высокая, с тёмными волосами и чернильными пятнами на пальцах; книга заклинаний всегда под рукой.",
    pitch: "Учёная-заклинательница: огонь, щиты и знание, где искать ответы.",
    base: WIZARD,
    prefer: WIZARD_PREFS,
  },
  {
    id: "q1-barbarian",
    tier: 1,
    level: 3,
    name: "Ингрид Скалолом",
    gender: "f",
    speciesId: "goliath",
    lineage: "stone",
    classId: "barbarian",
    subclassId: "berserker",
    backgroundId: "soldier",
    alignment: "Хаотичный добрый",
    appearance: "Ростом на голову выше любого в таверне, серая кожа в тёмных прожилках, коса до пояса; за спиной — секира с зазубренным лезвием.",
    pitch: "Наёмница с северных перевалов: ярость, секира и громкий смех.",
    base: BARBARIAN,
    prefer: BARBARIAN_PREFS,
  },
  {
    id: "q1-bard",
    tier: 1,
    level: 3,
    name: "Лючио Бельканто",
    gender: "m",
    speciesId: "human",
    classId: "bard",
    subclassId: "lore",
    backgroundId: "entertainer",
    alignment: "Хаотичный нейтральный",
    appearance: "Худой, с живыми глазами и щегольскими усиками; лютня в потёртом чехле и пёстрый шарф на шее.",
    pitch: "Бродячий певец из Таранто: песня, острое слово и слухи из каждой таверны.",
    base: BARD,
    prefer: BARD_PREFS,
  },
  {
    id: "q1-druid",
    tier: 1,
    level: 3,
    name: "Мирра Тихоручье",
    gender: "f",
    speciesId: "elf",
    lineage: "wood",
    classId: "druid",
    subclassId: "land",
    backgroundId: "guide",
    alignment: "Нейтральный",
    appearance: "Загорелая, с волосами цвета палой листвы и вплетёнными перьями; плащ из грубой шерсти и посох из корня.",
    pitch: "Хранительница лесной тропы: лечит зверей и людей, но охотнее говорит с деревьями.",
    base: DRUID,
    prefer: DRUID_PREFS,
  },
  {
    id: "q1-monk",
    tier: 1,
    level: 3,
    name: "Брат Ансельм",
    gender: "m",
    speciesId: "human",
    classId: "monk",
    subclassId: "open_hand",
    backgroundId: "scribe",
    alignment: "Законопослушный нейтральный",
    appearance: "Бритая голова, жилистые руки в чернильных пятнах; серая ряса подпоясана простой верёвкой.",
    pitch: "Монах-переписчик: быстрые кулаки, ровное дыхание и память на каждую строку.",
    base: MONK,
    prefer: MONK_PREFS,
  },
  {
    id: "q1-paladin",
    tier: 1,
    level: 3,
    name: "Вальтраут Златочешуйная",
    gender: "f",
    speciesId: "dragonborn",
    lineage: "gold",
    classId: "paladin",
    subclassId: "devotion",
    backgroundId: "noble",
    alignment: "Законопослушный добрый",
    appearance: "Чешуя цвета старого золота, костяной гребень над глазами; начищенный нагрудник с гербом дома и плащ с бахромой.",
    pitch: "Наследница обедневшего рода: клятва, щит и божественная кара.",
    base: PALADIN,
    prefer: PALADIN_PREFS,
  },
  {
    id: "q1-ranger",
    tier: 1,
    level: 3,
    name: "Пип Бузинник",
    gender: "m",
    speciesId: "halfling",
    classId: "ranger",
    subclassId: "hunter",
    backgroundId: "guide",
    alignment: "Нейтральный добрый",
    appearance: "Невысокий и загорелый, в зелёном капюшоне с заплатами; лук почти в его рост и колчан с пёстрым оперением.",
    pitch: "Следопыт из пограничных холмов: метка охотника и стрела, что не промахивается дважды.",
    base: RANGER,
    prefer: RANGER_PREFS,
  },
  {
    id: "q1-sorcerer",
    tier: 1,
    level: 3,
    name: "Фрида Шпарк",
    gender: "f",
    speciesId: "gnome",
    lineage: "forest",
    classId: "sorcerer",
    subclassId: "draconic",
    backgroundId: "merchant",
    alignment: "Хаотичный добрый",
    appearance: "Крошечная, с медными веснушками и россыпью красных чешуек на запястьях; от неё всегда пахнет дымом.",
    pitch: "Внучка драконьей крови: огонь в ладонях и упрямство в характере.",
    base: CHARISMA_CASTER,
    prefer: SORCERER_PREFS,
  },
  {
    id: "q1-warlock",
    tier: 1,
    level: 3,
    name: "Рейнар Сажа",
    gender: "m",
    speciesId: "tiefling",
    lineage: "chthonic",
    classId: "warlock",
    subclassId: "fiend",
    backgroundId: "charlatan",
    alignment: "Нейтральный злой",
    appearance: "Бледный, с короткими чёрными рогами и глазами цвета углей; дорогой, но поношенный плащ и перстень с печатью.",
    pitch: "Должник преисподней: мистический заряд, сладкие речи и сделка на всё.",
    base: CHARISMA_CASTER,
    prefer: WARLOCK_PREFS,
  },
  {
    id: "q2-fighter",
    tier: 2,
    level: 5,
    name: "Гордра Тяжкий Шаг",
    gender: "f",
    speciesId: "orc",
    classId: "fighter",
    subclassId: "champion",
    backgroundId: "guard",
    alignment: "Законопослушный нейтральный",
    appearance: "Рослая, с выбритыми висками и клыками в серебряных колпачках; тяжёлые латы без украшений.",
    pitch: "Бывшая начальница городской стражи: две атаки за ход и железная выдержка.",
    base: FIGHTER,
    prefer: FIGHTER_PREFS,
  },
  {
    id: "q2-rogue",
    tier: 2,
    level: 5,
    name: "Касс Ноктэ",
    gender: "m",
    speciesId: "tiefling",
    lineage: "infernal",
    classId: "rogue",
    subclassId: "thief",
    backgroundId: "charlatan",
    alignment: "Нейтральный злой",
    appearance: "Стройный, с завитыми рогами и обаятельной улыбкой; дорогой камзол с потайными карманами.",
    pitch: "Шарлатан и вор: слово отвлекает, клинок довершает.",
    base: ROGUE,
    prefer: ROGUE_PREFS,
  },
  {
    id: "q2-cleric",
    tier: 2,
    level: 5,
    name: "Ильва Светлая",
    gender: "f",
    speciesId: "aasimar",
    classId: "cleric",
    subclassId: "life",
    backgroundId: "hermit",
    alignment: "Нейтральный добрый",
    appearance: "Светловолосая, с мягким сиянием в глазах; простая дорожная ряса и посох с фонарём.",
    pitch: "Странствующая целительница: духовные стражи и возвращение с порога смерти.",
    base: CLERIC,
    prefer: CLERIC_PREFS,
  },
  {
    id: "q2-wizard",
    tier: 2,
    level: 5,
    name: "Оттокар Флинц",
    gender: "m",
    speciesId: "gnome",
    lineage: "rock",
    classId: "wizard",
    subclassId: "evoker",
    backgroundId: "scribe",
    alignment: "Нейтральный",
    appearance: "Невысокий, в очках с толстыми линзами и мантии с подпалинами; говорит быстро и много.",
    pitch: "Писарь-волшебник: огненный шар, контрзаклинание и аккуратные заметки.",
    base: WIZARD,
    prefer: WIZARD_PREFS,
  },
  {
    id: "q2-barbarian",
    tier: 2,
    level: 5,
    name: "Урзаг Громовой Кулак",
    gender: "m",
    speciesId: "orc",
    classId: "barbarian",
    subclassId: "zealot",
    backgroundId: "sailor",
    alignment: "Хаотичный нейтральный",
    appearance: "Огромный, с зелёной кожей в синих татуировках волн и бронзовым кольцом на клыке; топор на цепи через плечо.",
    pitch: "Корсар и фанатик бога бурь: ярость, которая не даёт упасть.",
    base: BARBARIAN,
    prefer: BARBARIAN_PREFS,
  },
  {
    id: "q2-bard",
    tier: 2,
    level: 5,
    name: "Сигрун Медная Струна",
    gender: "f",
    speciesId: "dwarf",
    classId: "bard",
    subclassId: "valor",
    backgroundId: "wayfarer",
    alignment: "Нейтральный добрый",
    appearance: "Крепкая, с рыжей косой и рунами на наручах; за спиной — боевой рог и короткий щит.",
    pitch: "Скальд-воительница: песня поднимает дух, клинок довершает дело.",
    base: BARD,
    prefer: BARD_PREFS,
  },
  {
    id: "q2-druid",
    tier: 2,
    level: 5,
    name: "Отто Медвежий Брод",
    gender: "m",
    speciesId: "human",
    classId: "druid",
    subclassId: "moon",
    backgroundId: "farmer",
    alignment: "Нейтральный",
    appearance: "Кряжистый, с густой бородой, в которой застряли сухие листья; от него пахнет землёй и зверем.",
    pitch: "Пахарь, ставший медведем: дикий облик, когти и защита своей земли.",
    base: DRUID,
    prefer: DRUID_PREFS,
  },
  {
    id: "q2-monk",
    tier: 2,
    level: 5,
    name: "Ниэлла Безлунная",
    gender: "f",
    speciesId: "elf",
    lineage: "drow",
    classId: "monk",
    subclassId: "shadow",
    backgroundId: "criminal",
    alignment: "Законопослушный злой",
    appearance: "Тёмная кожа, белые волосы коротко острижены; чёрные облегающие одежды без единой пряжки.",
    pitch: "Убийца тайного ордена: тени, тишина и удар, которого не ждут.",
    base: MONK,
    prefer: MONK_PREFS,
  },
  {
    id: "q2-paladin",
    tier: 2,
    level: 5,
    name: "Торбальд Железная Клятва",
    gender: "m",
    speciesId: "dwarf",
    classId: "paladin",
    subclassId: "vengeance",
    backgroundId: "noble",
    alignment: "Законопослушный нейтральный",
    appearance: "Седобородый, в воронёных латах; на щите — сбитый молотом герб, взгляд тяжёлый, как наковальня.",
    pitch: "Мститель за сожжённый род: клятва мести и кара для виновных.",
    base: PALADIN,
    prefer: PALADIN_PREFS,
  },
  {
    id: "q2-ranger",
    tier: 2,
    level: 5,
    name: "Шара Сумеречная",
    gender: "f",
    speciesId: "orc",
    classId: "ranger",
    subclassId: "gloom_stalker",
    backgroundId: "guide",
    alignment: "Хаотичный добрый",
    appearance: "Жилистая, с серо-зелёной кожей и шрамом от когтей на щеке; плащ цвета мха и два коротких меча.",
    pitch: "Охотница на тех, кто прячется в темноте: первый удар всегда за ней.",
    base: RANGER,
    prefer: RANGER_PREFS,
  },
  {
    id: "q2-sorcerer",
    tier: 2,
    level: 5,
    name: "Каспар Грау",
    gender: "m",
    speciesId: "human",
    classId: "sorcerer",
    subclassId: "aberrant",
    backgroundId: "hermit",
    alignment: "Хаотичный злой",
    appearance: "Исхудавший, с бегающим взглядом и бледной кожей в лиловых прожилках; отвечает голосам, которых никто не слышит.",
    pitch: "Отшельник, в которого заглянула бездна: псионика, тьма и никаких тормозов.",
    base: CHARISMA_CASTER,
    prefer: SORCERER_PREFS,
  },
  {
    id: "q2-warlock",
    tier: 2,
    level: 5,
    name: "Эльриан Сребролист",
    gender: "m",
    speciesId: "elf",
    lineage: "high",
    classId: "warlock",
    subclassId: "archfey",
    backgroundId: "entertainer",
    alignment: "Законопослушный злой",
    appearance: "Изящный, с серебряными волосами и улыбкой, от которой становится не по себе; камзол расшит живыми цветами.",
    pitch: "Придворный Архифеи: чары, обман и договоры, исполняемые до последней буквы.",
    base: CHARISMA_CASTER,
    prefer: WARLOCK_PREFS,
  },
];

const fold = (s: string) => s.toLowerCase().replace(/ё/g, "е");

/** Варианты по предпочтениям героя: сначала названные, потом остальные по порядку. */
function ordered<T extends { id: string; name: string }>(options: T[], prefer: string[]): T[] {
  const wanted = prefer.map(fold);
  const rank = (o: T) => {
    const i = wanted.indexOf(fold(o.name));
    return i < 0 ? wanted.length : i;
  };
  return [...options].sort((a, b) => rank(a) - rank(b));
}

/** Черновик готового героя: заполнены все шаги мастера создания. */
export function quickDraft(h: QuickHero): Draft {
  const d = newDraft();
  d.tier = h.tier;
  d.level = h.level;
  d.speciesId = h.speciesId;
  d.backgroundId = h.backgroundId;
  d.classId = h.classId;
  d.abilityMethod = "point";
  d.base = { ...h.base };
  d.hpMode = "average";
  d.name = h.name;
  d.gender = h.gender;
  d.alignment = h.alignment;
  d.appearance = h.appearance;
  const cls = CLASSES.find((c) => c.id === h.classId);
  const bg = BACKGROUNDS.find((b) => b.id === h.backgroundId);
  const species = SPECIES.find((s) => s.id === h.speciesId);
  if (!cls || !bg || !species) throw new Error(`Готовый герой ${h.name}: нет данных вида, класса или предыстории.`);
  const primary = cls.primary[0] as AbilityId;
  const cast = CAST_ABILITY[h.classId] ?? "intelligence";
  // Несколько проходов: выборы открывают новые (предмет набора → оружие для него и т. п.).
  for (let pass = 0; pass < 4; pass++) {
    if (species.lineage) d.picks["species.lineage"] = [h.lineage ?? species.lineage.options[0]!.id];
    if (species.lineage?.spellAbilityChoice) d.picks["species.ability"] = [cast];
    d.picks["bg.mode"] = ["2-1"];
    const plus2 = (bg.abilities as string[]).includes(primary) ? primary : bg.abilities[0]!;
    d.picks["bg.plus2"] = [plus2];
    const second = [SECOND_ABILITY[h.classId], "constitution", "dexterity", "wisdom", "strength", "intelligence", "charisma"].find(
      (a) => a && a !== plus2 && (bg.abilities as string[]).includes(a),
    );
    d.picks["bg.plus1"] = [second ?? bg.abilities.find((a) => a !== plus2)!];
    if (bg.tool.startsWith("choice:")) d.picks["bg.tool"] = ["Кости"];
    if (h.level >= cls.subclassLevel) d.picks["class.subclass"] = [h.subclassId];
    for (const slot of featSlots(d)) {
      if (slot.fixed) {
        if (slot.fixed === "magic_initiate") d.picks[`${slot.key}:mi.ability`] = [cast];
        continue;
      }
      if (!slotFeat(d, slot)) {
        const options = featOptions(d, slot);
        const asi = options.find((f) => f.id === "ability_score_improvement");
        const feat = asi ?? ordered(options, h.prefer)[0];
        if (feat) d.picks[slot.key] = [feat.id];
      }
      const feat = slotFeat(d, slot);
      if (feat?.abilityIncrease) {
        d.picks[`${slot.key}:abilities`] =
          feat.id === "ability_score_improvement" ? [primary, primary] : [feat.abilityIncrease[0]!];
      }
      if (feat?.id === "magic_initiate") d.picks[`${slot.key}:mi.ability`] = [cast];
    }
    for (const c of [...choiceSlots(d), ...choiceSlots(d)]) {
      if (d.picks[c.key]?.length === c.count) continue;
      const taken = new Set(Object.entries(d.picks).filter(([k]) => k !== c.key).flatMap(([, v]) => v));
      const open = c.options.filter((o) => !o.disabled);
      const fresh = open.filter((o) => !taken.has(o.id));
      const pool = ordered(fresh.length >= c.count ? fresh : open, h.prefer);
      d.picks[c.key] = pool.slice(0, c.count).map((o) => o.id);
    }
    for (const c of spellChoices(d)) {
      const others = new Set(
        Object.entries(d.picks)
          .filter(([k]) => k.startsWith("spells.") && k !== c.key && k !== "spells.list" && k !== "spells.book")
          .flatMap(([, v]) => v),
      );
      const pool = ordered(
        c.options.filter((s) => !others.has(s.id)),
        h.prefer,
      );
      d.picks[c.key] = pool.slice(0, c.count).map((s) => s.id);
    }
  }
  return d;
}
