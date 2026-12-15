import { useEffect, useState, type RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { IconRefresh } from "glass-ux/icons";

const threshold = 76;
export function PullRefresh({
  rows,
}: {
  rows: RefObject<HTMLDivElement | null>;
}) {
  const client = useQueryClient();
  const [pull, setPull] = useState(0);
  const [loading, setLoading] = useState(false);
  useEffect(() => {
    const el = rows.current;
    if (!el || loading) return;
    let start: Touch | undefined;
    let dy = 0;
    function reset() {
      start = undefined;
      dy = 0;
      setPull(0);
    }
    function begin(e: TouchEvent) {
      reset();
      if (e.touches.length === 1 && el!.scrollTop <= 0 && !e.defaultPrevented)
        start = e.touches[0];
    }
    function move(e: TouchEvent) {
      if (!start) return;
      const point = e.touches[0];
      if (
        e.touches.length !== 1 ||
        point.identifier !== start.identifier ||
        el!.scrollTop > 0 ||
        !e.cancelable
      )
        return reset();
      const distance = point.clientY - start.clientY;
      const across = Math.abs(point.clientX - start.clientX);
      if (distance < 0 || across > Math.max(8, distance)) return reset();
      if (distance < 5 && !dy) return;
      e.preventDefault();
      dy = distance;
      setPull(Math.min(dy / threshold, 1));
    }
    function end() {
      const refresh = dy >= threshold;
      reset();
      if (!refresh) return;
      setLoading(true);
      void client.invalidateQueries().finally(() => setLoading(false));
    }
    el.addEventListener("touchstart", begin, { passive: true });
    el.addEventListener("touchmove", move, { passive: false });
    el.addEventListener("touchcancel", reset);
    el.addEventListener("touchend", end);
    return () => {
      el.removeEventListener("touchstart", begin);
      el.removeEventListener("touchmove", move);
      el.removeEventListener("touchcancel", reset);
      el.removeEventListener("touchend", end);
    };
  }, [rows, client, loading]);
  if (!pull && !loading) return null;
  return (
    <div
      className="pull-refresh"
      role="status"
      data-loading={loading || undefined}
      style={{ height: Math.round((loading ? 1 : pull) * 46) }}
    >
      <IconRefresh
        style={{ transform: "rotate(" + Math.round(300 * pull) + "deg)" }}
      />
      {loading
        ? "Refreshing…"
        : pull === 1
          ? "Release to refresh"
          : "Pull to refresh"}
    </div>
  );
}
