//! Telling a run that ended because the CLI is not logged in (never was, logged out, or its token
//! expired) from any other failure, so the task stops for the user to log in instead of failing.
//!
//! Like usage limits (`limits`), only what the CLI itself reports is read: a final result marked as
//! an error, its error lines, and the end of stderr; never the agent's own text. A usage limit is
//! decided first and wins.
//!
//! The wording comes from each CLI: Claude Code's from a captured run without credentials
//! (`tests/fixtures/streams/claude-logged-out.ndjson`: "Not logged in · Please run /login",
//! `api_error` `no_credential`) and its expired-token and bad-key messages; the others' from their
//! status commands (what preflight reads) and their sources' error texts.

use crate::task::Provider;

/// Whether `text` (a CLI's error) says it is not logged in.
pub fn logged_out_text(provider: Provider, text: &str) -> bool {
    let t = text.to_lowercase();
    let any = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    match provider {
        Provider::Claude | Provider::Mock => {
            any(&[
                "please run /login",
                "not logged in",
                "invalid api key",
                "authentication_error",
                "authentication_failed",
                "oauth token has expired",
                "oauth token revoked",
            ]) || (t.contains("token") && t.contains("expired") && t.contains("login"))
        }
        Provider::Codex => any(&[
            "not logged in",
            "please log in",
            "codex login",
            "401 unauthorized",
            "token has expired",
            "refresh token",
            "your access token could not be refreshed",
        ]),
        Provider::Cursor => any(&[
            "not logged in",
            "authentication required",
            "agent login",
            "please log in",
            "not authenticated",
        ]),
        Provider::Amp => any(&[
            "not logged in",
            "amp login",
            "please log in",
            "invalid api key",
            "unauthorized",
        ]),
        Provider::Gemini => any(&[
            "auth method",
            "not signed in",
            "login required",
            "please sign in",
            "authentication required",
        ]),
    }
}

/// Claude Code's `api_error` values that mean its login is missing or no longer valid.
pub fn claude_auth_error(api_error: &str) -> bool {
    matches!(
        api_error,
        "no_credential" | "authentication_failed" | "authentication_error" | "invalid_api_key"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cli_says_it_is_logged_out_its_own_way() {
        assert!(logged_out_text(
            Provider::Claude,
            "Not logged in · Please run /login"
        ));
        assert!(logged_out_text(
            Provider::Claude,
            "Invalid API key · Please run /login"
        ));
        assert!(logged_out_text(
            Provider::Claude,
            "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\
             \"message\":\"OAuth token has expired. Please obtain a new token or refresh your \
             existing token.\"}}"
        ));
        assert!(logged_out_text(Provider::Codex, "Not logged in"));
        assert!(logged_out_text(
            Provider::Codex,
            "unexpected status 401 Unauthorized: Your access token could not be refreshed"
        ));
        assert!(logged_out_text(
            Provider::Cursor,
            "Error: Authentication required. Please run 'agent login' first"
        ));
        assert!(logged_out_text(
            Provider::Amp,
            "Not logged in. Run `amp login`."
        ));
        assert!(logged_out_text(
            Provider::Gemini,
            "Please set an Auth method in your settings.json"
        ));
    }

    #[test]
    fn other_failures_are_not_a_login() {
        for (provider, text) in [
            (Provider::Claude, "Claude AI usage limit reached|1760000000"),
            (Provider::Claude, "The tests failed: expected 2, got 3"),
            (
                Provider::Codex,
                "You've hit your usage limit. Try again at 3:45 PM.",
            ),
            (Provider::Cursor, "Connection reset by peer"),
            (Provider::Amp, "Tool call refused"),
            (Provider::Gemini, "Quota exceeded for model gemini-3-pro"),
        ] {
            assert!(!logged_out_text(provider, text), "{provider:?}: {text}");
        }
        assert!(claude_auth_error("no_credential"));
        assert!(!claude_auth_error("rate_limit"));
    }
}
