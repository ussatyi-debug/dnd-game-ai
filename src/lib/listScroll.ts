// Справочник: карточка открывается в том же прокручиваемом окне, что и список. Возврат «← К
// списку» ставит список туда, где он был, а карточка открывается с начала (08.12.2026).

import { useLayoutEffect, useRef } from "react";

/** Ближайший прокручиваемый предок элемента (окно справочника). */
function scroller(from: Element | null): HTMLElement | null {
  for (let el = from; el; el = el.parentElement) {
    if (!(el instanceof HTMLElement)) continue;
    const y = getComputedStyle(el).overflowY;
    if ((y === "auto" || y === "scroll") && el.scrollHeight > el.clientHeight) return el;
  }
  return null;
}

/**
 * Запоминает место в списке перед открытием карточки и возвращает его при возврате.
 * `open` — открытая карточка (или `null`); `remember(элемент)` — вызвать при открытии, с кнопкой
 * строки списка.
 */
export function useKeepListScroll(open: unknown): (from: Element | null) => void {
  const box = useRef<HTMLElement | null>(null);
  const saved = useRef(0);
  const wasOpen = useRef(false);
  useLayoutEffect(() => {
    const isOpen = open !== null && open !== undefined;
    const el = box.current;
    if (el && isOpen !== wasOpen.current) el.scrollTop = isOpen ? 0 : saved.current;
    wasOpen.current = isOpen;
  }, [open]);
  return (from) => {
    box.current = scroller(from);
    saved.current = box.current?.scrollTop ?? 0;
  };
}
