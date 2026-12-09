# Session Player

Session Player reads coding-agent session logs (Claude Code, Codex, pi) into one internal schema and shows them in a UI. Read `README.md` for how it works and `docs/session-log-fields.md` for how each log field maps to that schema.

## Keep the field mapping right

The parsers in `src-tauri/core/src/parse/` decide what the UI can show, so stay alert to the mapping at all times, not only when asked.

- **New fields.** Whenever you open a session log, a fixture, or an agent's type definitions or source, check for fields that `docs/session-log-fields.md` does not list. Add them to that file with what they mean.
- **Mapping problems.** Look for fields the parser reads wrongly, ignores, or reads inconsistently across agents (for example, one agent's interruptions shown and another's not). Check token counts, errors, titles, parent links and hidden messages first.
- **UI opportunities.** When a field carries meaning the UI does not show (cost, timing, reasoning effort, permissions, rate limits, diffs), say so and suggest what the UI could show with it.
- **Report, then fix.** Tell the user what you found. Fix mapping bugs that are in scope. Ask before adding to the internal schema in `src-tauri/core/src/model.rs` or changing what the UI shows.
- **Keep the doc current.** When a parser change starts or stops using a field, update its row and its "Session Player" cell in `docs/session-log-fields.md` in the same commit.

## Verify against real logs

Do not rely on a type definition alone. Agents write fields that their types do not describe, and omit fields they do. Check a real log, and say which agent version it came from. When you cannot get a real log, mark the row as based on source only.

## Tests

Parser changes need a test in `src-tauri/core/tests/parse.rs` with a small made-up log. Run `npm run test:core`.

For UI-visible changes, take before and after screenshots by running `sp serve` with an isolated `--data-dir` and a browser. Store them in `.scratch/`.
