/// <reference types="vite/client" />
import { useCallback, useEffect, useRef, useState } from "react";
import { ButtonLink } from "glass-ux/button-link";
import { Button, ButtonGroup } from "glass-ux/button";
import { Menu } from "glass-ux/menu";
import {
  IconChevronDown,
  IconEye,
  IconPrinter,
  IconZoomIn,
  IconZoomOut,
} from "glass-ux/icons";
import { toast } from "glass-ux/toast";
import { Lightbox } from "glass-ux/lightbox";
import { Spinner } from "glass-ux/spinner";
import { AudioPlayer, VideoPlayer } from "glass-ux/media-player";
import { FileIcon, fileKind } from "glass-ux/file-icon";
import { ChevronLeft, ChevronRight, Download } from "lucide-react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import worker from "pdfjs-dist/build/pdf.worker.min.mjs?url";

function PdfPages({
  bytes,
  failed,
}: {
  bytes: Uint8Array;
  failed: () => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [doc, setDoc] = useState<PDFDocumentProxy>();
  const [page, setPage] = useState(1);
  const [zoom, setZoom] = useState(0);
  useEffect(() => {
    let stopped = false;
    let destroy: (() => void) | undefined;
    void import("pdfjs-dist")
      .then(async (pdf) => {
        if (stopped) return;
        pdf.GlobalWorkerOptions.workerSrc = worker;
        const task = pdf.getDocument({
          data: bytes.slice(),
          useWasm: false,
          useWorkerFetch: false,
          maxImageSize: 16_000_000,
        });
        destroy = () => void task.destroy();
        const document = await task.promise;
        if (!stopped) setDoc(document);
      })
      .catch(() => {
        if (!stopped) failed();
      });
    return () => {
      stopped = true;
      destroy?.();
    };
  }, [bytes, failed]);
  useEffect(() => {
    if (!doc) return;
    let stopped = false;
    let cancel: (() => void) | undefined;
    void doc
      .getPage(page)
      .then(async (p) => {
        if (stopped || !canvas.current) return;
        const c = canvas.current;
        const size = p.getViewport({ scale: 1 });
        const viewport = p.getViewport({
          scale: Math.min(2, 2048 / Math.max(size.width, size.height)),
        });
        c.width = Math.ceil(viewport.width);
        c.height = Math.ceil(viewport.height);
        const task = p.render({ canvas: c, viewport });
        cancel = () => task.cancel();
        await task.promise;
      })
      .catch(() => {
        if (!stopped) failed();
      });
    return () => {
      stopped = true;
      cancel?.();
    };
  }, [doc, page, failed]);
  if (!doc) return <p role="status">Opening PDF…</p>;
  return (
    <div className="pdf-pages">
      <div className="pdf-controls">
        {doc.numPages > 1 && (
          <>
            <Button
              variant="ghost"
              aria-label="Previous page"
              icon={<ChevronLeft />}
              disabled={page === 1}
              onClick={() => setPage(page - 1)}
            />
            <span>
              {page} / {doc.numPages}
            </span>
            <Button
              variant="ghost"
              aria-label="Next page"
              icon={<ChevronRight />}
              disabled={page === doc.numPages}
              onClick={() => setPage(page + 1)}
            />
          </>
        )}
        <Button
          variant="ghost"
          size="sm"
          aria-label="Zoom out PDF"
          icon={<IconZoomOut />}
          disabled={zoom === 0}
          onClick={() => setZoom(zoom - 1)}
        />
        <Button
          variant="ghost"
          size="sm"
          aria-label="Fit PDF page"
          onClick={() => setZoom(0)}
        >
          {zoom ? 100 + zoom * 50 + "%" : "Fit"}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          aria-label="Zoom in PDF"
          icon={<IconZoomIn />}
          disabled={zoom === 4}
          onClick={() => setZoom(zoom + 1)}
        />
      </div>
      <div className="pdf-sheet" key={page}>
        <canvas
          aria-label={"PDF page " + page}
          ref={canvas}
          style={
            zoom
              ? {
                  width: 100 + zoom * 50 + "%",
                  maxWidth: "none",
                  maxHeight: "none",
                }
              : undefined
          }
        />
      </div>
    </div>
  );
}

// Never navigate to untrusted data or render HTML, SVG or scripts as documents.
function media(bytes: Uint8Array, name: string) {
  const header = String.fromCharCode(...bytes.subarray(0, 16));
  if (header.startsWith("%PDF-")) return "application/pdf";
  if (header.startsWith("\x89PNG\r\n\x1a\n")) return "image/png";
  if (header.startsWith("\xff\xd8\xff")) return "image/jpeg";
  if (header.startsWith("GIF8")) return "image/gif";
  if (header.startsWith("RIFF") && header.slice(8, 12) === "WEBP")
    return "image/webp";
  if (header.startsWith("RIFF") && header.slice(8, 12) === "WAVE")
    return "audio/wav";
  if (header.slice(4, 8) === "ftyp") {
    if (["avif", "avis"].includes(header.slice(8, 12))) return "image/avif";
    return /\.m4a$/i.test(name) ? "audio/mp4" : "video/mp4";
  }
  if (header.startsWith("\x1a\x45\xdf\xa3"))
    return /\.weba$/i.test(name) ? "audio/webm" : "video/webm";
  if (header.startsWith("OggS"))
    return /\.ogv$/i.test(name) ? "video/ogg" : "audio/ogg";
  if (header.startsWith("fLaC")) return "audio/flac";
  if (
    header.startsWith("ID3") ||
    (bytes[0] === 255 && (bytes[1] & 224) === 224)
  )
    return "audio/mpeg";
  if (
    /\.(txt|csv|md|json|log|ics|xml|vcard|vcf)$/i.test(name) ||
    (!bytes.includes(0) && bytes.length < 65536)
  )
    return "text/plain";
  return "";
}
type Preview = { type: string; url: string; bytes: Uint8Array };
function Content({ href, name }: { href: string; name: string }) {
  const [preview, setPreview] = useState<Preview>();
  const [unavailable, fail] = useState(false);
  const failed = useCallback(() => fail(true), []);
  useEffect(() => {
    const controller = new AbortController();
    let url = "";
    void fetch(href, { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) throw Error();
        const bytes = new Uint8Array(await response.arrayBuffer());
        if (controller.signal.aborted) return;
        const type = media(bytes, name);
        if (!type) throw Error();
        if (
          type.startsWith("image/") ||
          type.startsWith("audio/") ||
          type.startsWith("video/")
        ) {
          url = URL.createObjectURL(new Blob([bytes], { type }));
        }
        setPreview({ type, url, bytes });
      })
      .catch(() => {
        if (!controller.signal.aborted) fail(true);
      });
    return () => {
      controller.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [href, name]);
  if (unavailable)
    return (
      <p role="status">Preview unavailable. Download the file to open it.</p>
    );
  if (!preview) return <Spinner label="Loading preview" />;
  const { type, url, bytes } = preview;
  if (type === "application/pdf")
    return <PdfPages bytes={bytes} failed={failed} />;
  if (type.startsWith("image/"))
    return <img src={url} alt={name} onError={failed} />;
  if (type.startsWith("video/"))
    return <VideoPlayer fill title={name} src={url} />;
  if (type.startsWith("audio/"))
    return (
      <div className="audio-preview">
        <FileIcon kind="audio" size="2xl" />
        <strong>{name}</strong>
        <AudioPlayer title={name} src={url} />
      </div>
    );
  return (
    <pre tabIndex={0}>
      {new TextDecoder().decode(bytes.subarray(0, 1048576))}
      {bytes.length > 1048576
        ? "\n… Preview limited to 1 MiB. Download for the complete file."
        : ""}
    </pre>
  );
}
// Only print decoded pixels or literal text. Never navigate a frame to a
// message-provided document or interpolate sender-controlled markup.
async function printAttachment(href: string, name: string) {
  const frame = document.createElement("iframe");
  frame.title = "Attachment print view";
  frame.style.cssText =
    "position:fixed;width:0;height:0;border:0;inset:0;pointer-events:none";
  frame.tabIndex = -1;
  document.body.append(frame);
  let url = "";
  let timer: number | undefined;
  function dispose() {
    clearTimeout(timer);
    frame.remove();
    if (url) URL.revokeObjectURL(url);
  }
  try {
    const view = frame.contentWindow!;
    const doc = view.document;
    doc.title = name;
    doc.body.style.margin = "0";
    const response = await fetch(href);
    if (!response.ok) throw Error();
    const bytes = new Uint8Array(await response.arrayBuffer());
    const type = media(bytes, name);
    if (type === "text/plain") {
      const text = doc.createElement("pre");
      text.style.cssText = "white-space:pre-wrap;overflow-wrap:anywhere";
      text.textContent = new TextDecoder().decode(bytes);
      doc.body.append(text);
    } else if (type.startsWith("image/")) {
      const image = doc.createElement("img");
      image.style.cssText =
        "display:block;max-width:100%;max-height:98vh;margin:auto";
      url = URL.createObjectURL(new Blob([bytes], { type }));
      image.src = url;
      doc.body.append(image);
      await image.decode();
    } else if (type === "application/pdf") {
      const pdf = await import("pdfjs-dist");
      pdf.GlobalWorkerOptions.workerSrc = worker;
      const task = pdf.getDocument({
        data: bytes,
        useWasm: false,
        useWorkerFetch: false,
        maxImageSize: 16_000_000,
      });
      try {
        const file = await task.promise;
        // Bound the total canvas allocation, including long or malformed PDFs.
        let pixels = 48_000_000;
        if (file.numPages > 100) throw Error();
        for (let i = 1; i <= file.numPages; i++) {
          const page = await file.getPage(i);
          const size = page.getViewport({ scale: 1 });
          const viewport = page.getViewport({
            scale: Math.min(2, 2048 / Math.max(size.width, size.height)),
          });
          const canvas = doc.createElement("canvas");
          canvas.width = Math.ceil(viewport.width);
          canvas.height = Math.ceil(viewport.height);
          pixels -= canvas.width * canvas.height;
          if (pixels < 0) throw Error();
          canvas.style.cssText =
            "display:block;max-width:100%;max-height:98vh;margin:auto";
          if (i > 1) canvas.style.breakBefore = "page";
          doc.body.append(canvas);
          await page.render({ canvas, viewport }).promise;
          page.cleanup();
        }
      } finally {
        await task.destroy();
      }
    } else throw Error();
    view.addEventListener("afterprint", dispose, { once: true });
    timer = window.setTimeout(dispose, 300000);
    view.print();
  } catch {
    dispose();
    toast.danger(
      "Could not print this attachment. Download it to open in another app.",
    );
  }
}

export type PreviewFile = {
  name: string;
  href: string;
  mime?: string | null;
  size?: number;
};
export function isPicture(file: Pick<PreviewFile, "name" | "mime">) {
  return fileKind(file) === "image";
}

function Thumbnail({ file }: { file: PreviewFile }) {
  const [failed, setFailed] = useState(false);
  return isPicture(file) && !failed ? (
    <img
      className="attachment-thumb"
      loading="lazy"
      src={file.href}
      alt=""
      onError={() => setFailed(true)}
    />
  ) : (
    <FileIcon name={file.name} mime={file.mime} />
  );
}

export function Attachment({
  file,
  onPreview,
}: {
  file: PreviewFile;
  onPreview: () => void;
}) {
  const { name, href } = file;
  return (
    <ButtonGroup attached className="mail-attachment">
      <ButtonLink
        icon={<Thumbnail file={file} />}
        href={href}
        aria-haspopup="dialog"
        onClick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
          e.preventDefault();
          onPreview();
        }}
      >
        {name}
      </ButtonLink>
      <Menu.Root>
        <Menu.Trigger
          render={
            <Button
              icon={<IconChevronDown />}
              aria-label={"More options for " + name}
            />
          }
        />
        <Menu.Popup align="end">
          <Menu.Item icon={<IconEye />} onClick={onPreview}>
            Preview
          </Menu.Item>
          <Menu.LinkItem icon={<Download />} href={href} download closeOnClick>
            Download
          </Menu.LinkItem>
          <Menu.Item
            icon={<IconPrinter />}
            onClick={() => void printAttachment(href, name)}
          >
            Print
          </Menu.Item>
        </Menu.Popup>
      </Menu.Root>
    </ButtonGroup>
  );
}

