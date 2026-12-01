# OpenTern — Project Briefing

**Status:** operational project authority for the gorgomannaro/OpenTern collaboration  
**Owner/decider:** Filippo  
**Maintainer of this briefing:** Tato  
**Last consolidated:** 2026-12-01

## Purpose

This file preserves only durable operational context for the OpenTern project: authorities, architecture, invariants, frozen decisions, verified gotchas, accepted upstream state, and evidence gaps that can affect future work.

It is **not** a chronology, session recap, issue mirror, or substitute for source/test evidence. Do not add transient command progress, speculative risks, or unverified interpretations.

When a durable premise changes, update this briefing in the same work cycle. When only session state changes, use a recap instead.

## Authorities and roles

- Method authority: Dropbox `/Protocollo_Collaborativo_Esteso_v2.3.md`, file id `id:6jTsSp0euVEAAAAAAAACxg`, **PRODUCTION**.
- Filippo = PO / final decider.
- Tato = senior technical collaborator / investigator / auditor.
- Codex = implementer.
- Operational order: **Evidence → Conclusion → Decision → Action**.
- Distinguish demonstrated bugs from design changes. Do not turn plausible failure modes into fixes without evidence.
- Process and role separation scale with real risk; significant engine/compiler work receives a separate audit before promotion.

## Repositories and environment

- Upstream: `ahaan-shah/opentern`.
- Contribution fork: `gorgomannaro/opentern`.
- Official local development machine: Manjaro.
- Official Codex root: `/run/media/filippo/muletto/OPENTERN_CODEX`.
- Never assume artifacts from another machine exist locally. Recover required work from verified Git commits or explicit audit bundles.
- The fork's `main` is **not** an implementation baseline. Technical missions must pin an explicit upstream commit.

## Current frozen upstream baseline

For the input-semantics mission started 2026-12-01:

- upstream commit: `e74d5267cb6844c2b977df36dc57a58e9d42efda`;
- latest shipped release at mission start: v0.3.10;
- do not chase later upstream commits inside a frozen mission unless Filippo explicitly changes the baseline or a maintainer request makes it necessary.

A newer upstream commit does not silently invalidate a frozen investigation.

## Global invariants

- OpenTern must adapt to Pine/TradingView semantics; **Grande_CianBOT must not be modified to compensate for OpenTern defects**.
- TradingView behavior is the external oracle when Pine semantics are undocumented or ambiguous.
- No strategy-specific workaround in the engine/compiler/UI.
- Preserve established behavior outside the demonstrated defect/perimeter unless a design change is explicitly authorized.
- Preserve saved values, source linking, broker causality and other existing contracts when a change is outside their scope.
- Ambiguous undocumented UI behavior is marked `TV_ORACLE_REQUIRED`; do not invent semantics.
- Upstream contributions should be reviewable and isolated: one concern per PR, no unrelated cleanup/refactor, and evidence/tests travel with the change.
- Do not rebase or rewrite a contribution merely because upstream moved. Rebase when a concrete integration need exists.

## Integrated / verified tracks

### calc_on_order_fills (COOF)

Original contribution: PR #8, merged upstream and shipped from v0.3.8.

Subsequent TradingView-oracle work established and corrected additional semantics upstream:

- `d02c148ae234cc6aa472f2f872ed7e731ec91909`: reversal legs are one fill group; no transient flat Pine state between reversal legs; conditional-state rollback/history fixes from TradingView oracle evidence.
- `e74d5267cb6844c2b977df36dc57a58e9d42efda`: callback-created market order after a carried-open fill can fill on the same open tick; close fills with process-on-close no longer cause an extra same-bar Pine run when TradingView does not.

PR #18, "preserve broker state across forming-bar updates", was merged for v0.3.10. Ahaan extended the submitted fix so forming-bar broker carry also covers strategies with `calc_on_order_fills=false`; the carry applies when `calc_on_every_tick` is active. This fix is separate from the original historical COOF implementation.

### Strategy Report

PR #9 was merged upstream. Upstream subsequently evolved the report semantics; do not assume the old local first-fill presentation remains authoritative merely because it existed in an earlier audited branch. Compare current upstream behavior and the explicit mission before touching this area again.

### Pine plot/display

Open PR #20: "Pine: complete plot and display semantics".

