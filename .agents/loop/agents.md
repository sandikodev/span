# Agents (optional, slim)

Default: one agent + the deterministic gate in `program.md`.
Subagents are available in OpenCode for large slices
(`span-test-engineer`, `span-repair`, `span-security-auditor`,
`span-critic`, `span-guardian`) — use them when a slice is big or
risky, not by ceremony. Model inventory can be regenerated with
`scripts/loop-models.sh` (output is gitignored local state).
