//! Команда мастера `combat` и статблоки участников боя (пак 0.10.1).
//!
//! ```text
//! {"cmd":"combat","start":true,"foes":[{"name":"Нелла","role":"простолюдин","surprised":true}],
//!  "party_surprised":false,"ambush":["Асдрубаель"]}
//! {"cmd":"combat","add":[{"name":"Вышибала","role":"головорез"}]}
//! {"cmd":"combat","set":{"name":"Нелла","status":"down"}}
//! {"cmd":"combat","end":true,"outcome":"Нелла без сознания, рабочие сбежали"}
//! ```
//!
//! Числа участника: свои `ac`/`hp` из команды, иначе лист отряда Стрэнджей (в своей кампании
//! они NPC мира), иначе статблок бестиария по роли или имени (`data/rules/monsters.json`).

use dnd_engine::{AttackPlan, FighterAttack, FighterStatus, NewFighter, Session, Side};
use serde_json::Value;

use crate::bestiary as generated;

/// Статблок для боя: только то, что нужно мастеру.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Statblock {
    pub id: &'static str,
    pub name: &'static str,
    pub ac: i32,
    pub hp: u32,
    pub xp: u32,
    pub cr: &'static str,
    pub attacks: &'static str,
    /// Модификатор ЛОВ — инициатива.
    pub dex: i32,
    /// Спасброски: «СИЛ +0 · ЛОВ +1 · …».
    pub saves: &'static str,
}

fn statblocks() -> impl Iterator<Item = Statblock> {
    generated::BESTIARY.iter().map(|&(id, name, ac, hp, xp, cr, attacks, dex, saves)| Statblock {
        id,
        name,
        ac,
        hp,
        xp,
        cr,
        attacks,
        dex,
        saves,
    })
}

/// Роли безымянных NPC → статблок бестиария. Основа слова — без окончания.
const ROLES: &[(&str, &str)] = &[
    ("простолюдин", "commoner"),
    ("горожан", "commoner"),
    ("рабоч", "commoner"),
    ("крестьян", "commoner"),
    ("трактирщи", "commoner"),
    ("торгов", "commoner"),
    ("купец", "commoner"),
    ("слуг", "commoner"),
    ("матрос", "commoner"),
    ("грузчик", "commoner"),
    ("официант", "commoner"),
    ("служанк", "commoner"),
    ("обычный человек", "commoner"),
    ("бандит", "bandit"),
    ("арбалетчи", "bandit"),
    ("стрел", "scout"),
    ("лучни", "scout"),
    ("разбойни", "bandit"),
    ("вор", "bandit"),
    ("карманни", "bandit"),
    ("главарь", "bandit-captain"),
    ("предводитель", "bandit-captain"),
    ("атаман", "bandit-captain"),
    ("стражни", "guard"),
    ("страж", "guard"),
    ("часов", "guard"),
    ("капитан страж", "guard-captain"),
    ("головорез", "tough"),
    ("вышибал", "tough"),
    ("громил", "tough"),
    ("крепыш", "tough"),
    ("наёмни", "tough"),
    ("наемни", "tough"),
    ("главарь банды", "tough-boss"),
    ("босс", "tough-boss"),
    ("солдат", "warrior-infantry"),
    ("пехотин", "warrior-infantry"),
    ("ополчен", "warrior-infantry"),
    ("ветеран", "warrior-veteran"),
    ("рыцар", "knight"),
    ("дворян", "noble"),
    ("аристократ", "noble"),
    ("знатн", "noble"),
    ("культист-фанатик", "cultist-fanatic"),
    ("фанатик", "cultist-fanatic"),
    ("культист", "cultist"),
    ("сектант", "cultist"),
    ("послушни", "priest-acolyte"),
    ("аколит", "priest-acolyte"),
    ("жрец", "priest"),
    ("священни", "priest"),
    ("разведчи", "scout"),
    ("охотни", "scout"),
    ("следопыт", "scout"),
    ("шпион", "spy"),
    ("лазутчи", "spy"),
    ("убийц", "assassin"),
    ("ассасин", "assassin"),
    ("берсерк", "berserker"),
    ("гладиатор", "gladiator"),
    ("чемпион", "gladiator"),
    // Другие переводы имён SRD (прогон вживую 10.12.2026: «совомедведь» — отказ, в бестиарии
    // «Улбег»).
    ("совомедвед", "owlbear"),
    ("гуль", "ghoul"),
    ("мантикор", "manticore"),
    ("призрак", "ghost"),
    ("хобгоблин", "hobgoblin-warrior"),
    ("кобольд", "kobold-warrior"),
    ("дуэлян", "gladiator"),
    ("мечник", "warrior-veteran"),
    ("фехтовальщи", "warrior-veteran"),
    ("пират", "pirate"),
    ("капитан пират", "pirate-captain"),
    ("маг", "mage"),
    ("чародей", "mage"),
    ("архимаг", "archmage"),
    ("друид", "druid"),
    ("волк", "wolf"),
    ("крыс", "rat"),
    ("гоблин", "goblin-warrior"),
    ("скелет", "skeleton"),
    ("зомби", "zombie"),
];

