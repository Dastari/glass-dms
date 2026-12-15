import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwind from "@tailwindcss/vite";
import { glassUx } from "glass-ux/vite";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
export default defineConfig({
  plugins: [
    react(),
    tailwind(),
    glassUx(),
    {
      name: "mail-shell",
      apply: "build",
      enforce: "post",
      generateBundle(_, bundle) {
        const worker = readFileSync("src/worker.js", "utf8");
        const page = String(bundle["index.html"].source);
        const entry = Array.from(
          page.matchAll(/(?:href|src)="(\/assets\/[^"]+)"/g),
          (m) => m[1],
        );
        const hash = createHash("sha256").update(page).update(worker);
        for (const file of [
          "manifest.webmanifest",
          "favicon.svg",
          "mail-180.png",
          "mail-192.png",
          "mail-512.png",
          "mail-maskable.png",
        ])
          hash.update(readFileSync("public/" + file));
        this.emitFile({
          type: "asset",
          fileName: "sw.js",
          source: worker
            .replace("__VERSION__", hash.digest("hex").slice(0, 16))
            .replace("__ENTRY__", JSON.stringify(entry)),
        });
      },
    },
  ],
  // Keep the canvas and its async layout engine in the same versioned asset.
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: "topology", test: /glass-ux\/dist\/ui\/topology\// },
          ],
        },
      },
    },
  },
  server: { proxy: { "/api": "http://localhost:8080" } },
});
