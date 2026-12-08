import { useState, type ReactNode } from "react";
import { CLASS_LABELS, levelLabel, SPELL_BY_ID, SRD_ATTRIBUTION } from "../data/spells/index.ts";
import { copySpell, errorText, type SpellbookView } from "../lib/engine";
import Modal from "./Modal";

/** Выделение `***Название.***` и `**текст**` из текстов SRD. */
function inline(text: string): ReactNode[] {
  return text.split(/(\*{2,3}[^*]+\*{2,3})/g).map((part, i) =>
    /^\*{2,3}[^*]+\*{2,3}$/.test(part) ? (
      <strong key={i} className="text-parchment">
        {part.replace(/\*/g, "")}
      </strong>
    ) : (
      part
    ),
  );
}

/** Таблица в формате Markdown: `| a | b |`. */
function Table({ lines }: { lines: string[] }) {
  const rows = lines
    .filter((l) => !/^\|[\s|:-]+\|?$/.test(l.trim()))
    .map((l) =>
      l
        .trim()
        .replace(/^\||\|$/g, "")
        .split("|")
        .map((c) => c.trim()),
    );
  const [head, ...body] = rows;
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left text-xs">
        {head && (
          <thead>
            <tr>
              {head.map((c, i) => (
                <th key={i} className="border-b border-edge px-2 py-1 text-gold">
                  {c}
                </th>
              ))}
            </tr>
          </thead>
        )}
        <tbody>
          {body.map((r, i) => (
            <tr key={i}>
              {r.map((c, j) => (
                <td key={j} className="border-b border-edge/50 px-2 py-1">
                  {c}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function SpellText({ paragraphs }: { paragraphs: string[] }) {
  return (
    <div className="space-y-2 text-sm leading-relaxed">
      {paragraphs.map((p, i) => {
        const lines = p.split("\n");
        if (lines.some((l) => l.trim().startsWith("|"))) return <Table key={i} lines={lines} />;
        return <p key={i}>{inline(p)}</p>;
      })}
    </div>
  );
}

interface SpellCardProps {
  spellId: string;
  /** Книга персонажа: если задана, у свитка волшебника есть кнопка «Переписать в книгу». */
  book: SpellbookView | null;
  onClose: () => void;
  /** Книга изменилась не накладыванием (переписали свиток). */
  onChanged?: (summary: string) => void;
}

export default function SpellCard({ spellId, book, onClose, onChanged }: SpellCardProps) {
  const spell = SPELL_BY_ID.get(spellId);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);

  if (!spell) {
    return (
      <Modal title="Заклинание" onClose={onClose} size="md">
        <p className="p-4 text-sm text-muted">Заклинания «{spellId}» нет в каталоге.</p>
      </Modal>
    );
  }

  // Свиток заклинания у волшебника, которого нет в его книге, — можно переписать.
  const wizard = book?.casters.find((c) => c.preparation === "spellbook");
  const canCopy =
    !!book &&
    !!wizard &&
    spell.level > 0 &&
    spell.level <= wizard.max_spell_level &&
    book.scrolls.some((s) => s.spell.id === spellId && s.count > 0) &&
    !wizard.spellbook.some((s) => s.id === spellId);

  function copy() {
    if (!book) return;
    setBusy(true);
    setError(null);
    copySpell(book.character_id, spellId, true)
      .then((summary) => {
        setResult(summary);
        onChanged?.(summary);
      })
      .catch((e: unknown) => setError(errorText(e)))
      .finally(() => setBusy(false));
  }

  const facts: [string, string][] = [
    ["Время накладывания", spell.castingTime],
    ["Дистанция", spell.range],
    ["Компоненты", spell.components],
    ["Длительность", spell.duration],
  ];

  return (
    <Modal title={spell.name} onClose={onClose} size="md">
      <div className="space-y-4 p-4">
        <div>
          <p className="text-sm text-muted">
            {levelLabel(spell.level)} · {spell.school}
            {spell.ritual ? " · ритуал" : ""}
            {spell.concentration ? " · концентрация" : ""}
          </p>
          <p className="text-xs text-muted/80">{spell.nameEn}</p>
        </div>

        <dl className="grid grid-cols-2 gap-2 text-sm">
          {facts.map(([label, value]) => (
            <div key={label} className="rounded-lg border border-edge px-3 py-2">
              <dt className="text-[11px] text-muted">{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>

        <SpellText paragraphs={spell.desc} />
        {spell.higher.length > 0 && (
          <div>
            <h3 className="mb-1 text-sm font-medium text-gold">На больших кругах</h3>
            <SpellText paragraphs={spell.higher} />
          </div>
        )}

        <p className="text-xs text-muted">
          Классы: {spell.classes.map((c) => CLASS_LABELS[c] ?? c).join(", ") || "—"}
        </p>

        {(canCopy || result || error) && (
          <div className="space-y-2 border-t border-edge pt-4">
            {canCopy && (
              <button
                type="button"
                disabled={busy}
                onClick={copy}
                className="w-full rounded-md border border-gold/60 px-4 py-2 text-sm text-gold hover:bg-gold/10 disabled:opacity-40"
              >
                Переписать в книгу — {50 * spell.level} зм, {2 * spell.level} ч (свиток израсходуется)
              </button>
            )}
            {result && <p className="rounded-md border border-gold/40 px-3 py-2 text-sm text-gold">⚙ {result}</p>}
            {error && (
              <p role="alert" className="rounded-md border border-fumble/60 px-3 py-2 text-sm text-fumble">
                {error}
              </p>
            )}
          </div>
        )}

        <p className="border-t border-edge pt-3 text-[10px] leading-snug text-muted/70">
          {spell.source === "srd" ? SRD_ATTRIBUTION : `${spell.sourceNote}.`}
        </p>
      </div>
    </Modal>
  );
}
