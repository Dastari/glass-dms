import { BrandLogo, type BrandSource } from "glass-ux/brand";
import { useAppearance } from "glass-ux/appearance";
import { useEffect, useRef } from "react";

const envelope: BrandSource = {
  id: "glassMail",
  viewBox: "0 0 32 32",
  primary: [{ d: "M8 0H24Q32 0 32 8V24Q32 32 24 32H8Q0 32 0 24V8Q0 0 8 0Z" }],
  primaryGradient: {
    to: [0.2, 1],
    stops: [{ offset: 0, opacity: 0.76 }, { offset: 1 }],
  },
  secondary: [
    {
      d: "M8.5 7h15Q27.5 7 27.5 11v10q0 4-4 4h-15q-4 0-4-4V11q0-4 4-4ZM7.3 9.5l8 5.9q.7.5 1.4 0l8-5.9Q24.3 9 23.5 9h-15q-.8 0-1.2.5ZM6.5 11.6V21q0 2 2 2h15q2 0 2-2v-9.4l-7.6 5.5q-1.9 1.4-3.8 0Z",
    },
  ],
};

export function MailLogo() {
  const ref = useRef<SVGSVGElement>(null);
  const { appearance, resolvedMode } = useAppearance();
  useEffect(() => {
    // Glass UX applies the palette to the document in its provider's effect.
    const frame = requestAnimationFrame(() => {
      const svg = ref.current;
      const link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
      if (!svg || !link) return;
      const icon = svg.cloneNode(true) as SVGSVGElement;
      icon.setAttribute("xmlns", "http://www.w3.org/2000/svg");
      const stops = svg.querySelectorAll("stop");
      icon
        .querySelectorAll("stop")
        .forEach((stop, i) =>
          stop.setAttribute("stop-color", getComputedStyle(stops[i]).stopColor),
        );
      icon
        .querySelector('[data-tone="secondary"]')!
        .setAttribute(
          "fill",
          getComputedStyle(svg.querySelector('[data-tone="secondary"]')!).fill,
        );
      link.href = "data:image/svg+xml," + encodeURIComponent(icon.outerHTML);
    });
    return () => cancelAnimationFrame(frame);
  }, [appearance, resolvedMode]);
  return (
    <BrandLogo
      source={envelope}
      ref={ref}
      className="mail-logo"
      fillRule="evenodd"
      tones="palette"
    />
  );
}
