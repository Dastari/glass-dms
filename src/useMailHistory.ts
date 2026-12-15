import { useEffect, useRef, useState } from "react";
import { toast } from "glass-ux/toast";
import { api } from "./api";

export type Receipt = {
  changed: string[];
  generation: string;
  assigned?: string[];
  undo?: string;
};
type Source = { folder: string; generation: string };
type Address = { email: string; protocol: string };
type Entry = Source & {
  restoreFolder?: { name: string; delimiter?: string | null };
  label: string;
  ids: string[];
  action: string;
  original?: Source & { ids: string[] };
  link?: Address & { undo: string };
};

const inverses: Record<string, [string, string]> = {
  read: ["unread", "Mark read"],
  unread: ["read", "Mark unread"],
  flag: ["unflag", "Flag"],
  unflag: ["flag", "Remove flag"],
};

// A move back creates fresh IMAP UIDs. Translate older entries using the
// original mapping and the server's reply, even if FETCH reordered the UIDs.
function remap(entries: Entry[], entry: Entry, restored: Receipt) {
  const source = entry.original;
  if (!source) return;
  const ids = new Map<string, string>();
  restored.changed.forEach((id, i) => {
    const at = entry.ids.indexOf(id);
    const replacement = restored.assigned?.[i];
    if (at >= 0 && replacement) ids.set(source.ids[at], replacement);
  });
  for (const earlier of entries) {
    if (
      !earlier.link &&
      earlier.folder === source.folder &&
      earlier.generation === source.generation
    )
      earlier.ids = earlier.ids.map((id) => ids.get(id) ?? id);
  }
}

export function useMailHistory(
  busy: boolean,
  run: (fn: () => Promise<void>) => Promise<void>,
  refresh: (entry: Entry) => Promise<void>,
) {
  // Keep mailbox metadata in this workspace. No mail or folder names in web storage.
  const stack = useRef<Entry[]>([]);
  const [label, setLabel] = useState<string>();
  const pending = useRef(false);
  const active = useRef(false);

  function remember(
    action: string,
    source: Source,
    result: Receipt,
    dest?: string,
    box?: Address,
  ) {
    const inverse = inverses[action];
    const { folder, generation } = source;
    let entry: Entry;
    if (inverse && result.changed?.length) {
      entry = {
        action: inverse[0],
        label: inverse[1],
        folder,
        generation,
        ids: result.changed,
      };
    } else if (
      dest &&
      (action === "move" || action === "copy") &&
      result.assigned?.length &&
      (!box || result.undo)
    ) {
      entry = {
        action: action === "move" ? "move" : "delete",
        label: action === "move" ? "Move" : "Copy",
        folder: dest,
        generation: result.generation,
        ids: result.assigned,
        original:
          action === "move"
            ? { folder, generation, ids: result.changed }
            : undefined,
        link:
          box && result.undo
            ? { email: box.email, protocol: box.protocol, undo: result.undo }
            : undefined,
      };
    } else {
      return;
    }
    stack.current.push(entry);
    setLabel(entry.label);
  }

  function deletedFolder(
    source: string,
    folder: string,
    delimiter?: string | null,
  ) {
    rename(source, folder, delimiter);
    const label = "Delete folder";
    stack.current.push({
      action: "restore-folder",
      label,
      folder,
      generation: "",
      ids: [],
      restoreFolder: { name: source, delimiter },
    });
    setLabel(label);
  }

  function forget(folder: string, ids?: string[]) {
    const removed = new Set(ids);
    stack.current = stack.current.filter((entry) => {
      if (!ids && entry.original?.folder === folder) return false;
      if (entry.folder !== folder || entry.link) return true;
      return !!ids && !entry.ids.some((id) => removed.has(id));
    });
    setLabel(stack.current.at(-1)?.label);
  }

  function rename(source: string, name: string, delimiter?: string | null) {
    const next = (folder: string) =>
      folder === source || (delimiter && folder.startsWith(source + delimiter))
        ? name + folder.slice(source.length)
        : folder;
    // A manual restore consumes the same undo entry as Ctrl+Z.
    stack.current = stack.current.filter(
      (entry) =>
        !(entry.folder === source && entry.restoreFolder?.name === name),
    );
    setLabel(stack.current.at(-1)?.label);
    for (const entry of stack.current) {
      if (!entry.link) entry.folder = next(entry.folder);
      if (entry.original) entry.original.folder = next(entry.original.folder);
    }
  }

  function undo() {
    if (active.current) return;
    if (busy) {
      pending.current = true;
      return;
    }
    const entry = stack.current.at(-1);
    if (!entry) return;
    active.current = true;
    void run(async () => {
      try {
        let restored: Receipt;
        if (entry.restoreFolder) {
          const { name, delimiter } = entry.restoreFolder;
          await api("folders", {
            action: "rename",
            folder: entry.folder,
            name,
          });
          stack.current.pop();
          rename(entry.folder, name, delimiter);
          entry.folder = name;
          toast.success("Restored " + name);
          return;
        }
        if (entry.link) {
          restored = await api<Receipt>("mailboxes", {
            action: "transfer",
            ...entry.link,
          });
        } else {
          // A folder-wide mark can cover several API batches. Keep the
          // remaining IDs for retry after a transient connection failure.
          while (entry.ids.length > 50) {
            await api("action", {
              folder: entry.folder,
              generation: entry.generation,
              ids: entry.ids.slice(0, 50),
              action: entry.action,
            });
            entry.ids.splice(0, 50);
          }
          restored = await api<Receipt>("action", {
            folder: entry.folder,
            generation: entry.generation,
            ids: entry.ids,
            action: entry.action,
            dest: entry.original?.folder,
            expectedGeneration: entry.original?.generation,
          });
        }
        stack.current.pop();
        remap(stack.current, entry, restored);
        toast.success("Undid " + entry.label.toLowerCase());
      } catch (error) {
        if (
          !entry.restoreFolder &&
          (error as { status?: number }).status === 409
        )
          stack.current.pop();
        throw error;
      } finally {
        setLabel(stack.current.at(-1)?.label);
        await refresh(entry);
      }
    }).finally(() => {
      active.current = false;
    });
  }
  useEffect(() => {
    if (!busy && pending.current) {
      pending.current = false;
      undo();
    }
    function key(event: KeyboardEvent) {
      if (
        event.defaultPrevented ||
        event.isComposing ||
        event.repeat ||
        event.altKey ||
        event.shiftKey ||
        !(event.ctrlKey || event.metaKey) ||
        event.key.toLowerCase() !== "z"
      )
        return;
      if (
        event.target instanceof HTMLElement &&
        (event.target.isContentEditable ||
          event.target.closest(
            "input, textarea, select, [role=textbox], [role=combobox], [role=menu]:not([data-closed])",
          ))
      )
        return;
      if (
        document.querySelector(
          ':is([role="dialog"],[role="alertdialog"]):not([data-closed])',
        )
      )
        return;
      if (!busy && !stack.current.length) return;
      event.preventDefault();
      undo();
    }
    // A closing context menu retains focus and stops bubbling during its exit.
    function closingMenu(event: KeyboardEvent) {
      if (
        event.target instanceof Element &&
        event.target.closest(":is([role=menu],[role=alertdialog])[data-closed]")
      )
        key(event);
    }
    window.addEventListener("keydown", closingMenu, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("keydown", closingMenu, true);
      window.removeEventListener("keydown", key);
    };
  });
  return { remember, deletedFolder, forget, rename, undo, label };
}
