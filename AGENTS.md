# Repository instructions

## Work

- Production application source belongs in this repository root.
- Project-management artifacts and fleet state belong under ignored `temp/`.
- Work only in the assigned sibling branch clone. The root checkout is the
  landing seed and must remain untouched by workers.
- Read the assigned Ticket and every linked Spec before changing code.
- Deliver the narrow Ticket scope through every affected layer.
- Write a failing test for each behaviour before implementing it.
- Keep domain rules in Rust application and domain crates, not Vue components
  or Tauri commands.
- Keep the WebView least-privileged. Use typed Tauri commands and events.
- Run the Ticket gate before reporting `REVIEW-READY`.

## Engineering standards

- The standards in `~/code/kb/wiki/engineering/` are binding. Read the pages
  a change touches before writing it.
- A departure needs Sid's approval and an entry under "Approved overrides".
  A departure that is not listed there is a defect to fix.

### Approved overrides

- Tracker ids as product data. Kanban builds a tracker, so an identifier
  such as `KAN-T12` may appear where it is the product's own domain data:
  code, fixtures, and tests that model tickets.
- The exception stops there. An id that records which ticket, spec, or
  requirement prompted a change, a `DR-` requirement id included, stays
  out of code comments, test names, and commit messages.
- Actor columns. An entity table whose lifecycle events the timeline
  records with their actor needs no actor column of its own.
- Column order. A version column at the end of the substantive band
  conforms. New tables and rebuilds follow the band order, and no table is
  rebuilt only to reorder its columns.

## Commits

- Repository hooks enforce CSpell and the commit-message convention.
- Name no ticket, spec, requirement or issue id, and add no attribution
  trailers.
- Write an imperative, capitalised subject of at most 50 characters.
- Separate an optional why-focused body with a blank line and wrap it at 72.
- Keep one concern per commit.
- Keep hooks enabled and repair every failure before committing.

## Product boundaries

- Use Tauri 2, Vue 3, Tailwind 4, Rust, SQLite, and pnpm.
- Cargo owns Rust; pnpm owns frontend dependencies; `just` coordinates them.
- Keep Nx, Bun, Electron, and Canvas Kanban outside the product.
- The SmokeFree Surface board is the visual reference; its domain behaviour is
  not inherited.
