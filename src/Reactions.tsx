import { Tooltip } from "glass-ux/tooltip";
import { Button } from "glass-ux/button";
import { ContextMenu } from "glass-ux/context-menu";
import { Menu } from "glass-ux/menu";
import { Dialog } from "glass-ux/dialog";
import { EmojiPicker } from "glass-ux/emoji-picker";
import { SmilePlus } from "lucide-react";
import { useState } from "react";

const defaults = ["👍", "❤️", "😂", "🎉"];
export function useReactions(account: string) {
  const key = "glass-reactions:" + account;
  const [counts, setCounts] = useState<Record<string, number>>(() => {
    try {
      const stored = JSON.parse(localStorage.getItem(key) || "{}");
      return Object.fromEntries(
        Object.entries(stored).filter(
          ([k, n]) => k.length <= 40 && typeof n === "number" && n > 0,
        ),
      ) as Record<string, number>;
    } catch {
      return {};
    }
  });
  function remember(emoji: string) {
    const next = { ...counts, [emoji]: (counts[emoji] || 0) + 1 };
    setCounts(next);
    try {
      localStorage.setItem(key, JSON.stringify(next));
    } catch {
      /* storage may be disabled */
    }
  }
  const recent = Object.keys(counts).sort((a, b) => counts[b] - counts[a]);
  return {
    remember,
    recent,
    quick: [...new Set([...recent, ...defaults])].slice(0, 4),
  };
}

export function ReactionBar({
  quick,
  send,
  more,
  context,
  disabled,
}: {
  quick: string[];
  send: (emoji: string) => void;
  more: () => void;
  context?: boolean;
  disabled: boolean;
}) {
  const M = context ? ContextMenu : Menu;
  return (
    <div
      className={context === undefined ? "quick-reactions" : "menu-reactions"}
      role="group"
      aria-label="Send an emoji reply to the author"
    >
      {[...quick, ""].map((emoji) => {
        const label = emoji
          ? "Send " + emoji + " to author"
          : "Choose reaction";
        const click = emoji ? () => send(emoji) : more;
        const icon = emoji ? (
          <span className="mail-emoji">{emoji}</span>
        ) : (
          <SmilePlus size={18} />
        );
        return (
          <Tooltip
            key={label}
            content={
              <span>
                {emoji ? (
                  <>
                    Send <span className="mail-emoji">{emoji}</span> to author
                  </>
                ) : (
                  label
                )}
              </span>
            }
          >
            {context === undefined ? (
              <Button
                size="sm"
                variant="ghost"
                aria-label={label}
                disabled={disabled}
                onClick={click}
              >
                {icon}
              </Button>
            ) : (
              <M.Item aria-label={label} disabled={disabled} onClick={click}>
                {icon}
              </M.Item>
            )}
          </Tooltip>
        );
      })}
    </div>
  );
}

export function ReactionPicker({
  recent,
  send,
  close,
}: {
  recent: string[];
  send: (emoji: string) => void;
  close: () => void;
}) {
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <Dialog.Popup size="sm">
        <Dialog.Header
          title="React to message"
          subtitle="Sends an email to the author"
          close
        />
        <Dialog.Body>
          <EmojiPicker
            autoFocus
            recent={recent.slice(0, 20)}
            onPick={({ emoji }) => {
              close();
              send(emoji);
            }}
          />
        </Dialog.Body>
      </Dialog.Popup>
    </Dialog.Root>
  );
}
