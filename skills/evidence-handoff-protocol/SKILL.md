---
name: evidence-handoff-protocol
description: Produce structured, evidence-first handoff packages between agents, sessions, and vendors (local orchestrator to cloud chatbot reviewer via stream tunnel or human clipboard relay). Use when one agent must return completed work for independent review, when resuming work in a fresh session/context, when passing prompts between OpenCode, Antigravity/agy, Claude Code, Codex, ChatGPT, Gemini, Claude, Kimi, DeepSeek, Muse or any other model, or whenever claims must be classified OBSERVED/VERIFIED/HYPOTHESIS/UNKNOWN with gate statuses and an owner-approval boundary.
---

# Evidence Handoff Protocol

## Overview

Agents forget; artifacts persist. This skill defines the package an
agent must produce when handing work to another agent, session,
vendor, or human reviewer — especially across a **stream tunnel**
(supergateway: local MCP/agents ↔ cloud WebUI) or a **clipboard
relay** (owner pastes text between sessions that cannot connect).
The package is a contract: it states what was done, what evidence
supports every significant claim, what was *not* done, and what
decision is being requested. A conversational summary is not a
handoff.

Pair this with `stream-tunnel-collaboration` for topology, roles,
transports, and execution discipline. This skill governs the
*contents* of each handoff unit.

## The handoff package (mandatory anatomy)

Every master task and every phase ends with a handoff package
containing these ten sections. Keep the headings even when a
section is short; write “none” explicitly rather than omitting.

### 1. Execution metadata
- Project and phase/task ID; gate status (see §4).
- Orchestrator session ID (the canonical session, not just the agent name).
- `skills-loaded:` — the skill ids actually loaded for this work
  (e.g. `stream-tunnel-collaboration, evidence-handoff-protocol`),
  or the explicit word `none`. This one line is the audit trail
  that activation happened; never omit it, never list skills that
  were merely available.
- Start/completion timestamps **with timezone**.
- Agents/subagents involved, with execution method per item
  (native tools, ACP, a CLI subagent such as `agy`, remote MCP tool).
- Repository/workspace path, branch, and HEAD commit at handoff.
- Read-only or state-changing? List exactly what changed (§5).

### 2. Executive summary
- Objective, work completed, major findings (3–7 bullets max).
- Unresolved questions and overall completion status.
- One sentence the reviewer can quote back as “the claim being made”.

### 3. Evidence register
One row per significant finding. Minimum fields:

| Field | Meaning |
| :--- | :--- |
| Finding ID | Stable id, e.g. `F-014` (never reused, never renumbered) |
| Classification | `OBSERVED` / `VERIFIED` / `HYPOTHESIS` / `UNKNOWN` (see §5) |
| Claim | One falsifiable sentence |
| Evidence | Exact source: file path, command + output excerpt, log, measurement |
| Environment | When/where/how measured (device state, load, charging, dataset…) |
| Confidence | High/Medium/Low **plus why** (sample size, reproducibility) |
| Interpretation | What it does and does not prove |

Recommendation-shaped statements do not belong here; they go to §8
with their own ids (`R-###`) so evidence and advice never blur.

The register is accompanied by a **coverage disclosure**: what was
read in full, what was sampled/searched only, and what was not
examined at all. Undisclosed blind spots are how confident-sounding
packages go wrong; if an area wasn't looked at, say so in the
package, not in a later apology.

### 4. Gate status
Exactly one status, using this vocabulary:
- `IN_PROGRESS` — work underway, not yet a handoff.
- `COMPLETED_PENDING_REVIEW` — package complete, awaiting reviewer.
- `NEEDS_REVISION` — reviewer found invalid/incomplete evidence or work.
- `APPROVED` — technical review accepts this as a basis for the next phase.
- `BLOCKED` — a named problem prevents progress; state the unblocker.
- `OWNER_APPROVAL_REQUIRED` — next step is destructive, irreversible,
  security-changing, or scope-changing; technical approval alone is
  **not** permission to do it.

Rule: `APPROVED` authorizes *planning* the next phase. It never
authorizes flashing, wiping, deploying, deleting, or any other
high-impact action. Those need the owner's explicit approval at
execution time, recorded in the next package.

### 5. Artifact & change inventory
- Files created / modified / deleted (repo-relative paths).
- Commits created (hash + subject). Raw evidence locations.
- Scripts/commands that matter for reproduction (not every command ever run).
- **Device/target changes:** none, or an exact list. “Modified
  firmware” must never be described as “stock”, and vice versa.
- Secrets/identifiers handled: what was redacted, where originals live.

### 6. Technical analysis
- Root causes with dependency chains (A feeds B feeds C), not vibes.
- Contradictions between evidence items — list them, don't smooth them.
- Risks, compatibility implications, regressions to watch for.
- Limitations: what this investigation could not see (permissions,
  sampling windows, offline-only analysis, stale snapshots).

