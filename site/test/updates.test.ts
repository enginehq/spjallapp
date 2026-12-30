import { env, exports } from "cloudflare:workers"
import { expect, it } from "vitest"

const archive = "Spjallapp-1.0.0-1-macOS.zip"
const source = "Spjallapp-1.0.0-1-source.tar.gz"
const get = (path: string, init?: RequestInit) =>
  exports.default!.fetch(`https://spjallapp.test${path}`, { redirect: "manual", ...init })

it("says so while nothing is released", async () => {
  for (const path of ["/mac/appcast.xml", "/mac/download", "/mac/source", `/mac/releases/${archive}`]) {
    const answer = await get(path)
    expect([path, answer.status, answer.headers.get("cache-control")]).toEqual([path, 404, "no-store"])
  }
})

it("hands out the feed, the newest app and its source, also in pieces", async () => {
  await env.UPDATES.put("mac/appcast.xml", "<rss/>")
  await env.UPDATES.put(`mac/releases/${archive}`, "0123456789")
  await env.UPDATES.put(`mac/releases/${source}`, "source")
  await env.UPDATES.put("mac/latest.json", JSON.stringify({ archive, source }))
  const feed = await get("/mac/appcast.xml")
  expect([feed.status, feed.headers.get("cache-control"), await feed.text()]).toEqual([200, "public, max-age=60", "<rss/>"])
  const app = await get("/mac/download")
  expect([app.status, app.headers.get("location")]).toEqual([302, `/mac/releases/${archive}`])
  expect((await get("/mac/source")).headers.get("location")).toBe(`/mac/releases/${source}`)
  const whole = await get(`/mac/releases/${archive}`)
  expect([whole.headers.get("content-type"), whole.headers.get("content-length"), await whole.text()]).toEqual(["application/zip", "10", "0123456789"])
  const part = await get(`/mac/releases/${archive}`, { headers: { range: "bytes=2-5" } })
  expect([part.status, part.headers.get("content-range"), await part.text()]).toEqual([206, "bytes 2-5/10", "2345"])
  const again = await get(`/mac/releases/${archive}`, { headers: { "if-none-match": whole.headers.get("etag")! } })
  expect(again.status).toBe(304)
  const head = await get(`/mac/releases/${archive}`, { method: "HEAD" })
  expect([head.status, head.headers.get("content-length"), await head.text()]).toEqual([200, "10", ""])
})

it("leads nowhere else, whatever the list says", async () => {
  await env.UPDATES.put("mac/latest.json", JSON.stringify({ archive: "//elsewhere.test/x.zip" }))
  expect((await get("/mac/download")).status).toBe(404)
})

it("shows nothing else and takes nothing in", async () => {
  await env.UPDATES.put("mac/latest.json", JSON.stringify({ archive }))
  for (const path of ["/mac/latest.json", "/mac/releases/other.zip", "/mac/releases/..%2Fappcast.xml", "/mac/", "/mac/constructor"]) {
    expect([path, (await get(path)).status]).toEqual([path, 404])
  }
  expect((await get("/mac/appcast.xml", { method: "PUT", body: "x" })).status).toBe(405)
})
