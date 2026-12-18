import { useEffect, useRef } from "react";
import { toast } from "glass-ux/toast";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type Draft, getDrafts } from "./api";
type Recipient = {
  address: string;
  state: "queued" | "delivering" | "deferred" | "held" | "paused";
  attempts: number;
  retry: number;
};
export type Entry = {
  id: string;
  subject: string;
  to: string;
  due: number;
  state: "waiting" | "sending" | "attention" | "delivery";
  recipients?: Recipient[];
  note?: string;
};
export type Hold = (draft: Draft, message: object) => Promise<void>;
export function useUndoSend(
  identity: string,
  opened: boolean,
  seconds: number,
  restore: (draft: Draft) => void,
  shortcutsEnabled: boolean,
) {
  const client = useQueryClient();
  const popups = useRef(new Map<string, string>());
  const latest = useRef(restore);
  useEffect(() => {
    latest.current = restore;
  }, [restore]);
  const key = ["outbox", identity];
  const query = useQuery({
    queryKey: key,
    queryFn: () => api<Entry[]>("outbox", { action: "list" }),
    refetchInterval: (q) =>
      q.state.data?.some((x) => x.state === "waiting" || x.state === "sending")
        ? 1200
        : opened
          ? 5000
          : 30000,
    retry: false,
  });
  const rows = Array.isArray(query.data) ? query.data : [];
  const previous = useRef<Entry[]>([]);
  useEffect(() => {
    for (const row of previous.current) {
      if (
        row.state === "attention" ||
        row.state === "delivery" ||
        rows.some((r) => r.id === row.id && r.state === "waiting")
      )
        continue;
      const id = popups.current.get(row.id);
      if (id) toast.dismiss(id);
      popups.current.delete(row.id);
      if (rows.some((r) => r.id === row.id && r.state === "sending")) continue;
      if (rows.some((r) => r.id === row.id && r.state === "attention"))
        toast.danger("Check Outbox for a delivery update.");
      else
        void api<{ sent: boolean }>("outbox", { action: "status", id: row.id })
          .then((result) => {
            if (result.sent) toast.info("Message sent");
          })
          .catch(() => {});
      for (const name of ["drafts", "messages", "folders"])
        void client.invalidateQueries({ queryKey: [name] });
    }
    previous.current = rows;
  }, [query.data, client]);
  useEffect(() => {
    const map = popups.current;
    return () => {
      for (const id of map.values()) toast.dismiss(id);
      map.clear();
    };
  }, []);
  async function remove(id: string, action: "cancel" | "dismiss" | "now") {
    try {
      const next = await api<Entry[]>("outbox", { action, id });
      await client.cancelQueries({ queryKey: key });
      client.setQueryData(key, next);
      if (action === "cancel") {
        const saved = (await getDrafts()).find((x) => x.id === id);
        if (saved) latest.current(saved);
      }
    } catch (e) {
      toast.danger((e as Error).message);
      void query.refetch();
    }
  }
  useEffect(() => {
    if (!shortcutsEnabled) return;
    function keydown(e: KeyboardEvent) {
      if (
        e.defaultPrevented ||
        e.repeat ||
        e.isComposing ||
        e.altKey ||
        e.shiftKey ||
        !(e.metaKey || e.ctrlKey) ||
        e.key.toLowerCase() !== "z" ||
        document.querySelector(
          "[role=dialog]:not([data-closed]),[role=alertdialog]:not([data-closed])",
        ) ||
        (e.target instanceof HTMLElement &&
          e.target.closest(
            "input,textarea,select,[contenteditable=true],[role=textbox]",
          ))
      )
        return;
      const last = [...rows].reverse().find((x) => x.state === "waiting");
      if (last) {
        e.preventDefault();
        void remove(last.id, "cancel");
      }
    }
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  });
  const hold: Hold = async (draft, message) => {
    const next = await api<Entry[]>("outbox", {
      ...message,
      action: "schedule",
    });
    await client.cancelQueries({ queryKey: key });
    client.setQueryData(key, next);
    const popup = toast.info(
      "Sending in " +
        seconds +
        " seconds · " +
        (draft.Subject.trim() || "No subject").slice(0, 60),
      {
        timeout: seconds * 1000,
        action: {
          label: "Unsend",
          onClick: () => void remove(draft.id, "cancel"),
        },
      },
    );
    popups.current.set(draft.id, popup);
  };
  return {
    hold,
    rows,
    remove,
    query,
    hidden: new Set(
      rows
        .filter((r) => r.state === "waiting" || r.state === "sending")
        .map((r) => r.id),
    ),
  };
}