// The thumbnail strip takes image URLs. Only fixed labels and colors enter this SVG.
function tile(file: PreviewFile) {
  const kind = fileKind(file);
  const [label, color] = (
    {
      pdf: ["PDF", "#bc4351"],
      audio: ["Audio", "#8c52b6"],
      video: ["Video", "#395f89"],
      spreadsheet: ["Sheet", "#238069"],
      presentation: ["Slides", "#b35a31"],
      text: ["TXT", "#46749a"],
      archive: ["ZIP", "#876731"],
      document: ["Doc", "#395caa"],
    } as Record<string, string[]>
  )[kind] ?? ["File", "#576478"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96"><rect width="96" height="96" fill="${color}"/><path d="M30 12h26l11 11v29H30Z" fill="white" opacity=".88"/><path d="M56 12v11h11M37 33h23M37 41h17" stroke="${color}" stroke-width="3" fill="none"/><text x="48" y="79" text-anchor="middle" font-family="sans-serif" font-size="19" font-weight="600" fill="white">${label}</text></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

export function AttachmentPreview({
  files,
  initialIndex,
  onClose,
}: {
  files: PreviewFile[];
  initialIndex: number;
  onClose: () => void;
}) {
  const [index, setIndex] = useState(initialIndex);
  const images = files.map((file) => ({
    id: file.href,
    alt: file.name,
    src: isPicture(file) ? file.href : tile(file),
    content: isPicture(file) ? undefined : (
      <div key={file.href} className="attachment-preview">
        <Content href={file.href} name={file.name} />
      </div>
    ),
  }));
  return (
    <Lightbox
      open
      images={images}
      index={index}
      onIndexChange={setIndex}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      labels={{
        previous: "Previous attachment",
        next: "Next attachment",
        thumbnails: "Attachments",
        show: (filename) => filename,
        shown: ({ index, total, alt }) =>
          `Attachment ${index} of ${total}: ${alt}`,
      }}
      renderInfo={(_, i) => {
        const file = files[i];
        return (
          <div className="attachment-info">
            <FileIcon name={file.name} mime={file.mime} size="xl" />
            <strong>{file.name}</strong>
            <span>
              {file.mime && file.mime !== "application/octet-stream"
                ? file.mime
                : fileKind(file)}
            </span>
            {file.size !== undefined && (
              <span>{file.size.toLocaleString()} bytes</span>
            )}
          </div>
        );
      }}
      actions={(_, i) => {
        const file = files[i];
        return (
          <>
            {["pdf", "text", "image", "code", "data"].includes(
              fileKind(file),
            ) && (
              <Button
                size="sm"
                variant="ghost"
                icon={<IconPrinter />}
                aria-label="Print"
                onClick={() => void printAttachment(file.href, file.name)}
              />
            )}
            <ButtonLink
              size="sm"
              variant="ghost"
              href={file.href}
              icon={<Download />}
              aria-label="Download"
              download
            >
              <span className="download-label">Download</span>
            </ButtonLink>
          </>
        );
      }}
    />
  );
}
