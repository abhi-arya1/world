import { defineConfig } from "astro/config";
import tailwindcss from "@tailwindcss/vite";
import nimbus, {
  defineConfig as defineNimbusConfig,
} from "@cloudflare/nimbus-docs";
import { tableScroll } from "@cloudflare/nimbus-docs/markdown";

const nimbusConfig = defineNimbusConfig({
  site: "https://world.abhia.dev",
  title: "World",
  description:
    "Your real apps, your real logins, on your own Mac and Linux machines. World is the malleable OS layer built for agents.",
  locale: "en",
  homeLabel: "Docs",
  github: "https://github.com/abhi-arya1/world",
  editPattern: "https://github.com/abhi-arya1/world/edit/main/site/{path}",
  socialImageAlt: "World documentation",
  sidebar: {
    items: [
      {
        label: "Start here",
        items: ["docs", "docs/getting-started"],
      },
      {
        label: "Core",
        items: ["docs/displays", "docs/world-app", "docs/agents"],
      },
      {
        label: "Remote & Mobile",
        items: ["docs/tailscale", "docs/mobile"],
      },
      {
        label: "Customize & Reference",
        items: ["docs/customization", "docs/benchmarks", "docs/cli-reference", "docs/telemetry", "docs/changelog"],
      },
    ],
  },
});

export default defineConfig({
  output: "static",
  vite: {
    plugins: [tailwindcss()],
  },
  prefetch: {
    prefetchAll: true,
    defaultStrategy: "hover",
  },
  integrations: [
    nimbus(nimbusConfig, {
      rules: {
        "nimbus/frontmatter-shape": "error",
        "nimbus/internal-link": "error",
      },
      markdown: {
        hastPlugins: [tableScroll()],
        features: { headingAttributes: true },
      },
    }),
  ],
});
