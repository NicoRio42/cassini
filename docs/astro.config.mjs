import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";
import { unified } from "@astrojs/markdown-remark";
import rehypeExternalLinks from "rehype-external-links";

// https://astro.build/config
export default defineConfig({
  integrations: [
    starlight({
      title: "Cassini",
      logo: {
        dark: "./src/assets/logo-dark.svg",
        light: "./src/assets/logo-light.svg",
      },
      social: [
        {
          icon: "github",
          label: "GitHub",
          href: "https://github.com/NicoRio42/cassini",
        },
      ],
      sidebar: [
        { label: "The what and the why", link: "/what-and-why" },
        {
          label: "Guides",
          items: [
            {
              label: "Installation and setup",
              slug: "guides/installation-and-setup",
            },
            {
              label: "Process a single LiDAR file",
              slug: "guides/single-tile",
            },
            { label: "Batch mode", slug: "guides/batch-mode" },
            { label: "Vector files", slug: "guides/vector-files" },
          ],
        },
        {
          label: "Reference",
          items: [
            {
              label: "CLI Reference",
              slug: "reference/cli-reference",
            },
            {
              label: "Configuration Reference",
              slug: "reference/configuration-reference",
            },
            { label: "Glossary", slug: "reference/glossary" },
          ],
        },
      ],
      favicon: "favicon.ico",
      components: {
        Head: "./src/components/Head.astro",
        Hero: "./src/components/Hero.astro",
      },
      customCss: ["./src/styles/custom.css"],
      routeMiddleware: "./src/routeData.ts",
    }),
  ],
  markdown: {
    processor: unified({
      rehypePlugins: [[rehypeExternalLinks, { target: "_blank" }]],
    }),
  },
});
