import { bindings, defineConfig } from "cf/config"

export default defineConfig(({ mode }) => {
  const local = mode === "development" || mode === "test"
  return {
    // Engine Apps account.
    accountId: "6b488a643993a16bf76344bb1e94d0b4",
    worker: {
      name: "spjallapp",
      compatibilityDate: "2026-12-15",
      entrypoint: "./src/worker.ts",
      // The privacy page says that nobody writes down who comes.
      observability: { enabled: false },
      assets: { notFoundHandling: "404-page", runWorkerFirst: ["/mac/*", "/windows/*", "/android/*", "/linux-x86_64/*", "/linux-aarch64/*"] },
      ...(local ? {} : { domains: ["spjall.app", "www.spjall.app"], workersDev: false }),
      env: {
        // Releases, put there by scripts/publish-mac.sh and scripts/publish-others.sh.
        UPDATES: bindings.r2({ name: "spjallapp-updates" }),
      },
    },
  }
})
