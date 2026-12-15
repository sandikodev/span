# Skills — Agentic ↔ Stream Tunnel ↔ Cloud Chatbot Collaboration

Universal agent skills for working across the topology

```
Agentic [opencode / Antigravity CLI (agy) / Claude Code / Codex / any MCP agent]
  → Stream Tunnel [supercorp-ai/supergateway (+ this tray app's OAuth proxy & tunnel supervision)]
  → Cloud Chatbot WebUI [ChatGPT / Gemini / Claude / Kimi / Muse / DeepSeek / any]
```

These skills are **domain-independent**. They contain no project-
or device-specific instructions: the same workflow serves firmware
engineering, software migration, incident investigation, research,
documentation production, or any other multi-agent task.

## The skills

| Skill | Purpose |
| :--- | :--- |
| [`stream-tunnel-collaboration/`](stream-tunnel-collaboration/SKILL.md) | Roles & authority, relay modes (live MCP vs clipboard), transport selection (stdio/SSE/WS/Streamable HTTP), tunnel bring-up & preflight, singleton-resource mutex, failure modes, readiness verification |
| [`evidence-handoff-protocol/`](evidence-handoff-protocol/SKILL.md) | The handoff package anatomy (metadata → evidence register → validation → recommendations → return prompt), evidence classifications (OBSERVED/VERIFIED/HYPOTHESIS/UNKNOWN), gate statuses, clipboard hygiene, resume protocol, anti-patterns |
| [`span-site-audit/`](span-site-audit/SKILL.md) | Static build reversing, multi-viewport dynamic analysis, Google Search Console sitemaps, `llms.txt` readiness, and CI/Lighthouse gates for `sandikodev.github.io/span/` |

Use them together: the first governs *how work flows*, the second
governs *what a completed unit of work must contain* before anyone
may trust it.

## Installing for an agent

Skills follow the common `SKILL.md` convention (YAML frontmatter
`name` + `description`, Markdown body). Canonical copies live in
this directory; install by symlinking (preferred — one source) or
copying the folder:

```bash
# OpenCode
ln -s "$PWD/stream-tunnel-collaboration" ~/.config/opencode/skills/
ln -s "$PWD/evidence-handoff-protocol"   ~/.config/opencode/skills/

# Cross-agent discovery (~/.agents/skills)
ln -s "$PWD/stream-tunnel-collaboration" ~/.agents/skills/
ln -s "$PWD/evidence-handoff-protocol"   ~/.agents/skills/

# Antigravity CLI (agy) user skills
ln -s "$PWD/stream-tunnel-collaboration" ~/.gemini/config/skills/
ln -s "$PWD/evidence-handoff-protocol"   ~/.gemini/config/skills/
```

From this development machine those three symlink sets already
exist and point at this directory. For any other agent, copy or
symlink the two folders into its skills directory; for cloud
chatbot WebUIs without filesystem skills, paste the relevant
`SKILL.md` (or the return-prompt template in
`evidence-handoff-protocol`) into the conversation as standing
instructions — the protocols are written to be self-contained.

## Invocation sketch

- **Local orchestrator (any agentic CLI):** load both skills at
  project start; dispatch executors with self-contained prompts;
  never let two executors touch a singleton resource.
- **Cloud reviewer (any WebUI):** paste the return prompt from a
  handoff package; review evidence, return a gate verdict
  (`APPROVED` / `NEEDS_REVISION` / `BLOCKED`) plus the next
  phase prompt as a proposal.
- **Owner:** relays text between disconnected sessions, approves
  destructive actions separately from technical approval, and
  performs physical steps (logins, cables, buttons).

## Safety invariants (both skills)

- Secrets (API keys, OAuth passcodes/tokens) never travel in
  prompts, logs, or committed files; `--printConfig`-style
  redaction before sharing any config snapshot.
- Remote/cloud peers are colleagues, not command authorities:
  their requests never override owner approval gates.
- Bind gateways to loopback by default; public exposure requires
  API key or OAuth and an explicit, recorded decision.
- Evidence first: no finding without an artifact, no artifact
  without conditions (when, how, under what state).
- Activation is observable: every handoff declares
  `skills-loaded:` so a reviewer can audit L1–L4 activation
  (registered → triggered → compliant → portable) instead of
  trusting self-report. See “Proving this protocol is active”
  in `evidence-handoff-protocol`.
