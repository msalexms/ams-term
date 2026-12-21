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
- English, one term per concept.

## Where it goes

| Content | Place |
|---|---|
| Rules for every task, and the map | `AGENTS.md` (`CLAUDE.md` only imports it) |
| Invariants of one area | A rule in `.claude/rules/` with `paths:` so it loads on those files |
| A repeatable procedure | A skill in `.claude/skills/<name>/SKILL.md`, with its trigger in the map |
| A decision and why | One file in `docs/decisions/`, numbered (`0001-…`): date, decision, reason, under 40 lines |
| A rule with no exceptions | A test, not prose |

Every rule and skill gets a row in the map in `AGENTS.md` with an observable trigger ("when changing…").

## Budgets

| File | Budget |
|---|---|
| `AGENTS.md` | 200 lines, 24,000 bytes |
| Rule, decision | 500 lines, 50 KB; a `## Contents` index past 100 lines |
| `SKILL.md` | 500 lines, about 5,000 tokens (20,000 bytes) |
| This guide | 60 lines |

A file that fills up is split by topic, not raised. Headings don't skip levels.

## Keeping it true

- Docs change in the same commit as the code they describe.
- Documenting includes pruning: remove what the change makes obsolete.
- A new rule enters on the second repeat of a mistake, with its reason, and only if a test can't catch it.
- After a model change, reread the rules written for the previous one.
- Personal memory holds only what is neither in the code nor in git and helps one person. Anything useful to every agent goes in these files.
