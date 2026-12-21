---
paths:
  - "AGENTS.md"
  - "CLAUDE.md"
  - ".claude/**/*.md"
  - "docs/decisions/**"
---

# Writing docs for agents

How to keep `AGENTS.md`, `.claude/rules/`, `.claude/skills/` and `docs/decisions/` useful. `crates/ams-repo-checks/tests/agent_docs.rs` enforces the parts a machine can check.

## What goes in

- Only what an agent can't work out from the code: exact commands, traps, invariants, decisions and their reasons. Test each line: if it were gone, would an agent get something wrong?
- No directory trees, dependency lists or architecture summaries. They go stale, and stale text is obeyed.
- Plain sentences with the reason and the scope. No capitals or "IMPORTANT" for emphasis; "never" only for real invariants.
- Exact commands in code blocks. Point to files by path instead of pasting code.
- Use one term per concept.

## Where it goes

| Content | Place |
|---|---|
| Rules for every task, and the map | `AGENTS.md` (`CLAUDE.md` only imports it) |
| Invariants of one area | A rule in `.claude/rules/` with `paths:` so it loads on those files |
| A repeatable procedure | A skill in `.claude/skills/<name>/SKILL.md`, with its trigger in the map |
| A decision and why | One file in `docs/decisions/`, numbered (`0001-…`): date, decision, reason |
| A rule with no exceptions | A test, not prose |

Every rule and skill gets a row in the map in `AGENTS.md` with an observable trigger ("when changing…").

## Budgets

| File | Budget |
|---|---|
| `AGENTS.md` | 200 lines, 24,000 bytes |
| Rule or skill reference | 500 lines, 50,000 bytes |
| Decision | Under 40 lines, 50,000 bytes |
| `SKILL.md` | 500 lines, about 5,000 tokens (20,000 bytes) |
| This guide | 60 lines, 6,000 bytes |

Split by topic when a file fills up. Headings don't skip levels. Past 100 lines, put a `## Contents` index near the start. Link skill references from their `SKILL.md`.

## Keeping it true

- Follow [Documenting](../../AGENTS.md#documenting) for additions and removals. Check the diff for stale or duplicate instructions before running the repo checks.
- After a model or tool change, compare the map and rules with the code and current tool docs. In disposable copies, compare fresh sessions before and after: add a saved preference, fix a mismatched installer version, plan a visual check, explain the test crate, dry-run a release, correct backup guidance, add a guide and try a 550-line log. Record loaded docs, diffs and check results. Keep external actions simulated.
- Personal memory holds only what is neither in the code nor in git and helps one person. Anything useful to every agent goes in these files.
