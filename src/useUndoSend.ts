import { useEffect, useRef, useState } from "react";
import { toast } from "glass-ux/toast";
import { useQueryClient } from "@tanstack/react-query";
import type { Draft } from "./api";

type Pending = {
  cancel: () => void;
  timer: number;
  toast: string;
  sending: boolean;
};
export type Hold = (draft: Draft, submit: () => Promise<string>) => void;
export function useUndoSend(seconds: number, restore: (draft: Draft) => void) {
  const client = useQueryClient();
  const jobs = useRef(new Map<string, Pending>());
  const [hidden, setHidden] = useState(new Set<string>());
  const edit = useRef(restore);
  useEffect(() => {
    edit.current = restore;
  }, [restore]);
  useEffect(() => {
    const pending = jobs.current;
    const warn = (event: BeforeUnloadEvent) => {
      if (pending.size) {
        event.preventDefault();
        event.returnValue = true;
      }
    };
    function key(event: KeyboardEvent) {
      if (
        event.defaultPrevented ||
        event.isComposing ||
        event.repeat ||
        event.shiftKey ||
        event.altKey ||
        !(event.ctrlKey || event.metaKey) ||
        event.key.toLowerCase() !== "z" ||
        document.querySelector(
          "[role=dialog]:not([data-closed]),[role=alertdialog]:not([data-closed])",
        ) ||
        (event.target instanceof HTMLElement &&
          event.target.closest(
            "input,textarea,select,[contenteditable=true],[role=textbox]",
          ))
      )
        return;
      const last = [...pending.values()].reverse().find((p) => !p.sending);
      if (last) {
        event.preventDefault();
        last.cancel();
      }
    }
    function cleanup() {
      for (const job of pending.values()) {
        clearTimeout(job.timer);
        toast.dismiss(job.toast);
      }
      pending.clear();
    }
    window.addEventListener("beforeunload", warn);
    window.addEventListener("pagehide", cleanup);
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("beforeunload", warn);
      window.removeEventListener("pagehide", cleanup);
      cleanup();
    };
  }, []);
  const hold: Hold = (draft, submit) => {
    const id = draft.id;
    if (jobs.current.has(id)) return;
    function release() {
      jobs.current.delete(id);
      setHidden(new Set(jobs.current.keys()));
      void client.invalidateQueries({ queryKey: ["drafts"] });
    }
    const cancel = () => {
      const job = jobs.current.get(id);
      if (!job || job.sending) return;
      clearTimeout(job.timer);
      toast.dismiss(job.toast);
      release();
      edit.current(draft);
    };
    const timer = window.setTimeout(async () => {
      const job = jobs.current.get(id);
      if (!job) return;
      job.sending = true;
      toast.dismiss(job.toast);
      try {
        const notice = await submit();
        toast.info(notice);
      } catch (e) {
        toast.danger(
          (e as Error).message + " Check Drafts and Sent before retrying.",
        );
      } finally {
        release();
        void client.invalidateQueries({ queryKey: ["messages"] });
        void client.invalidateQueries({ queryKey: ["folders"] });
      }
    }, seconds * 1000);
    const popup = toast.info(
      "Sending in " +
        seconds +
        " seconds · " +
        (draft.Subject.trim() || "No subject").slice(0, 60),
      { timeout: 0, action: { label: "Unsend", onClick: cancel } },
    );
    jobs.current.set(id, { timer, cancel, toast: popup, sending: false });
    setHidden(new Set(jobs.current.keys()));
  };
  return { hold, hidden };
}
