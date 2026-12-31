import { env } from "cloudflare:workers"

/**
 * spjall.app. The pages are files in `public`; this is where the apps come from and look for updates.
 * It only reads: scripts/publish-mac.sh and scripts/publish-others.sh put releases in the bucket. The
 * apps trust the signature in what they read here, not this service. <system> is one of SYSTEMS.
 *
 *   GET /mac/appcast.xml             what Sparkle reads
 *   GET /<system>/latest.txt         what the other apps read: see crates/app/src/newer.rs
 *   GET /<system>/licences.txt       what others made that is in the app
 *   GET /<system>/download           leads to the newest app
 *   GET /<system>/source             leads to the source of it
 *   GET /<system>/releases/<file>    a release, or its source
 */
const SYSTEMS = ["mac", "windows", "android", "linux-x86_64", "linux-aarch64"]
const TEXT = "text/plain; charset=utf-8"
const FILES: Record<string, string> = { "latest.txt": TEXT, "licences.txt": TEXT }
const RELEASE = /^Spjallapp-\d+\.\d+\.\d+-\d+-(macOS\.zip|source\.tar\.gz|windows\.exe|android\.apk|linux-(x86_64|aarch64)(\.tar\.gz)?)$/
const KINDS: [string, string][] = [
  [".zip", "application/zip"],
  [".gz", "application/gzip"],
  [".apk", "application/vnd.android.package-archive"],
  ["", "application/octet-stream"],
]

const say = (status: number, words: string, headers: Record<string, string> = {}) =>
  new Response(`${words}\n`, { status, headers: { "cache-control": "no-store", ...headers } })

async function serve(request: Request, key: string, type: string, cache: string): Promise<Response> {
  const object: R2Object | R2ObjectBody | null = await env.UPDATES.get(key, {
    range: request.headers,
    onlyIf: request.headers,
  })
  if (!object) return say(404, "Not found")
  const headers = new Headers({
    "content-type": type,
    "cache-control": cache,
    "accept-ranges": "bytes",
    "x-content-type-options": "nosniff",
    etag: object.httpEtag,
  })
  if (!("body" in object)) return new Response(null, { status: 304, headers })
  const body = request.method === "HEAD" ? null : object.body
  const range = object.range as { offset?: number; length?: number } | undefined
  if (request.headers.has("range") && range?.length !== undefined) {
    const start = range.offset ?? 0
    headers.set("content-range", `bytes ${start}-${start + range.length - 1}/${object.size}`)
    headers.set("content-length", String(range.length))
    return new Response(body, { status: 206, headers })
  }
  headers.set("content-length", String(object.size))
  return new Response(body, { headers })
}

/** Leads to a file of the newest release. */
async function newest(system: string, which: "archive" | "source"): Promise<Response> {
  const list = await env.UPDATES.get(`${system}/latest.json`)
  const name = list && (await list.json<Partial<Record<string, string>>>())[which]
  if (!name || !RELEASE.test(name)) return say(404, "Nothing is released yet.")
  return say(302, name, { location: `/${system}/releases/${name}` })
}

export default {
  async fetch(request: Request): Promise<Response> {
    if (request.method !== "GET" && request.method !== "HEAD") return say(405, "Method not allowed", { allow: "GET, HEAD" })
    const [, system = "", what = "", name, ...more] = new URL(request.url).pathname.split("/")
    if (!SYSTEMS.includes(system) || more.length) return say(404, "Not found")
    if (name === undefined) {
      if (what === "download") return newest(system, "archive")
      if (what === "source") return newest(system, "source")
      const feed = system === "mac" && what === "appcast.xml" && "application/rss+xml; charset=utf-8"
      const type = feed || (Object.hasOwn(FILES, what) && FILES[what])
      return type ? serve(request, `${system}/${what}`, type, "public, max-age=60") : say(404, "Not found")
    }
    if (what !== "releases" || !RELEASE.test(name)) return say(404, "Not found")
    // A build is never replaced.
    const kind = KINDS.find(([end]) => name.endsWith(end))![1]
    return serve(request, `${system}/releases/${name}`, kind, "public, max-age=31536000, immutable")
  },
} satisfies ExportedHandler
