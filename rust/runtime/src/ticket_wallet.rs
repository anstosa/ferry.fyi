//! Closed authenticated commands and the shared imported-ticket SQL primitive.

use serde::Deserialize;
use tokio_postgres::Client;

const MUTATE_SQL: &str = "SELECT ferry_mutate_ticket_wallet($1,$2,$3,$4,$5)";

/// caller-visible failure without private database details
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CommandError {
    Invalid,
    Unauthorized,
    Conflict,
    Unavailable,
}

impl CommandError {
    /// map one stable command result to its status
    pub(super) const fn status(self) -> u16 {
        match self {
            Self::Invalid => 400,
            Self::Unauthorized => 401,
            Self::Conflict => 409,
            Self::Unavailable => 503,
        }
    }

    /// map one stable command result to its API code
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid_ticket_wallet_command",
            Self::Unauthorized => "unauthorized",
            Self::Conflict => "ticket_wallet_operation_conflict",
            Self::Unavailable => "ticket_wallet_unavailable",
        }
    }

    /// retain only the SQL states owned by the wallet command
    pub(super) fn from_sql(error: &tokio_postgres::Error) -> Option<Self> {
        match error.code().map(|state| state.code()) {
            Some("PT400") => Some(Self::Invalid),
            Some("PT409") => Some(Self::Conflict),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Add,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Command {
    action: Action,
    code: String,
    operation_id: String,
}

impl Command {
    /// validate the closed public command without accepting a subject or import
    pub(super) fn parse(value: &serde_json::Value) -> Result<Self, CommandError> {
        let command: Self =
            serde_json::from_value(value.clone()).map_err(|_| CommandError::Invalid)?;
        // bound decoded ticket codes and reserve the private operation namespace
        if command.code.is_empty()
            || command.code.len() > 2048
            || command.code.trim() != command.code
            || command.code.chars().any(char::is_control)
            || command.operation_id.is_empty()
            || command.operation_id.len() > 80
            || !command
                .operation_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
        {
            return Err(CommandError::Invalid);
        }
        Ok(command)
    }

    /// expose the optional cache lookup input only for a removal
    pub(super) fn removed_code(&self) -> Option<&str> {
        matches!(self.action, Action::Remove).then_some(self.code.as_str())
    }

    /// execute a command inside the caller's already authorized transaction
    pub(super) async fn execute(
        &self,
        client: &Client,
        subject: &str,
        remove_lookup_id: Option<&str>,
    ) -> Result<(), tokio_postgres::Error> {
        let action = match self.action {
            Action::Add => "add",
            Action::Remove => "remove",
        };
        let operation_id = format!("manual:{}", self.operation_id);
        client
            .query_one(
                MUTATE_SQL,
                &[
                    &subject,
                    &operation_id,
                    &action,
                    &&[&self.code][..],
                    &remove_lookup_id,
                ],
            )
            .await?;
        Ok(())
    }
}

/// append validated email codes while the claim transaction holds its locks
pub(super) async fn append_email_wallet(
    client: &Client,
    subject: &str,
    operation_id: &str,
    codes: &[String],
) -> Result<(), tokio_postgres::Error> {
    client
        .query_one(
            MUTATE_SQL,
            &[&subject, &operation_id, &"import", &codes, &None::<&str>],
        )
        .await?;
    Ok(())
}

/// add decoded upload codes while the caller's transaction holds the account fence
pub(super) async fn add_uploaded(
    client: &Client,
    subject: &str,
    operation_id: &str,
    codes: &[String],
) -> Result<usize, tokio_postgres::Error> {
    let mut current: Vec<String> = client
        .query_opt(
            r#"SELECT ARRAY(SELECT jsonb_array_elements_text(
                CASE WHEN jsonb_typeof("appMetadata"->'tickets')='array'
                THEN "appMetadata"->'tickets' ELSE '[]'::jsonb END))
            FROM "UserSettings" WHERE subject=$1"#,
            &[&subject],
        )
        .await?
        .map(|row| row.try_get(0))
        .transpose()?
        .unwrap_or_default();
    let mut added = 0;
    // an explicit upload re-adds removed codes like a manual add of each one
    for (index, code) in codes.iter().enumerate() {
        let next: Vec<String> = client
            .query_one(
                MUTATE_SQL,
                &[
                    &subject,
                    &format!("{operation_id}:{index}"),
                    &"add",
                    &&[code][..],
                    &None::<&str>,
                ],
            )
            .await?
            .try_get(0)?;
        // count only codes this upload actually introduced
        if !current.contains(code) && next.contains(code) {
            added += 1;
        }
        current = next;
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::{Command, CommandError};
    use serde_json::json;

    #[test]
    /// allow a manual add and an exact saved-reference removal
    fn manual_command_shape() {
        assert!(
            Command::parse(&json!({
                "operationId": "plan-abc:123", "action": "add", "code": "1110002223334445556667"
            }))
            .is_ok()
        );
        let remove = Command::parse(&json!({
            "operationId": "del-1", "action": "remove", "code": "qr:https%3A%2F%2Fexample.test"
        }))
        .expect("manual removal");
        assert_eq!(remove.removed_code(), Some("qr:https%3A%2F%2Fexample.test"));
    }

    #[test]
    /// reject cross-subject input and reserved command actions
    fn public_commands_are_closed() {
        for value in [
            json!({"operationId":"x","action":"add","code":"example","subject":"other"}),
            json!({"operationId":"x","action":"import","code":"123456789012"}),
            json!({"operationId":"x","action":"add","code":"\n"}),
            json!({"operationId":"x x","action":"add","code":"example"}),
        ] {
            assert!(matches!(Command::parse(&value), Err(CommandError::Invalid)));
        }
    }
}
