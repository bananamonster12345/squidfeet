# ADR 0007. Assisted submission only

Status: accepted, 2026-12-23

**Context.** Greenhouse and Lever submission APIs require an employer key. LinkedIn and Indeed prohibit automation of the relevant flows, and JobStreet bars robots.

**Decision.** Prepare forms in a visible browser on the user's computer. Approval is bound to a hash of the content. The user presses the final button by default.

**Consequences.** No fully unattended applying, by design.
