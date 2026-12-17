import { useState, useMemo, useEffect } from "react";
import DOMPurify from "dompurify";
import { useAppearance } from "glass-ux/appearance";

export function remapImages(
  html: string,
  lookup: (cid: string) => string | undefined,
) {
  const template = document.createElement("template");
  template.innerHTML = html;
  for (const image of template.content.querySelectorAll("img")) {
    const url = lookup(image.getAttribute("src")?.slice(4) || "");
    if (url) image.setAttribute("src", url);
    else image.replaceWith(image.alt);
  }
  return template.innerHTML;
}
export function cleanHtml(body: string) {
  const fragment = DOMPurify.sanitize(body, {
    RETURN_DOM_FRAGMENT: true,
    ALLOWED_TAGS: [
      "img",
      "font",
      "strike",
      "caption",
      "tfoot",
      "sup",
      "sub",
      "center",
      "small",
      "p",
      "div",
      "span",
      "br",
      "b",
      "strong",
      "s",
      "del",
      "h5",
      "h6",
      "em",
      "i",
      "u",
      "h1",
      "h2",
      "h3",
      "h4",
      "ul",
      "ol",
      "li",
      "table",
      "tbody",
      "thead",
      "tr",
      "td",
      "th",
      "blockquote",
      "pre",
      "code",
      "hr",
      "a",
    ],
    ALLOWED_ATTR: [
      "src",
      "type",
      "dir",
      "face",
      "color",
      "size",
      "alt",
      "width",
      "height",
      "valign",
      "title",
      "href",
      "style",
      "colspan",
      "rowspan",
      "align",
      "bgcolor",
      "cellspacing",
      "cellpadding",
    ],
    ADD_URI_SAFE_ATTR: [
      "type",
      "width",
      "height",
      "dir",
      "face",
      "color",
      "size",
      "valign",
      "colspan",
      "rowspan",
      "align",
      "bgcolor",
      "cellspacing",
      "cellpadding",
    ],
    ALLOW_DATA_ATTR: false,
    ALLOW_ARIA_ATTR: false,
    ALLOWED_URI_REGEXP: /^(https?:|mailto:|cid:)/i,
  });
  if (!fragment) return "";
  for (const image of fragment.querySelectorAll("img")) {
    const src = image.getAttribute("src") || "";
    if (!/^cid:[a-z0-9._+%@~-]+$/i.test(src)) image.replaceWith(image.alt);
    else image.setAttribute("src", "cid:" + src.slice(4));
  }
  for (const el of fragment.querySelectorAll("[src]:not(img)"))
    el.removeAttribute("src");
  const allowed =
    /^(width|height|max-width|vertical-align|font-family|color|background-color|text-align|font-(size|weight|style)|line-height|text-decoration|border(-(top|right|bottom|left))?(-collapse|-color|-style|-width|-radius)?|padding(-(left|right|top|bottom))?|margin(-(left|right|top|bottom))?)$/;
  for (const el of fragment.querySelectorAll<HTMLElement>("[style]")) {
    const clean = document.createElement("span").style;
    for (const key of Array.from(el.style)) {
      const value = el.style.getPropertyValue(key);
      if (
        allowed.test(key) &&
        !/(url|var|expression|attr|image)\s*\(/i.test(value)
      )
        clean.setProperty(key, value);
    }
    el.style.cssText = clean.cssText;
  }
  for (const a of fragment.querySelectorAll<HTMLAnchorElement>("a[href]")) {
    if (/^cid:/i.test(a.getAttribute("href") || "")) a.removeAttribute("href");
    a.target = "_blank";
    a.rel = "noopener noreferrer";
  }
  const root = document.createElement("div");
  root.append(fragment);
  return root.innerHTML;
}
// Only this sandboxed document receives reader colours. Quotes use cleanHtml directly.
export function HtmlMessage({
  body,
  dark,
  images = [],
}: {
  body: string;
  dark: boolean;
  images?: [string, string][];
}) {
  const markup = useMemo(() => cleanHtml(body), [body]);
  const sources = JSON.stringify(images);
  const [rendered, setRendered] = useState<{
    body: string;
    sources: string;
    html: string;
  }>();
  useEffect(() => {
    const controller = new AbortController();
    const urls = new Map<string, string>();
    const entries = JSON.parse(sources) as [string, string][];
    if (entries.length)
      void Promise.all(
        entries.map(async ([cid, path]) => {
          if (!markup.includes('src="cid:' + cid + '"')) return;
          try {
            const response = await fetch(path, { signal: controller.signal });
            if (!response.ok) return;
            const blob = await response.blob();
            if (!controller.signal.aborted)
              // A sandboxed frame has an opaque origin and cannot read parent blob URLs.
              urls.set(cid, await imagePreview(blob));
          } catch {
            /* Missing images keep their alternative text. */
          }
        }),
      ).then(() => {
        if (!controller.signal.aborted)
          setRendered({
            body,
            sources,
            html: remapImages(markup, (id) => urls.get(id)),
          });
      });
    return () => {
      controller.abort();
    };
  }, [body, sources, markup]);
  const { appearance } = useAppearance();
  const [ink, setInk] = useState<{ text: string; link: string }>();
  useEffect(() => {
    if (!dark) return;
    // Glass UX applies its palette to the root after the appearance render.
    const frame = requestAnimationFrame(() => {
      const probe = document.createElement("span");
      document.body.append(probe);
      function color(token: string) {
        probe.style.color = `var(--${token})`;
        return getComputedStyle(probe).color;
      }
      setInk({ text: color("fg"), link: color("accent-text") });
      probe.remove();
    });
    return () => cancelAnimationFrame(frame);
  }, [dark, appearance]);

  if (dark && !ink) return null;
  const colors =
    dark && ink
      ? `
    :root {color-scheme:dark;background:transparent}
    body {color:${ink.text};background:transparent}
    body * {background-color:transparent!important;color:inherit!important;border-color:color-mix(in srgb,currentColor 25%,transparent)!important}
    a[href] {color:${ink.link}!important;text-decoration:underline!important}
    a[href][style*="background-color"] {background-color:color-mix(in srgb,currentColor 16%,transparent)!important}
  `
      : "body{color:#202025;background:white}";
  return (
    <iframe
      key={colors}
      title="Email content"
      style={{ colorScheme: dark ? "dark" : "light" }}
      sandbox="allow-popups allow-popups-to-escape-sandbox"
      referrerPolicy="no-referrer"
      srcDoc={
        '<meta http-equiv="Content-Security-Policy" content="default-src &apos;none&apos;; img-src data:; style-src &apos;unsafe-inline&apos;"><style>body{font:17px/1.55 -apple-system,BlinkMacSystemFont,system-ui,sans-serif;overflow-wrap:anywhere;-webkit-font-smoothing:antialiased} table,img{max-width:100%}' +
        colors +
        "</style>" +
        (rendered?.body === body && rendered.sources === sources
          ? rendered.html
          : remapImages(markup, () => undefined))
      }
    />
  );
}
// Parse inert HTML so generating the alternative never requests linked images.
export function alternative(html: string) {
  const template = document.createElement("template");
  template.innerHTML = html;
  function text(node: Node): string {
    if (node.nodeType === Node.TEXT_NODE) return node.textContent || "";
    const children = Array.from(node.childNodes, text).join("");
    switch (node.nodeName) {
      case "TD":
      case "TH":
        return children + "\t";
      case "TR":
      case "DIV":
      case "P":
      case "H1":
      case "H2":
      case "H3":
        return children.trimEnd() + "\n";
      case "BR":
        return "\n";
      case "LI":
        return "• " + children.trim() + "\n";
      case "BLOCKQUOTE":
        return (
          children
            .trim()
            .split("\n")
            .map((line) => "> " + line)
            .join("\n") + "\n"
        );
      case "A": {
        const href = (node as HTMLAnchorElement).getAttribute("href");
        return href && href !== children
          ? children + " <" + href + ">"
          : children;
      }
      case "IMG":
        return (node as HTMLImageElement).alt;
      default:
        return children;
    }
  }
  return text(template.content).trimEnd();
}

export function escapeLines(text: string) {
  const span = document.createElement("span");
  span.textContent = text;
  return span.innerHTML.replace(/\r?\n/g, "<br>");
}
export async function imagePreview(blob: Blob) {
  // Only raster images with supported signatures can become inline MIME parts.
  const bytes = new Uint8Array(await blob.slice(0, 12).arrayBuffer());
  const head = String.fromCharCode(...bytes);
  const type = head.startsWith("\x89PNG\r\n\x1a\n")
    ? "image/png"
    : head.startsWith("\xff\xd8\xff")
      ? "image/jpeg"
      : /^GIF8[79]a/.test(head)
        ? "image/gif"
        : /^RIFF[\s\S]{4}WEBP/.test(head)
          ? "image/webp"
          : "";
  if (!type) throw Error("Choose a PNG, JPEG, GIF or WebP image.");
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob.slice(0, blob.size, type));
  });
}
