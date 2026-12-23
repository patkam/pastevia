import tailwindcss from "@tailwindcss/vite";
import { defineConfig, type Plugin } from "vite";
import snapshot from "./releases.json" with { type: "json" };
import { href, LANGS, PATHS, searchFile } from "./src/site.ts";

const pages: Plugin = {
  name: "pages",
  configureServer(server) {
    server.middlewares.use(async (request, response, next) => {
      const url = request.url?.split("?")[0] ?? "/";
      for (const lang of LANGS) {
        if (url === searchFile(lang)) {
          const { searchIndex } = await server.ssrLoadModule("/src/content.ts");
          response.setHeader("Content-Type", "application/json");
          return response.end(JSON.stringify(searchIndex(lang)));
        }
        const path = PATHS.find((p) => href(lang, p) === url);
        if (path) {
          const { render } = await server.ssrLoadModule("/src/view.tsx");
          const assets = {
            css: ["/src/site.css"],
            js: ["/@vite/client", "/src/client.ts"],
            csp: false,
          };
          response.setHeader("Content-Type", "text/html; charset=utf-8");
          return response.end(render(lang, path, snapshot, assets));
        }
      }
      next();
    });
  },
};

export default defineConfig({
  root: import.meta.dirname,
  appType: "custom",
  plugins: [tailwindcss(), pages],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    manifest: "manifest.json",
    rolldownOptions: { input: ["src/client.ts", "src/site.css"] },
  },
});