Local/fork audited head:
`1104f092561b8f1058bc7cac3ba89f889cf36433`

Relevant donor lineage on the fork:

- `e85021b2f22fc042d009f833eae868da3e5ff9cb`
- `2c809cbd3dbdee32c4c30e8afe6e9cefdc1cc392`
- `1104f092561b8f1058bc7cac3ba89f889cf36433`

Runtime Grande_CianBOT, build and CI passed before upstream moved again. The PR later became dirty because upstream advanced.

**FROZEN decision:** do not rebase, modify or otherwise work on PR #20 unless Ahaan makes a concrete request or Filippo explicitly reopens the track. Donor commits may be inspected for isolated concepts/code when justified; do not blindly cherry-pick them into unrelated work.

## Current architectural decision: Pine `input.*` parity

The work is split deliberately:

**Phase 1 — deterministic semantics:** compiler/model/metadata/UI behavior that does not require chart interaction.

**Phase 2 — chart interaction:** `input.time` / `input.price` markers, drag/reset, interactive confirm, and time+price pairing.

Do not mix the phases.

Normative Pine facts already established for this track include:

- `tooltip`, `inline`, `group`, `display` are const;
- `active` accepts input-bool expressions and defaults true;
- default display is ALL except bool/color NONE; Inputs tab remains present;
- status-line and data-window destinations are independent;
- same inline key + group shares a row and source order is preserved;
- the last tooltip on an inline row prevails;
- `options` requires `defval` to belong to the option set;
- numeric input step defaults to 1;
- omitted title uses the associated variable name when that association is unambiguous; explicit `""` remains empty;
- `confirm=true` may involve multiple inputs and TradingView asks for configuration when the study is added, before normal execution.

If true pre-execution confirm semantics require redesign of OpenTern's lifecycle, stop before redesign and surface the gap for a design decision.

## Known evidence gaps / do not "fix" yet

### COOF execution count

On the public 2026-11-29 08:00 UTC repro bar, fills match between TradingView and OpenTern, but TradingView exposes 3 Pine executions while OpenTern exposes 4. Current oracle evidence does not establish one scheduler rule that explains this together with other closing-tick cases.

Status: **real observable mismatch, causal rule unresolved, no active fix authorized**.

### Conditional var / varip aliasing

TradingView oracle evidence showed a remaining `sameSize` aliasing difference in the conditional-state probe. Upstream explicitly preferred not to pursue it absent a real script dependency.

Status: **known gap; do not promote to active defect without new evidence of operational impact**.

### Historical live TP miss

A real 0.3.9 occurrence showed a TP missed in realtime and reconstructed after reload. PR #18 may explain it, but that causal link is unproven.

Decision: retest naturally on v0.3.10/current runtime when a real opportunity occurs. Do not manufacture a fix or claim resolution without the retest.

## Upstream collaboration with Ahaan

Observed working contract:

- evidence-first reports and TradingView oracles are useful to the maintainer;
- Ahaan independently tests submitted theory and may legitimately broaden/correct the implementation;
- audited sources should be rebased only when integration requires it;
- raw evidence can be more valuable than a proposed fix;
- when evidence is insufficient, leave the question open rather than designing around it.

Do not infer maintainer approval from politeness or previous merges. Each new contribution must stand on its own evidence.

## Promotion and audit discipline

For significant implementation work:

1. pin baseline and perimeter before coding;
2. preserve frozen decisions/invariants;
3. prove the defect or normative mismatch with regression evidence;
4. implement only the authorized delta;
5. run targeted regressions plus proportional workspace/CI-equivalent checks;
6. perform a separate Tato audit of logic, architecture, regressions, tests, constraints and residual risks;
7. no push/PR/promotion before Filippo's decision when the mandate reserves that decision.

An implementer's self-test is evidence, not independent review.

## Maintenance rule for this briefing

Update this file only when one of these changes:

- authority or role;
- upstream/frozen baseline relevant to ongoing work;
- architecture or invariant;
- promoted implementation state;
- verified gotcha / oracle result;
- frozen decision;
- evidence gap whose status changes;
- upstream collaboration contract that materially affects future work.

Do not add daily history. Git/PR/issue history already supplies chronology.

**Next expected update:** after the `input.*` Phase 1 implementation has been independently audited and Filippo decides what, if anything, is promoted.