### 7. Validation
- Tests performed: exact methodology, environment, repetition count.
- Expected vs actual, pass/fail per criterion (criteria written
  *before* results whenever the task allows it).
- Regression scan (crash/error/ANR/log anomaly sweep, scoped to the change).
- Tests **not** performed and why — an honest empty slot beats a
  silent omission.

### 8. Recommendations (separated by authority needed)
- `R-SAFE`: safe next investigative actions (read-only, reversible).
- `R-EXP`: proposed experimental changes (single-variable, with
  rollback and pass/fail criteria per proposal).
- `R-OWNER`: changes requiring explicit owner approval.
- `R-REJECTED`: approaches considered and rejected, with the reason
  (prevents the next agent from re-proposing them).
Each recommendation references its evidence ids.

### 9. Independent review request
A short brief for the reviewer: what to check, the 3–5 most
consequential claims (by finding id), suspected blind spots,
conflicts between agents, and the specific judgments requested.
Ask pointed questions (“is the sample size adequate to claim X?”),
not open-ended invitations that invite generic agreement.
Use **neutral framing**: present the package without signaling
which conclusion the owner prefers, so the reviewer audits the
evidence rather than ratifying an expected answer.

### 10. Mandatory return prompt
Close the package with a **standalone, copy-paste-ready prompt**
addressed to the next reviewer (template in §7). It must contain
its own executive findings, exact evidence paths, what changed and
what did not, open risks, and the decision requested. The next
phase may be *proposed* inside it, never pre-authorized by it.
The package is not complete until this prompt exists.

## Evidence classifications

- **OBSERVED** — directly measured/inspected once, with artifact.
  (“`dumpsys meminfo` at T showed ZRAM physical 151MB.”)
- **VERIFIED** — independently reproduced or cross-checked
  (second run, second method, or second agent with primary evidence).
  Reserve this word; it is the only one that may carry a gate.
- **HYPOTHESIS** — plausible explanation not yet discriminated by
  evidence. Always paired with the test that would settle it.
- **UNKNOWN** — looked for, not determinable with current access
  (permission denied, sensor absent, counter unavailable).
  An UNKNOWN with a named unblocker is a good outcome; a guessed
  answer dressed as OBSERVED is a protocol violation.

Confidence is not a synonym: a single OBSERVED reading on a loaded
system may be Low confidence; three VERIFIED runs under documented
conditions are High. State sample sizes and conditions — numbers
without conditions are anecdotes (a memory or battery figure taken
while charging, throttled, or mid-provisioning does not transfer).

Distinguish always:
- host-side research vs live-target observation;
- stock/original state vs modified state;
- “no evidence of failure” vs “evidence of success” (absence of a
  crash in a short window is the former, and must be labeled so).

## Reporting rules

1. Never fabricate evidence, timestamps, or test outcomes. Failed
   experiments are reported with the same prominence as successes.
2. Preserve raw evidence references (paths, hashes, log excerpts)
   even when summarizing; summaries compress, references don't.
3. Attribute conflicting agent conclusions by name/id and record
   how the conflict was resolved — or that it wasn't.
4. Do not hide scope the work actually touched. If a “read-only
   audit” ran a force-stop or a settings write, it wasn't read-only.
5. Do not execute the next phase automatically. The handoff ends
   the current unit of work; continuation needs the gate in §4
   plus, where required, the owner.
6. Redact before relaying through any channel the owner didn't
   design: tokens, API keys, OAuth passcodes, private identifiers,
   MAC/serial numbers beyond what the project already publishes.
   When in doubt, summarize the value and point to the local file.

## Clipboard-relay hygiene (manual transport)

When the owner is the transport between sessions/vendors:

- Paste the return prompt (§7), not the whole raw dump. Pointers
  (repo paths + hashes) travel; bulk evidence stays in the repo.
- Include explicit timestamps with timezone for every measurement;
  snapshots taken hours apart are not comparable without them.
- State environment conditions for every number (load, charging,
  network, dataset version). A reviewer who cannot reproduce the
  conditions should be told so in the prompt.
- Expect lossy compression: the receiving agent must re-verify
  load-bearing claims against the artifacts (hash spot-checks,
  re-running the cheapest discriminating command) before building
  on them. Repo state wins over chat text when they disagree —
  and the disagreement itself becomes a finding.

## Resume protocol (receiving agent)

1. Read the handoff package end-to-end; list its gate status.
2. Verify reality cheaply: repo status/HEAD, artifact existence,
   one hash spot-check, target state probe (read-only).
   **Staleness check:** compare the package's recorded HEAD with
   current HEAD (`git diff <old>..HEAD --stat`); claims whose files
   changed since the package was written need re-verification,
   untouched claims can be carried forward with that stated.
3. Restate, in your first reply: your understanding of the goal,
   what you verified, discrepancies found, and the exact next
   action you propose — then wait for the gate if one is pending.
