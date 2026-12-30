// Puts the page together: dist/ is what the server hands out, and nothing else is needed.
import { build } from "esbuild";
import { cp, mkdir, rm } from "node:fs/promises";

await rm("dist", { recursive: true, force: true });
await mkdir("dist");

const { metafile } = await build({
  entryPoints: { page: "src/main.ts", worker: "src/worker.ts" },
  outdir: "dist",
  bundle: true,
  minify: true,
  format: "esm",
  // The first Safari that can encrypt in this way, and others of its age.
  target: ["es2022", "safari16.4", "chrome110", "firefox117"],
  legalComments: "none",
  metafile: true,
});
for (const name of ["index.html", "style.css", "icon.svg"]) await cp(`src/${name}`, `dist/${name}`);
for (const [file, { bytes }] of Object.entries(metafile.outputs)) console.log(`${file} ${Math.round(bytes / 1024)} KB`);
