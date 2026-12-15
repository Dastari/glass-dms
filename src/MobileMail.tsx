import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
  type PointerEvent,
} from "react";
import { Button } from "glass-ux/button";
import { defaultSwipes, type SwipeSettings, type SwipeAction } from "./api";
import { Archive, Flag, Mail, MailOpen, Trash2 } from "lucide-react";

const compact = matchMedia(
  "(max-width: 700px), (max-width: 980px) and (pointer: coarse) and (max-height: 500px)",
);
const subscribe = (fn: () => void) => {
  compact.addEventListener("change", fn);
  return () => compact.removeEventListener("change", fn);
};
export function usePhone() {
  return useSyncExternalStore(subscribe, () => compact.matches);
}

// Wait for direction before capturing. Vertical pans remain native and
// can also reach PullRefresh. A cancelled touch never performs an action.
export function useSwipe(
  axis: "x" | "y",
  finish: (distance: number) => void,
  drag?: (distance: number) => void,
  reset?: () => void,
) {
  const start = useRef<{
    x: number;
    y: number;
    id: number;
    locked: boolean;
  } | null>(null);
  const cancel = () => {
    start.current = null;
    reset?.();
  };
  function delta(e: PointerEvent) {
    const p = start.current!;
    return axis === "x" ? e.clientX - p.x : e.clientY - p.y;
  }
  return {
    onPointerDown(e: PointerEvent<HTMLElement>) {
      if (e.pointerType !== "touch" || !e.isPrimary) return cancel();
      start.current = {
        x: e.clientX,
        y: e.clientY,
        id: e.pointerId,
        locked: false,
      };
    },
    onPointerMove(e: PointerEvent<HTMLElement>) {
      const p = start.current;
      if (!p || p.id !== e.pointerId) return;
      const along = delta(e);
      const across = axis === "x" ? e.clientY - p.y : e.clientX - p.x;
      if (!p.locked) {
        if (Math.max(Math.abs(along), Math.abs(across)) < 9) return;
        if (Math.abs(along) < Math.abs(across) * 1.4) return cancel();
        e.currentTarget.setPointerCapture(e.pointerId);
        p.locked = true;
      }
      drag?.(along);
    },
    onPointerUp(e: PointerEvent<HTMLElement>) {
      const p = start.current;
      if (!p || p.id !== e.pointerId) return;
      if (p.locked) finish(delta(e));
      start.current = null;
    },
    onPointerCancel: cancel,
  };
}

export function SwipeRow({
  busy,
  enabled,
  children,
  seen,
  flagged,
  trash,
  read,
  flag,
  remove,
  settings,
  archive,
  archived,
}: {
  settings?: SwipeSettings | null;
  archive: () => void;
  archived: boolean;
  busy: boolean;
  enabled: boolean;
  children: ReactNode;
  seen: boolean;
  flagged: boolean;
  trash: boolean;
  read: () => void;
  flag: () => void;
  remove: () => void;
}) {
  const row = useRef<HTMLDivElement>(null);
  const [offset, setOffset] = useState(0);
  const [open, setOpen] = useState(0);
  const full = () => Math.max(150, (row.current?.clientWidth ?? 360) * 0.62);
  function close() {
    setOpen(0);
    setOffset(0);
  }
  useEffect(() => {
    if (!open) return;
    function outside(e: Event) {
      if (!row.current?.contains(e.target as Node)) close();
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("scroll", outside, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("scroll", outside, true);
    };
  }, [open]);
  const config = settings ?? defaultSwipes;
  const actions = {
    read: {
      label: seen ? "Unread" : "Read",
      icon: seen ? <Mail /> : <MailOpen />,
      run: read,
    },
    flag: { label: flagged ? "Unflag" : "Flag", icon: <Flag />, run: flag },
    trash: { label: trash ? "Delete" : "Trash", icon: <Trash2 />, run: remove },
    archive: {
      label: archived ? "Inbox" : "Archive",
      icon: <Archive />,
      run: archive,
    },
  };
  function buttons(dx: number) {
    const main = dx > 0 ? config.right : config.left;
    const extra = dx > 0 ? config.rightExtra : config.leftExtra;
    return (
      main === "none" ? [] : [main, extra === main ? "none" : extra]
    ).filter((a): a is Exclude<SwipeAction, "none"> => a !== "none");
  }
  const swipe = useSwipe(
    "x",
    (dx) => {
      const keys = buttons(dx);
      if (!keys.length) {
        close();
        return;
      }
      if (config.full && Math.abs(dx) >= full() && !open) {
        close();
        actions[keys[0]].run();
        return;
      }
      const next =
        open || Math.abs(dx) <= 38
          ? 0
          : Math.sign(dx) * (keys.length === 1 ? 86 : 162);
      setOpen(next);
      setOffset(next);
    },
    (dx) =>
      setOffset(
        open
          ? Math.sign(open) *
              Math.max(
                0,
                Math.min(Math.abs(open), Math.sign(open) * (open + dx)),
              )
          : buttons(dx).length
            ? dx
            : 0,
      ),
    close,
  );
  const armed = config.full && !!offset && Math.abs(offset) >= full();
  useEffect(() => {
    if (!enabled || busy) close();
  }, [enabled, busy]);
  useEffect(close, [config]);
  const visible = buttons(offset).slice(0, armed ? 1 : 2);
  if (offset < 0) visible.reverse();
  if (!enabled) return children;
  return (
    <div
      className="swipe-row"
      ref={row}
      {...(!busy ? swipe : {})}
      onClickCapture={(e) => {
        if (open && (e.target as Element).closest(".mail-list-entry")) {
          e.stopPropagation();
          close();
        }
      }}
    >
      {offset !== 0 && (
        <div
          className="swipe-options"
          data-armed={armed || undefined}
          style={{
            width: Math.abs(offset),
            [offset > 0 ? "left" : "right"]: 0,
          }}
        >
          {visible.map((key) => (
            <Button
              key={key}
              className={"swipe-" + key}
              icon={actions[key].icon}
              onClick={() => {
                close();
                actions[key].run();
              }}
            >
              {actions[key].label}
            </Button>
          ))}
        </div>
      )}
      <div
        style={{
          transform: offset ? "translateX(" + offset + "px)" : undefined,
          transition: offset === open ? "transform 160ms ease-out" : undefined,
        }}
      >
        {children}
      </div>
    </div>
  );
}

// iOS shrinks only the visual viewport when the keyboard opens.
export function usePhoneViewport(phone: boolean) {
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!phone || !viewport) return;
    const style = document.documentElement.style;
    function clear() {
      style.removeProperty("--phone-height");
      style.removeProperty("--phone-offset");
    }
    const adjust = () => {
      if (viewport.scale !== 1 || window.innerHeight - viewport.height < 80)
        return clear();
      style.setProperty("--phone-height", viewport.height + "px");
      style.setProperty("--phone-offset", viewport.offsetTop + "px");
    };
    adjust();
    viewport.addEventListener("resize", adjust);
    viewport.addEventListener("scroll", adjust);
    return () => {
      viewport.removeEventListener("resize", adjust);
      viewport.removeEventListener("scroll", adjust);
      clear();
    };
  }, [phone]);
}