4. Never continue a phase whose status is not `APPROVED`
   (or whose owner gate is unmet) on the strength of the handoff
   alone, however plausible it reads.

## Return prompt template (copy, fill, paste)

```text
REVIEW REQUEST — <project> · <phase/task id> · gate: COMPLETED_PENDING_REVIEW

You are the independent reviewer for this project. You do not have
direct access to the working directory or hardware; everything you
need is summarized below with exact evidence paths in the repo at
<workspace path> (HEAD <commit>).

COMPLETED WORK
<3–7 bullets: objectives met, artifacts produced>

KEY FINDINGS (id — classification — claim)
F-001 VERIFIED — <claim> (evidence: <path>, <how reproduced>)
F-002 OBSERVED — <claim> (evidence: <path/command>, conditions)
F-003 HYPOTHESIS — <claim> (would be settled by <test>)

CHANGED / NOT CHANGED
Changed: <files, commits, device/firmware state — or "nothing">
Not changed: <explicit list of things deliberately untouched>

VALIDATION
<tests, methodology, pass/fail, and what was NOT tested>

OPEN ISSUES & RISKS
<unresolved items, missing evidence, owner-only decisions>

RECOMMENDATIONS FOR YOUR JUDGMENT
R-EXP-1 <proposal + rollback + pass criteria>
R-OWNER-1 <action needing explicit owner approval>

PLEASE REVIEW AND DECIDE
1. Are the VERIFIED claims actually supported by the cited evidence?
2. Which HYPOTHESIS is most consequential, and is the proposed
   discriminating test sufficient?
3. Any blind spots, dependency risks, or invalid assumptions?
4. Verdict: APPROVED / NEEDS_REVISION / BLOCKED — and the prompt
   you propose for the next phase (proposal only; execution still
   needs owner approval where marked).
```

## Worked miniature (generic, any domain)

A data-migration phase ends with: metadata (session, times,
executors), summary (“12M rows migrated, 3 checksum mismatches
traced to encoding”), register rows (`F-101 VERIFIED` checksum
re-run matches; `F-104 OBSERVED` peak memory under test load;
`F-107 HYPOTHESIS` mismatch source — settled by hex-diff test in
the next phase), inventory (script path, commit, report), analysis
(encoding dependency), validation (expected/actual table; load
test not run — stated), recommendations split safe/experimental/
owner-gated, review brief naming the three claims that carry the
migration decision, and the return prompt above. The reviewer
approves the *evidence*, the owner separately approves the
production cutover. Same skeleton fits a firmware audit, a
research literature pass, or a documentation rewrite.

## Proving this protocol is active (L1–L4)

Claiming “the skill is installed” proves almost nothing. Grade
activation claims honestly, in this order:

- **L1 Registered** — the skill appears in the host's available
  skills list (name + description visible to the model). Evidence:
  the session's skills listing itself.
- **L2 Triggered** — given a natural-language request that never
  names the skill, the agent loads it on its own. Test blind:
  paraphrase the request without protocol jargon; include a
  negative control (an unrelated task must *not* load it).
  Evidence: loader tool-call record, or the `skills-loaded:`
  declaration appearing unprompted.
- **L3 Compliant** — the output actually carries this protocol:
  evidence register with classifications, a gate status, separated
  recommendations, and a self-contained return prompt. Evidence:
  the produced handoff package itself, checked section by section.
- **L4 Portable** — a *different* agent/vendor (e.g. an
  Antigravity CLI run, or a cloud WebUI given the skill text as
  instructions) produces the same protocol behavior unaided.
  Evidence: that agent's handoff, compared field by field.

Rules: state the highest level actually demonstrated, never the
aspired one. Self-report (“I understand the protocol”) is not
evidence at any level — tool traces and artifacts are. The
`skills-loaded:` metadata line (§1) is the cheap, always-on
observability hook: it converts L2/L3 from vibes into checkable
records in every handoff, for every agent, forever — which is why
it is production protocol, not a test-only canary.

## Self-check before signing a handoff

- [ ] `skills-loaded:` declares what was actually loaded (or `none`).
- [ ] Companion skill loaded where the topology requires both?
- [ ] Every load-bearing claim has a register row with conditions?
- [ ] Failed/not-run tests listed, not silently dropped?
- [ ] Gate status present — and no next-phase action taken on it?
- [ ] Return prompt stands alone for a reader with no session access?
- [ ] Secrets/identifiers redacted for the relay channel used?

## Anti-patterns (protocol violations)

- “Done, looks good” with no evidence register.
- AUDIT files nobody can open (missing paths, unrecorded commits).
- Averaging two agents' contradictory conclusions into one voice.
- Treating a reviewer's `APPROVED` as permission to flash, deploy,
  delete, or spend.
- Re-running a whole phase because the previous package's
  evidence was discarded instead of referenced.
- Hiding a failed experiment because the retry eventually passed
  (report both; the failure mode is usually the lesson).
