# COLLABORATION PROTOCOL -- Multi-Agent Workflow (v1.0)

## C -- Core

| # | Rule | Severity |
|---|------|----------|
| C1 | Read `SESSION.md` before any work | Critical |
| C2 | `cargo check --workspace` + `cargo test` before any commit | Critical |
| C3 | `SESSION.md` updated at session start and end | Critical |
| C4 | No commit without updated `SESSION.md` | Critical |
| C5 | DoD: Code [x] + check [x] + API_CHANGES [x] + FIX_LOG [x] + SESSION [x] | Severe |

## B -- Build Safety

| # | Rule | Severity |
|---|------|----------|
| B1 | `cargo check --workspace` + `cargo test` mandatory before every commit | Critical |
| B2 | Change in bitras -> build the host app if shared API touched | Severe |
| B3a | Change in `core/` / `Cargo.toml` / `pub` API -> `cargo check` in the host app is required | Critical |
| B3b | Change confined to `software/` or `integration/` -> no host-app check unless API touch | Minor |
| B4 | `cargo clippy` on affected crate before declaring done | Moderate |

## L -- Locks & Files

| # | Rule | Severity |
|---|------|----------|
| L1 | Lock in `SESSION.md` under `## Locks` -- **never** in source code | Critical |
| L2 | Session = **one logical change** (2-3 tightly coupled files). 4+ -> stop and review | Severe |
| L2b | 4th file is not an error but a **Trigger Review**. Log in SESSION: why scope grew? Still one ticket? Should it be split? | Moderate |
| L3 | If blocked -> `blocked_on:` in SESSION | Moderate |
| L4 | TTL 60 min with heartbeat. `file -> Agent-A (14:00, last_seen:14:37)`. last_seen > 60 -> lock breakable after contact attempt | Severe |

## S -- Session Protocol

| # | Rule | Severity |
|---|------|----------|
| S1 | Start: `SESSION.md` -> `git pull` -> `cargo check` | Critical |
| S2 | End: `cargo check`+`test` -> update SESSION -> `git diff --stat` | Critical |
| S3 | `next_action:` file:line + difficulty + est_time + prerequisites + risk | Severe |
| S4 | `current_ticket:` in SESSION (R-xxx for tasks, F-xxx for fixes) | Severe |
| S5 | Every ticket has `priority: emergency / critical / high / medium / low` | Moderate |

## G -- Git

| # | Rule | Severity |
|---|------|----------|
| G1 | No force push, no amend after publish | Moderate |
| G2 | `<type>(<scope>): <desc>` -- e.g. `feat(renderer): fill_editor` | Minor |
| G3 | Two agents on **same project** -> branch per agent. Separate projects -> main is fine | Moderate |
| G3b | `<owner>/<type>-<ticket>-<desc>` -- e.g. `agent-a/feat-r001-fill-editor` | Minor |

## M -- Multi-Agent

| # | Rule | Severity |
|---|------|----------|
| M1 | Concurrent agents -> separate projects. No shared files | Critical |
| M2 | API change used by other project -> RFC in `API_CHANGES.md` + approval. No merge before approval | Critical |
| M3 | All inter-agent communication via `SESSION.md` + `FIX_LOG.md` | Moderate |

## A -- API Freeze

| # | Rule | Severity |
|---|------|----------|
| A1 | Any change to `pub fn/struct/trait/enum` / `Cargo.toml` / `mod` declarations -> RFC + other project owner approval | Critical |
| A2 | Objection must be **technical and written**: reason + impact + alternative. "I don't like it" is rejected. Stalemate -> Project Owner decides | Severe |

## D -- Domain Ownership

| # | Rule | Severity |
|---|------|----------|
| D1 | Domains: `core/` -> Agent Scene, `software/` -> Agent Renderer, `integration/` -> Agent Integration. Change in `core/` -> must update `software/` + `integration/` in same session or coordinate with owners | Severe |

## E -- Emergency

| # | Rule | Severity |
|---|------|----------|
| E1 | Emergency Ticket must satisfy >=1: build broken on main / cargo test regression / data corruption risk / unrecoverable crash / security issue. Then: locks breakable, lower-priority tickets suspendable, reason logged in FIX_LOG.md | Critical |
| E2 | Emergency declared in `SESSION.md` + quick RFC in `API_CHANGES.md` if API touched | Severe |

## O -- Build Order

| # | Rule | Severity |
|---|------|----------|
| O1 | Cross-project merge order: (1) bitras core -> commit + check + test [x] (2) bitras software/integration (if needed) -> commit + check [x] (3) the host app (API consumer) -> commit + check [x]. Do not merge (1) before (3) | Critical |

## P -- Project Owner

| # | Rule | Severity |
|---|------|----------|
| P1 | When conflict in: Locks, RFCs, Emergency overrides, Ownership disputes -- final decision by **Project Owner**. Without this, system has no resolution authority | Critical |
