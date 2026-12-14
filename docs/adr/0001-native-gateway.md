# ADR 0001 — Managed supergateway now, native gateway as evaluated future

Date: 2026-12-14 · Status: Accepted (managed download); Native gateway deferred pending spike

## Context

Span supervises an external `supergateway` process (Node.js/npm) to bridge
stdio MCP servers to streamable HTTP. A clean-machine user has neither
Node nor supergateway. Options:

A. **Managed download (chosen for v1):** `span setup --install-missing`
   downloads pinned Node.js (SHASUMS256-verified) and installs
   `supergateway@4.4.0` via npm into the Span-managed prefix; cloudflared
   is a single static binary (GitHub release digest-verified). System
   installs are detected and respected first.

B. **Native gateway (future spike):** absorb supergateway's function into
   Span's Rust core — spawn upstream MCP servers over stdio and serve
   streamable HTTP/SSE sessions ourselves. Span already implements the
   OAuth 2.1 proxy in Rust, so this is architecturally adjacent, but it
   must first prove conformance: session lifecycle/resumption,
   backpressure, SSE streaming, sampling/elicitation passthrough, and
   multi-server routing against the same test corpus we use for
   supergateway. That is a multi-episode council-lane effort, not a
   patch. Revisit when managed-download proves insufficient (size,
   startup latency, npm registry availability) or when a conformance
   test harness for B exists.

C. **Bundle Node+supergateway in the release artifact:** simplest
   packaging, but ~100 MB downloads, license bundling for Node, and
   stale-runtime security debt per release. Rejected for v1; managed
   download keeps artifacts small and runtimes independently updatable.

## Decision

Ship A now (Ep7). Record B as the long-term direction; trigger for B is
measured pain (first-run download failures, size, or a conformance
harness). C rejected.

## Consequences

- First run on a clean machine needs network access to nodejs.org and
  the npm registry (and GitHub for cloudflared). Offline installs use
  pre-existing system components.
- Windows/macOS managed paths compile-checked; live download E2E on
  Windows/macOS remains release-dry-run work.