/// Английские id из SRD 2014, которых нет в бестиарии 2024 (0.12.0, тест на Sonnet: роль
/// «veteran» — отказ, бой открылся только переспросом).
const LEGACY_IDS: &[(&str, &str)] = &[
    ("veteran", "warrior-veteran"),
    ("thug", "tough"),
    ("acolyte", "priest-acolyte"),
    ("cult-fanatic", "cultist-fanatic"),
    ("soldier", "warrior-infantry"),
    ("goblin", "goblin-warrior"),
    ("hobgoblin", "hobgoblin-warrior"),
    ("kobold", "kobold-warrior"),
    ("gnoll", "gnoll-warrior"),
];

fn fold(text: &str) -> String {
    text.trim().to_lowercase().replace('ё', "е")
}

/// Статблок по роли («простолюдин», «вышибала»), id («bandit») или русскому имени («Бандит»).
pub(crate) fn statblock(role: &str) -> Option<Statblock> {
    let key = fold(role);
    if key.is_empty() {
        return None;
    }
    if let Some(s) = statblocks().find(|s| s.id == key || fold(s.name) == key) {
        return Some(s);
    }
    let dashed = key.replace([' ', '_'], "-");
    if let Some(s) = statblocks().find(|s| s.id == dashed) {
        return Some(s);
    }
    if let Some((_, id)) = LEGACY_IDS.iter().find(|(old, _)| *old == dashed) {
        if let Some(s) = statblocks().find(|s| s.id == *id) {
            return Some(s);
        }
    }
    // Самое длинное подходящее начало роли: «капитан стражи» раньше «стражник».
    let mut best: Option<(&str, usize)> = None;
    for (stem, id) in ROLES {
        let stem = fold(stem);
        let hit = key.starts_with(&stem) || key.split_whitespace().any(|w| w.starts_with(&stem));
        if hit && best.is_none_or(|(_, len)| stem.chars().count() > len) {
            best = Some((*id, stem.chars().count()));
        }
    }
    let id = best?.0;
    statblocks().find(|s| s.id == id)
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Участник из команды мастера; `count` — несколько одинаковых («Рабочий 1», «Рабочий 2»).
fn fighters(session: &Session, list: &Value) -> Result<Vec<NewFighter>, String> {
    let items = match list {
        Value::Array(a) => a.clone(),
        Value::Object(_) => vec![list.clone()],
        _ => return Err("участники боя — список: [{\"name\":\"…\",\"role\":\"…\"}]".into()),
    };
    let mut out = Vec::new();
    for item in &items {
        let name = text(item, "name").ok_or(
            "у участника боя нет имени «name»: {\"name\":\"Бандит 1\",\"role\":\"бандит\"}",
        )?;
        let role = text(item, "role").unwrap_or("");
        let side = match text(item, "side") {
            Some(s) => Side::parse(s).ok_or_else(|| format!("неизвестная сторона «{s}»"))?,
            None => Side::Foe,
        };
        let mut f = NewFighter {
            name: name.to_string(),
            side,
            role: role.to_string(),
            surprised: flag(item, "surprised"),
            hidden: flag(item, "hidden") || flag(item, "ambush"),
            ..NewFighter::default()
        };
        // Свои атаки мастера: "attacks":"2 × Удар +5 (1d8+3); Лук +4 (1d6+2)" (пак 0.12.0).
        if let Some(a) = text(item, "attacks") {
            f.plan = parse_attacks(a);
        }
        let ac = item.get("ac").and_then(Value::as_i64).and_then(|v| i32::try_from(v).ok());
        let hp = item.get("hp").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
        if let Some(c) = world_sheet(session, name) {
            // Отряд Стрэнджей в своей кампании — NPC мира: числа из их листов слоя «Мир».
            f.ac = Some(c.0);
            f.hp_max = Some(c.1);
            f.source = "лист слоя «Мир»".into();
        } else if let (Some(ac), Some(hp)) = (ac, hp) {
            f.ac = Some(ac);
            f.hp_max = Some(hp);
            f.source = "мастер".into();
        } else if let Some(s) = statblock(role).or_else(|| statblock(name)) {
            f.ac = Some(ac.unwrap_or(s.ac));
            f.hp_max = Some(hp.unwrap_or(s.hp));
            f.xp = s.xp;
            f.source = format!("бестиарий: {}", s.name);
            f.initiative_bonus = s.dex;
            if f.plan.attacks.is_empty() {
                f.plan = beast_plan(s.id);
            }
            f.notes = format!(
                "{} Инициатива {:+}; спасброски: {} (ПО {}, опыт {})",
                s.attacks, s.dex, s.saves, s.cr, s.xp
            );
            if f.role.is_empty() {
                f.role = s.name.to_string();
            }
        } else if ac.is_some() || hp.is_some() {
            f.ac = ac;
            f.hp_max = hp;
            f.source = "мастер".into();
        } else {
            return Err(format!(
                "для «{name}» не найден статблок по роли «{role}» — укажи роль из бестиария \
(простолюдин, бандит, стражник, головорез, ветеран, жрец, маг…; можно id SRD по-английски: \
\"owlbear\") или свои числа \"ac\", \"hp\" и \"attacks\":\"2 × Удар +5 (1d8+3)\" — без \
attacks готовых атак у бойца не будет"
            ));
        }
        let count = item.get("count").and_then(Value::as_u64).unwrap_or(1).clamp(1, 20);
        if count == 1 {
            out.push(f);
        } else {
            for i in 1..=count {
                out.push(NewFighter { name: format!("{name} {i}"), ..f.clone() });
            }
        }
    }
    Ok(out)
}

/// Атаки за ход из бестиария полями (пак 0.12.0, H3).
pub(crate) fn beast_plan(id: &str) -> AttackPlan {
    let Some(&(_, per_turn, heads, multi, attacks, slots)) =
        generated::BEAST_ATTACKS.iter().find(|p| p.0 == id)
    else {
        return AttackPlan::default();
    };
    AttackPlan {
        attacks: attacks
            .iter()
            .map(|&(name, kind, bonus, dice, flat, damage, reach, effect)| FighterAttack {
                name: name.into(),
                kind: kind.into(),
                bonus,
                dice: dice.into(),
                flat,
                damage: damage.into(),
                reach: reach.into(),
                effect: effect.into(),
            })
            .collect(),
        slots: slots.iter().map(|s| s.to_vec()).collect(),
        heads: if per_turn == 0 { heads.max(1) } else { 0 },
        multi: multi.into(),
    }
}

/// Атаки мастера строкой: «2 × Удар +5 (1d8+3); Лук +4 (1d6+2)». Не разобранное — пропускается.
pub(crate) fn parse_attacks(text: &str) -> AttackPlan {
    let mut plan = AttackPlan::default();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (count, rest) = match part.split_once(['×', 'x', 'х']) {
            Some((n, r)) if n.trim().parse::<u8>().is_ok() => {
                (n.trim().parse::<u8>().unwrap_or(1), r.trim())
            }
            _ => (1, part),
        };
        let Some(sign) = rest.find(['+', '-', '−']) else { continue };
        let name = rest[..sign].trim();
        let after = &rest[sign..];
        let digits: String = after.chars().skip(1).take_while(char::is_ascii_digit).collect();
        let Ok(value) = digits.parse::<i32>() else { continue };
        let bonus = if after.starts_with('+') { value } else { -value };
        let inner =
            after.split_once('(').and_then(|(_, r)| r.split_once(')')).map_or("", |(d, _)| d);
        let dice: Vec<&str> = inner
            .split(['+', '-', '−'])
            .map(str::trim)
            .filter(|t| t.contains(['d', 'к']))
            .collect();
        let mut flat = 0;
        let mut sign_plus = true;
        for token in inner.split_inclusive(['+', '-', '−']) {
            let t = token.trim_end_matches(['+', '-', '−']).trim();
            if !t.contains(['d', 'к']) {
                if let Ok(n) = t.parse::<i32>() {
                    flat += if sign_plus { n } else { -n };
                }
            }
            sign_plus = !token.ends_with(['-', '−']);
        }
        if name.is_empty() {
            continue;
        }
        let index = u8::try_from(plan.attacks.len()).unwrap_or(0);
        plan.attacks.push(FighterAttack {
            name: name.into(),
            bonus,
            dice: dice.join("+").replace('к', "d"),
            flat,
            ..FighterAttack::default()
        });
        plan.slots.extend(std::iter::repeat_n(vec![index], usize::from(count.max(1))));
    }
    plan
}

