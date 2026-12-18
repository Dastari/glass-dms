import { useEffect } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "./api";
export function useBadge(identity: string, updated: number) {
  const { data, refetch } = useQuery({
    queryKey: ["badge", identity],
    queryFn: () => api<{ unread: number }>("badge"),
    retry: false,
    refetchInterval: 60000,
  });
  useEffect(() => {
    if (updated) void refetch();
  }, [updated, refetch]);
  useEffect(() => {
    const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    const original = icon?.href;
    return () => {
      if (icon && original) icon.href = original;
      void navigator.clearAppBadge?.().catch(() => {});
    };
  }, []);
  useEffect(() => {
    if (!data) return;
    const count = data.unread;
    void (
      count ? navigator.setAppBadge?.(count) : navigator.clearAppBadge?.()
    )?.catch(() => {});
    const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    if (!icon) return;
    if (!count) {
      icon.href = "/favicon.svg";
      return;
    }
    const label = count > 99 ? "99+" : String(count);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="31" height="24" y="6" rx="5" fill="#1961db"/><path d="M2 9L16 20 30 9" stroke="white" fill="none" stroke-width="2"/><rect x="6" width="26" height="21" rx="9" fill="#d9143f"/><text x="19" y="16" fill="white" font-family="Arial,sans-serif" font-size="${label.length === 3 ? 12 : 17}" font-weight="bold" text-anchor="middle">${label}</text></svg>`;
    icon.href = "data:image/svg+xml," + encodeURIComponent(svg);
  }, [data]);
}
