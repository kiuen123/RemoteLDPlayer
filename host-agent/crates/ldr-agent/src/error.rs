//! The error codes of `protocol/error-codes.json` and their HTTP form. Causes are logged, never sent.
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

macro_rules! codes {
    ($($variant:ident = $value:literal $name:literal $status:ident,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u16)]
        pub enum Code { $($variant = $value,)* }

        impl Code {
            #[cfg(test)]
            const ALL: &[Code] = &[$(Code::$variant,)*];
            pub fn name(self) -> &'static str { match self { $(Code::$variant => $name,)* } }
            pub fn status(self) -> StatusCode { match self { $(Code::$variant => StatusCode::$status,)* } }
        }
    };
}

codes! {
    Ok = 0 "OK" OK,
    BadRequest = 1 "BAD_REQUEST" BAD_REQUEST,
    Unauthorized = 2 "UNAUTHORIZED" UNAUTHORIZED,
    Forbidden = 3 "FORBIDDEN" FORBIDDEN,
    NotFound = 4 "NOT_FOUND" NOT_FOUND,
    RateLimited = 5 "RATE_LIMITED" TOO_MANY_REQUESTS,
    Internal = 6 "INTERNAL" INTERNAL_SERVER_ERROR,
    TotpRequired = 7 "TOTP_REQUIRED" UNAUTHORIZED,
    ProtocolVersion = 10 "PROTOCOL_VERSION" BAD_REQUEST,
    // 11 and 12 were used by earlier versions.
    LeaseHeldByOther = 13 "LEASE_HELD_BY_OTHER" CONFLICT,
    LeaseRequired = 14 "LEASE_REQUIRED" CONFLICT,
    LeaseGranted = 15 "LEASE_GRANTED" OK,
    LeaseLost = 16 "LEASE_LOST" CONFLICT,
    InstanceNotRunning = 20 "INSTANCE_NOT_RUNNING" NOT_FOUND,
    WindowMinimized = 21 "WINDOW_MINIMIZED" CONFLICT,
    SourceChanged = 22 "SOURCE_CHANGED" CONFLICT,
    CaptureFailed = 23 "CAPTURE_FAILED" SERVICE_UNAVAILABLE,
    ActionUnsupported = 24 "ACTION_UNSUPPORTED" NOT_IMPLEMENTED,
    LdconsoleFailed = 25 "LDCONSOLE_FAILED" BAD_GATEWAY,
    QualityChanged = 26 "QUALITY_CHANGED" OK,
    MacroRunning = 27 "MACRO_RUNNING" CONFLICT,
    MacroEnded = 28 "MACRO_ENDED" OK,
}

impl IntoResponse for Code {
    fn into_response(self) -> Response {
        (self.status(), Json(json!({ "code": self as u16, "error": self.name() }))).into_response()
    }
}

/// Unexpected failures: the detail goes to the log, the client only learns INTERNAL.
impl From<anyhow::Error> for Code {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("internal error: {e:#}");
        Code::Internal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_the_contract_exactly() {
        let contract: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(include_str!("../../../../protocol/error-codes.json")).unwrap();
        assert_eq!(contract.len(), Code::ALL.len());
        for code in Code::ALL {
            assert_eq!(contract[code.name()], *code as u16, "{}", code.name());
        }
    }
}
