import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { useQueries, useQuery } from "@tanstack/react-query";
import { getPage, type Summary } from "./api";
import { smartPage } from "./smart";

const batch = 50;
export function useMailWindow(
  folder: string,
  q: string,
  view: string,
  sort: string,
  smart: boolean,
  enabled: boolean,
  draftPage: number | null,
) {
  const rows = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ start: 0, end: 0, top: 0 });
  const request = (index: number) => ({
    queryKey: ["messages", folder, q, index, view, sort],
    queryFn: () =>
      smart
        ? smartPage(view, q, index, sort)
        : getPage(folder, q, view, index, sort),
    enabled,
    refetchInterval: 60000,
    staleTime: 15000,
    gcTime: 30000,
  });
  // Keep page zero live for counts and UIDVALIDITY even after a deep jump.
  const list = useQuery(request(draftPage ?? 0));
  const total = list.data?.total ?? 0;
  const windowed = draftPage === null && total > batch;
  const generation = list.data?.generation;
  useLayoutEffect(() => {
    const el = rows.current;
    if (!el) return;
    el.scrollTop = 0;
    setPosition({ start: 0, end: 0, top: 0 });
  }, [folder, q, view, sort, generation, draftPage]);
  const measure = useCallback(
    (el: HTMLDivElement) => {
      if (!windowed) return;
      const height = el
        .querySelector(".mail-row-measure")
        ?.getBoundingClientRect().height;
      if (!height) return;
      const top = Math.floor(el.scrollTop / height);
      const start = Math.max(0, Math.floor((top - 12) / batch));
      const end = Math.min(
        Math.ceil(total / batch) - 1,
        Math.floor((top + el.clientHeight / height + 12) / batch),
      );
      setPosition((old) =>
        old.start === start && old.end === end && old.top === top
          ? old
          : { start, end, top },
      );
    },
    [windowed, total],
  );
  useLayoutEffect(() => {
    const el = rows.current;
    if (!el || !windowed) return;
    const resize = new ResizeObserver(() => measure(el));
    resize.observe(el);
    const probe = el.querySelector(".mail-row-measure");
    if (probe) resize.observe(probe);
    measure(el);
    return () => resize.disconnect();
  }, [enabled, windowed, measure, folder, q, view, sort, generation]);
  const start = windowed
    ? Math.min(position.start, Math.ceil(total / batch) - 1)
    : 0;
  const end = windowed
    ? Math.min(Math.ceil(total / batch) - 1, Math.max(start, position.end))
    : 0;
  const indices = Array.from({ length: end - start + 1 }, (_, i) => start + i);
  const pages = useQueries({
    queries: indices
      .filter((i) => i > 0)
      .map((i) => ({
        ...request(i),
        queryKey: [
          ...request(i).queryKey,
          generation,
          total,
          list.data?.cached,
        ],
      })),
  });
  const items: Summary[] = [];
  const seen = new Set<string>();
  const gaps = new Map<number, number>();
  let cursor = 0;
  for (const index of indices) {
    const data =
      index === 0 ? list.data : pages[index - Math.max(1, start)].data;
    if (!data || data.generation !== generation) continue;
    if (index * batch > cursor) gaps.set(items.length, index * batch - cursor);
    cursor = index * batch;
    for (const item of data.items) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      items.push(item);
      cursor++;
    }
  }
  return {
    rows,
    measure,
    list,
    items,
    windowed,
    gaps,
    firstVisible: windowed ? Math.max(0, position.top - start * batch) : 0,
    loading: pages.some((p) => p.isPending),
    error: pages.find((p) => p.error)?.error,
  };
}
