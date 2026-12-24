use serde_json::Value;
use sqlx::PgExecutor;
use uuid::Uuid;

/// `deploy/db-tools.sh` also writes `backup.created` and `backup.restored`.
#[derive(Clone, Copy)]
pub enum Action {
    OwnerCreated,
    LoginSucceeded,
    LoginFailed,
    LoginThrottled,
    Logout,
    SessionRevoked,
    AccountUpdated,
    PasswordChanged,
    WorkflowCreated,
    WorkflowDeleted,
    RunStarted,
    ApprovalDecided,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::OwnerCreated => "owner.created",
            Self::LoginSucceeded => "login.succeeded",
            Self::LoginFailed => "login.failed",
            Self::LoginThrottled => "login.throttled",
            Self::Logout => "logout",
            Self::SessionRevoked => "session.revoked",
            Self::AccountUpdated => "account.updated",
            Self::PasswordChanged => "password.changed",
            Self::WorkflowCreated => "workflow.created",
            Self::WorkflowDeleted => "workflow.deleted",
            Self::RunStarted => "run.started",
            Self::ApprovalDecided => "approval.decided",
        }
    }
}

/// Pass a transaction to record the event only if the change itself is saved.
pub async fn record(
    db: impl PgExecutor<'_>,
    action: Action,
    actor: Option<Uuid>,
    ip: Option<&str>,
    detail: Value,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO audit_event (action, actor_user_id, ip, detail) VALUES ($1, $2, $3, $4)")
        .bind(action.name())
        .bind(actor)
        .bind(ip)
        .bind(detail)
        .execute(db)
        .await?;
    Ok(())
}
