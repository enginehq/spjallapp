import { env } from "cloudflare:workers"

/**
 * spjall.app. The pages are files in `public`; this is where the Mac app comes from and looks for
 * updates. It only reads: scripts/publish-mac.sh puts releases in the bucket. The app trusts the
 * signature in the feed and Apple's notarization, not this service.
 *
 *   GET /mac/appcast.xml        what Sparkle reads
 *   GET /mac/licences.txt       what others made that is in the app
 *   GET /mac/download           leads to the newest app
 *   GET /mac/source             leads to the source of it
 *   GET /mac/releases/<file>    a release, or its source
 */
const FILES: Record<string, string> = {
  "/mac/appcast.xml": "application/rss+xml; charset=utf-8",
  "/mac/licences.txt": "text/plain; charset=utf-8",
}
const RELEASE = /^Spjallapp-\d+\.\d+\.\d+-\d+-(macOS\.zip|source\.tar\.gz)$/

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
async function newest(which: "archive" | "source"): Promise<Response> {
  const list = await env.UPDATES.get("mac/latest.json")
  const name = list && (await list.json<Partial<Record<string, string>>>())[which]
  if (!name || !RELEASE.test(name)) return say(404, "Nothing is released yet.")
  return say(302, name, { location: `/mac/releases/${name}` })
}

export default {
  async fetch(request: Request): Promise<Response> {
    if (request.method !== "GET" && request.method !== "HEAD") return say(405, "Method not allowed", { allow: "GET, HEAD" })
    const path = new URL(request.url).pathname
    if (path === "/mac/download") return newest("archive")
    if (path === "/mac/source") return newest("source")
    const type = FILES[path]
    if (type) return serve(request, path.slice(1), type, "public, max-age=60")
    const name = path.startsWith("/mac/releases/") ? path.slice("/mac/releases/".length) : ""
    if (!RELEASE.test(name)) return say(404, "Not found")
    // A build is never replaced.
    const kind = name.endsWith(".zip") ? "application/zip" : "application/gzip"
    return serve(request, `mac/releases/${name}`, kind, "public, max-age=31536000, immutable")
  },
} satisfies ExportedHandler
