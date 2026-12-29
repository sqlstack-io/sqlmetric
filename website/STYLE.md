# Docs style guide

These rules apply to every page under `website/src/content/docs/`. Pages that follow them well:
`views.mdx`, `queries.mdx` and `metricflow.mdx`.

## Write for users

- Document what a user does, sees and must decide: commands, flags, config keys, defaults, limits,
  error codes and messages, output, exit codes, and the fix for each problem.
- Leave out how SQLMetric works inside: cache files and their formats, hashing, query
  planning and internal structures. Include a mechanism only when the user must act
  on it, and then say what to do.
- Never document behaviour you haven't checked in the source or with the real `sqlmetric` command.
  Paste real output, trimmed, in an `output` code block, which colours tables and numbers.

## Structure

- Lead with what the feature does and a short example: a command, a config block or the output a
  user sees.
- Organise sections around the user's tasks ("Join tables", "Share with a team"), not
  around the implementation.
- One topic per section. Put flags, config keys and codes in reference tables near the top or
  bottom, and details that rarely matter in a short "Details" or "Limitations" list at the end.
- Keep headings that other pages link to. Before renaming or removing one, run
  `grep -rn "<page>#" website/src` and update the links.

## Tables

- Use a table for anything that varies by warehouse: support, defaults and caveats.
  Don't write a paragraph for each one.
- Use tables for flags, config keys with defaults, exit codes, error codes and fields.
- Keep cells short. Put a long explanation in the text below the table.

## Sentences

- Write short, plain sentences in the present tense. One idea per sentence.
- Give a setting an example where it matters, with real output.
- Use neutral orders-style examples (orders, customers, products, payments).

## No history

- Describe the product as it is. Don't write "now", "no longer", "used to", "earlier releases",
  "as before", "upgrade note" or "previously". History belongs in `CHANGELOG.md`.
- Drop notes about legacy syntax and migrations from old versions once the error message itself
  tells the user what to do.

## Changing a page

- When a feature changes a page, edit the page into shape: put the new fact in the section it
  belongs to, update tables and examples, and remove what is no longer true. Don't append a
  paragraph to the end of a section or page.
- Don't repeat a rule that another page owns. Link to it instead, for example to
  `metrics#errors` for the error codes.

## Automated checks

Run `python3 website/scripts/check_docs_style.py` before opening a pull request (also enforced by
`.github/workflows/website.yml`):

- Page line budget: 450 lines by default (split or condense before raising a budget).
- Navigation `<Card>` descriptions: max 90 characters.
- No release-note or version-history phrases (`earlier versions`, `earlier releases`, `formerly`,
  `replaces the former`, `release note:`, `upgrade note:`).
