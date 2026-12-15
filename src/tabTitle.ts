import { useLayoutEffect } from "react";

function clean(value: string) {
  return value
    .replace(/[\u202a-\u202e\u2066-\u2069\u200e\u200f]/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 110);
}

// Glass UX renders nested dialogs in portals. Follow their accessible titles
// so closing a child restores its parent, even when the mailbox stays mounted.
export function useTabTitle(base: string | null) {
  useLayoutEffect(() => {
    if (base === null) return;
    function update() {
      const dialog = Array.from(
        document.querySelectorAll(
          ':is([role="dialog"],[role="alertdialog"]):not([data-closed],[aria-hidden="true"],[hidden])',
        ),
      ).at(-1);
      const label = dialog?.getAttribute("aria-labelledby")?.split(" ")[0];
      const heading =
        (label && document.getElementById(label)?.textContent) ||
        dialog?.getAttribute("aria-label") ||
        "";
      const tab = dialog?.querySelector(
        '[role="tab"][aria-selected="true"]',
      )?.textContent;
      const composing = document.querySelector(
        "[data-compose-title]",
      )?.textContent;
      const parts = heading ? [tab, heading] : [composing || base];
      const title = [
        ...parts.filter(Boolean).map((s) => clean(s!)),
        "Glass Mail",
      ].join(" – ");
      if (document.title !== title) document.title = title;
    }
    update();
    let frame = 0;
    const observer = new MutationObserver(() => {
      if (!frame)
        frame = requestAnimationFrame(() => {
          frame = 0;
          update();
        });
    });
    observer.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
      attributeFilter: [
        "aria-selected",
        "aria-labelledby",
        "aria-hidden",
        "data-closed",
      ],
    });
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [base]);
}
