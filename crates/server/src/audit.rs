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
    WorkflowChanged,
    WorkflowDeleted,
    WorkflowTurnedOn,
    WorkflowTurnedOff,
    WebhookAddressChanged,
    RunStarted,
    RunStopped,
    UncertainStepDecided,
    ApprovalDecided,
    AccessKeyCreated,
    AccessKeyDeleted,
    CredentialCreated,
    CredentialChanged,
    CredentialDeleted,
    CredentialAllowed,
    CredentialDisallowed,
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
            Self::WorkflowChanged => "workflow.changed",
            Self::WorkflowDeleted => "workflow.deleted",
            Self::WorkflowTurnedOn => "workflow.turned_on",
            Self::WorkflowTurnedOff => "workflow.turned_off",
            Self::WebhookAddressChanged => "webhook.address_changed",
            Self::RunStopped => "run.stopped",
            Self::UncertainStepDecided => "step.uncertain_decided",
            Self::RunStarted => "run.started",
            Self::ApprovalDecided => "approval.decided",
            Self::AccessKeyCreated => "access_key.created",
            Self::AccessKeyDeleted => "access_key.deleted",
            Self::CredentialCreated => "credential.created",
            Self::CredentialChanged => "credential.changed",
            Self::CredentialDeleted => "credential.deleted",
            Self::CredentialAllowed => "credential.allowed",
            Self::CredentialDisallowed => "credential.disallowed",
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