/// КД и хиты члена отряда Стрэнджей по имени (только в своей кампании).
fn world_sheet(session: &Session, name: &str) -> Option<(i32, u32)> {
    session.campaign()?;
    let key = fold(name);
    dnd_engine::fixtures::demo_party()
        .into_iter()
        .filter(|c| session.party().iter().all(|p| p.id != c.id))
        .find(|c| {
            let full = fold(&c.name);
            full == key || full.split_whitespace().next() == key.split_whitespace().next()
        })
        .map(|c| (c.armor_class, c.hit_points.max))
}

/// Член отряда по имени бойца из `combat add` (только спутники и герой, по полному имени или
/// первому слову длиннее трёх букв).
fn party_member(session: &Session, item: &Value) -> Option<String> {
    let name = fold(text(item, "name")?);
    session
        .party()
        .iter()
        .find(|c| {
            let full = fold(&c.name);
            full == name
                || full
                    .split(|ch: char| !ch.is_alphabetic())
                    .filter(|w| w.chars().count() > 3)
                    .any(|w| name.split_whitespace().any(|n| n == w))
        })
        .map(|c| c.id.clone())
}

/// Команда `combat`.
pub(crate) fn run_combat(session: &mut Session, cmd: &Value) -> Result<String, String> {
    if flag(cmd, "end") {
        let outcome = text(cmd, "outcome").unwrap_or("");
        return session.end_combat(outcome, None).map_err(|e| e.to_string());
    }
    if let Some(set) = cmd.get("set") {
        let sets = match set {
            Value::Array(a) => a.clone(),
            other => vec![other.clone()],
        };
        let mut lines = Vec::new();
        for s in &sets {
            let name = text(s, "name").ok_or(
                "у set нет имени «name»: {\"cmd\":\"combat\",\"set\":{\"name\":\"Бандит 1\",\"status\":\"down\"}}",
            )?;
            // Гидра: голов стало больше или меньше — столько атак за ход (пак 0.12.0).
            if let Some(h) = s.get("heads").and_then(Value::as_u64) {
                let heads = u8::try_from(h.min(20)).unwrap_or(1);
                lines.push(session.set_heads(name, heads).map_err(|e| e.to_string())?);
                if text(s, "status").is_none() {
                    continue;
                }
            }
            let status = text(s, "status").ok_or("у set нет состояния «status»")?;
            let status = FighterStatus::parse(status).ok_or_else(|| {
                format!("неизвестное состояние «{status}»: active, down, dead, fled, surrendered")
            })?;
            if let Some(refusal) = unfelled(session, name, status, text(s, "by")) {
                return Err(refusal);
            }
            lines.push(session.set_fighter(name, status).map_err(|e| e.to_string())?);
        }
        return Ok(lines.join("; "));
    }
    if let Some(add) = cmd.get("add") {
        // Члены отряда — из листа, а не бойцами со своими числами.
        let items = match add {
            Value::Array(a) => a.clone(),
            other => vec![other.clone()],
        };
        let (party, others): (Vec<Value>, Vec<Value>) =
            items.into_iter().partition(|item| party_member(session, item).is_some());
        let mut lines = Vec::new();
        for item in &party {
            if let Some(id) = party_member(session, item) {
                lines.push(session.bring_into_combat(&id).map_err(|e| e.to_string())?);
            }
        }
        if !others.is_empty() {
            let list = fighters(session, &Value::Array(others))?;
            lines.push(session.add_fighters(list).map_err(|e| e.to_string())?);
        }
        return Ok(lines.join("; "));
    }
    if flag(cmd, "start") || cmd.get("foes").is_some() {
        let foes = fighters(session, cmd.get("foes").unwrap_or(&Value::Null))?;
        let ambush: Vec<String> = cmd
            .get("ambush")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        return session
            .start_combat(foes, flag(cmd, "party_surprised"), &ambush)
            .map_err(|e| e.to_string());
    }
    Err("у combat нужно одно из полей: \"start\":true с \"foes\", \"add\", \"set\", \"end\":true"
        .into())
}

