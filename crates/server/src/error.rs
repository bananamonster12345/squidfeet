use std::collections::BTreeMap;

use axum::{
    Json,
    extract::{FromRequest, Request, rejection::JsonRejection},
    http::{StatusCode, header::RETRY_AFTER},
    response::{IntoResponse, Response},
};
use serde::de::DeserializeOwned;
use serde_json::json;
use uuid::Uuid;

tokio::task_local! {
    /// Set for each request, so that an error shown in the browser can be found in the log.
    pub static REQUEST_ID: Uuid;
}

pub type Fields = BTreeMap<&'static str, &'static str>;
pub type Result<T, E = AppError> = std::result::Result<T, E>;

/// An error whose message is safe and useful to show to the person using the app.
#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub fields: Fields,
    pub retry_after: Option<i64>,
}

impl AppError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            fields: Fields::new(),
            retry_after: None,
        }
    }

    pub fn invalid(fields: Fields) -> Self {
        Self {
            fields,
            ..Self::new(
                StatusCode::BAD_REQUEST,
                "invalid_input",
                "Some values are not valid.",
            )
        }
    }

    /// Writes the cause to the log only.
    pub fn internal(cause: impl std::fmt::Display) -> Self {
        tracing::error!(%cause, "unhandled error");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Something failed on the server. The server log has the details under this request ID.",
        )
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        Self::internal(err)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let request_id = REQUEST_ID.try_with(|id| *id).ok();
        let body = json!({ "error": {
            "code": self.code, "message": self.message, "fields": self.fields, "requestId": request_id,
        }});
        let mut response = (self.status, Json(body)).into_response();
        if let Some(seconds) = self.retry_after {
            response.headers_mut().insert(RETRY_AFTER, seconds.into());
        }
        response
    }
}

/// A JSON body whose errors have the same shape as all others.
pub struct Body<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self> {
        match Json::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            // The parser's own message can quote the input, which may hold a password.
            Err(JsonRejection::JsonDataError(_) | JsonRejection::JsonSyntaxError(_)) => Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_input",
                "The request body is not valid.",
            )),
            Err(other) => Err(AppError::new(other.status(), "bad_request", other.body_text())),
        }
    }
}
