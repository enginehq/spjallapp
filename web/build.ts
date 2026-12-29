// Puts the page together: dist/ is what the server hands out, and nothing else is needed.
import { build } from "esbuild";
import { cp, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises";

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

// Whose work is in it, and on what terms. LiveKit comes with everything it needs already inside,
// so these are all packages that are not only there for building.
const { packages } = JSON.parse(await readFile("package-lock.json", "utf8"));
let licences = "The page of Spjallapp's call links, AGPL-3.0-only, with these in it:\n";
for (const [folder, { version, license, dev }] of Object.entries<Record<string, string>>(packages)) {
  if (!folder || dev) continue;
  const file = (await readdir(folder)).find((file) => /^licen[cs]e/i.test(file));
  const text = file ? await readFile(`${folder}/${file}`, "utf8") : "";
  const name = folder.replace("node_modules/", "");
  licences += `\n${"=".repeat(80)}\n${name} ${version}, ${license}\n\n${text}`;
}
await writeFile("dist/licences.txt", licences);
for (const [file, { bytes }] of Object.entries(metafile.outputs)) console.log(`${file} ${Math.round(bytes / 1024)} KB`);
