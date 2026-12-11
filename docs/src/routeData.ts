import { defineRouteMiddleware } from "@astrojs/starlight/route-data";
import { getCollection } from "astro:content";

// The glossary entries are rendered by a component, so their headings are not
// in the glossary page's table of contents: it lists them instead.
export const onRequest = defineRouteMiddleware(async (context) => {
  const route = context.locals.starlightRoute;
  if (!route.id.startsWith("reference/glossary")) return;

  route.toc = {
    minHeadingLevel: 2,
    maxHeadingLevel: 3,
    items: [
      { depth: 2, slug: "_top", text: "Overview", children: [] },
      ...(await getCollection("glossary"))
        .sort((entry1, entry2) =>
          entry1.data.defaultLabel.localeCompare(entry2.data.defaultLabel)
        )
        .map((entry) => ({
          depth: 2,
          slug: entry.id,
          text: entry.data.defaultLabel,
          children: [],
        })),
    ],
  };
});
