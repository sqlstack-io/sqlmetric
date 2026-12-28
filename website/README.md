# Website

The SQLMetric website: the homepage at `/` and the documentation at `/docs/`, built as one
[Astro Starlight](https://starlight.astro.build) site.

- `public/index.html` and `public/styles.css`: the homepage, plain static HTML and CSS. The build
  versions its `styles.css` link by content, so a changed stylesheet is never served from a stale cache.
- `src/content/docs/docs/`: the documentation pages (MDX). `src/sidebar.json` holds the sidebar.
  `STYLE.md` is the style guide for these pages.
- `src/components/`: the page layout, header and page title, replacing Starlight's defaults.
- `examples/shop/`: the project whose output the homepage and docs show. `setup.sql` creates its data:

  ```bash
  cd examples/shop
  python -c "import duckdb; duckdb.connect('shop.duckdb').execute(open('setup.sql').read())"
  sqlmetric query --metrics orders.revenue --group-by customer__region --target shop.duckdb
  ```

- `public/fonts/`: self-hosted fonts, each with its licence.

Requires Node 22.12 or newer.

```bash
npm install
npm run dev      # live preview
npm run build    # static site in dist/, including the search index
python3 scripts/check_docs_style.py
python3 scripts/check_links.py dist
```

The Website workflow runs the same checks on every change. It does not deploy.
