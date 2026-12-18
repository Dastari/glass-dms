import { useState, type ReactNode } from "react";
import { SplitPane } from "glass-ux/split-pane";
import {
  layoutOf,
  parsePaneLayout,
  row,
  sized,
  stack,
} from "glass-ux/pane-layout";

export const mailLayoutKey = "glass-mail-three-v2";
export const mailLayout = layoutOf(
  row(
    sized(stack("nav"), 16),
    sized(stack("list"), 26),
    sized(stack("reader"), 58),
  ),
);
function readMail() {
  try {
    return (
      parsePaneLayout(
        JSON.parse(localStorage.getItem(mailLayoutKey) ?? "null"),
      ) ?? mailLayout
    );
  } catch {
    return mailLayout;
  }
}
export function OrganizerSplit({
  drawer,
  children,
  label,
}: {
  drawer: ReactNode;
  children: ReactNode;
  label: string;
}) {
  const [layout] = useState(readMail);
  const root = layout.root;
  const [nav, list, reader] =
    root.type === "split" && root.sizes.length === 3
      ? root.sizes.map(Number)
      : [16, 26, 58];
  const total = nav + list + reader;
  const size = Number.isFinite(total) && total > 0 ? (100 * nav) / total : 16;
  return (
    <SplitPane
      startLabel={label}
      endLabel="Content"
      collapseBelow="0rem"
      startMin="11rem"
      endMin="36rem"
      storageKey={null}
      defaultSize={`${size}%`}
      start={drawer}
      end={children}
      onSizeChange={(width) => {
        if (root.type !== "split" || !Number.isFinite(total)) return;
        const next = (total * width) / window.innerWidth;
        // Keep the reader fixed while there is room, just like dragging Mail's first divider.
        const middle = Math.max(
          (total *
            17 *
            parseFloat(getComputedStyle(document.documentElement).fontSize)) /
            window.innerWidth,
          nav + list - next,
        );
        try {
          localStorage.setItem(
            mailLayoutKey,
            JSON.stringify({
              ...layout,
              root: { ...root, sizes: [next, middle, total - next - middle] },
            }),
          );
        } catch {
          /* Private browsing can disable persistence. */
        }
      }}
    />
  );
}