/// Противник с уроном, у которого по счёту движка осталось больше половины хитов, «без сознания»
/// или «мёртв» по слову мастера — отказ (0.12.0, тест на Sonnet: маг с 50 из 81 хитов «больше не
/// встанет» после 31 урона). Свалило заклинание или эффект — `"by"` с его названием.
fn unfelled(
    session: &Session,
    name: &str,
    status: FighterStatus,
    by: Option<&str>,
) -> Option<String> {
    if !matches!(status, FighterStatus::Down | FighterStatus::Dead)
        || by.is_some_and(|b| !b.trim().is_empty())
    {
        return None;
    }
    let combat = session.combat()?;
    let f = &combat.fighters[combat.find(name)?];
    let max = i64::from(f.hp_max.filter(|m| *m > 0)?);
    let left = f.hp_left()?;
    if f.side != Side::Foe || f.status != FighterStatus::Active || f.damage == 0 || left * 2 <= max
    {
        return None;
    }
    Some(format!(
        "у «{}» ещё {left} из {max} хитов — урон его не свалил: в рассказе он ранен и на ногах. \
Свалило заклинание или эффект — set ещё раз с \"by\":\"название\"",
        f.name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dnd_engine::Xoshiro256;
    use serde_json::json;

    #[test]
    fn roles_map_to_bestiary() {
        assert_eq!(statblock("простолюдин").unwrap().id, "commoner");
        assert_eq!(statblock("рабочий").unwrap().id, "commoner");
        assert_eq!(statblock("вышибала").unwrap().id, "tough");
        assert_eq!(statblock("капитан стражи").unwrap().id, "guard-captain");
        assert_eq!(statblock("Бандит").unwrap().id, "bandit");
        // Прогон Haiku 10.12.2026: «чемпион арены, сильный мечник» — отказ и лишний запрос.
        assert_eq!(statblock("чемпион арены, сильный мечник").unwrap().id, "gladiator");
        assert_eq!(statblock("мечник").unwrap().id, "warrior-veteran");
        assert_eq!(statblock("veteran").unwrap().id, "warrior-veteran");
        assert_eq!(statblock("Bandit Captain").unwrap().id, "bandit-captain");
        assert_eq!(statblock("совомедведь").unwrap().id, "owlbear");
        assert!(statblock("кто-то").is_none());
    }

    #[test]
    fn attack_plans_from_bestiary_and_master() {
        let troll = beast_plan("troll");
        assert_eq!(troll.per_turn(), 3);
        assert_eq!(troll.options(2)[0].short(), "Рывок +7 (2d6+4), досягаемость 10 фт");
        assert_eq!(troll.line().unwrap(), "за ход: 3 × Рывок +7 (2d6+4), досягаемость 10 фт");
        let hydra = beast_plan("hydra");
        assert_eq!((hydra.heads, hydra.per_turn()), (5, 5));
        let devil = beast_plan("bearded-devil");
        assert_eq!(devil.per_turn(), 2);
        assert_ne!(devil.options(0)[0].name, devil.options(1)[0].name);
        let bandit = beast_plan("bandit");
        assert_eq!((bandit.per_turn(), bandit.options(0).len()), (1, 2));
        let own = parse_attacks("2 × Удар +5 (1d8+3); Лук +4 (1d6 + 2)");
        assert_eq!(own.per_turn(), 3);
        assert_eq!(
            (own.attacks[0].bonus, own.attacks[0].dice.as_str(), own.attacks[0].flat),
            (5, "1d8", 3)
        );
        assert_eq!((own.attacks[1].bonus, own.attacks[1].flat), (4, 2));
        // В бою — строка «за ход» и головы гидры командой.
        let mut s = Session::demo(Xoshiro256::from_seed(3));
        run_combat(
            &mut s,
            &json!({"cmd":"combat","start":true,"foes":[{"name":"Тролль","role":"troll"},{"name":"Гидра","role":"hydra"},{"name":"Голем","ac":12,"hp":30,"attacks":"2 × Удар +5 (1d8+3)"}]}),
        )
        .unwrap();
        let lines = s.combat_lines().join("\n");
        assert!(lines.contains("за ход: 3 × Рывок +7 (2d6+4)"), "{lines}");
        assert!(lines.contains("за ход (голов 5): 5 × Укус +8"), "{lines}");
        assert!(lines.contains("за ход: 2 × Удар +5 (1d8+3)"), "{lines}");
        run_combat(&mut s, &json!({"cmd":"combat","set":{"name":"Гидра","heads":3}})).unwrap();
        assert!(s.combat_lines().join("\n").contains("за ход (голов 3): 3 × Укус"));
    }

    #[test]
    fn combat_command_start_add_set_end() {
        let mut s = Session::demo(Xoshiro256::from_seed(3));
        let r = run_combat(
            &mut s,
            &json!({"cmd":"combat","start":true,"foes":[{"name":"Нелла","role":"простолюдин","surprised":true},{"name":"Рабочий","role":"рабочий","count":2}]}),
        )
        .unwrap();
        assert!(r.contains("Рабочий 2"), "{r}");
        // Член отряда в «add» — из листа, а не бойцом со своими числами.
        let r = run_combat(
            &mut s,
            &json!({"cmd":"combat","add":[{"name":"Гюнтер"},{"name":"Вор","role":"бандит"}]}),
        )
        .unwrap();
        assert!(r.contains("Гюнтер") && r.contains("Вор"), "{r}");
        let gunther = s.combat().unwrap().fighters.iter().find(|f| f.name.contains("Гюнтер"));
        assert_eq!(gunther.map(|f| f.party_id.as_str()), Some("npc.gunther"));
        let lines = s.combat_lines().join("\n");
        assert!(lines.contains("КД 10") && lines.contains("хиты 4/4"), "{lines}");
        run_combat(&mut s, &json!({"cmd":"combat","set":{"name":"Нелла","status":"down"}}))
            .unwrap();
        let end =
            run_combat(&mut s, &json!({"cmd":"combat","end":true,"outcome":"рабочие сбежали"}))
                .unwrap();
        assert!(end.contains("рабочие сбежали"));
        assert!(s.combat().is_none());
        // Ранен уроном, больше половины хитов — «без сознания» по слову мастера не берётся.
        run_combat(
            &mut s,
            &json!({"cmd":"combat","start":true,"foes":[{"name":"Маг","ac":15,"hp":81}]}),
        )
        .unwrap();
        s.note_combat_roll(dnd_engine::CombatRollKind::Damage, "Стрелок", "Маг", 31, "урон 31");
        let err = run_combat(&mut s, &json!({"cmd":"combat","set":{"name":"Маг","status":"down"}}))
            .unwrap_err();
        assert!(err.contains("50 из 81"), "{err}");
        run_combat(
            &mut s,
            &json!({"cmd":"combat","set":{"name":"Маг","status":"down","by":"Сон"}}),
        )
        .unwrap();
        run_combat(&mut s, &json!({"cmd":"combat","end":true,"outcome":"маг спит"})).unwrap();
        assert!(run_combat(
            &mut s,
            &json!({"cmd":"combat","start":true,"foes":[{"name":"Некто"}]})
        )
        .is_err());
    }
}
