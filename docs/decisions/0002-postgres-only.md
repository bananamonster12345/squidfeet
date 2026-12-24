# ADR 0002. PostgreSQL for state and queue, no Redis

Status: accepted, 2026-12-23. Amended by [ADR 0011](0011-rust-server.md): our own queue replaces pg-boss, which is a JavaScript library. Amended again on 2026-12-24: the step rows are the queue, so there is no job table to keep in step with them.

**Decision.** Use pg-boss inside our own transactions. Our tables are the truth, and jobs are wake-up signals behind a small `Queue` interface.

**Evidence.** Experiment A: rollback left no job, and a killed worker resumed at the failed step.

**Alternatives.** BullMQ needs Redis and cannot commit together with Postgres. Graphile Worker is an equivalent fallback.

**Consequences.** Lower peak throughput than Redis. Reconsider only on measurement.
