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

/// Whether `text` says the CLI is not logged in, in words only a missing or expired login of that
/// CLI produces: safe for any line it prints (stderr, error lines), where an MCP server's or a
/// tool's own "401" may also show up.
pub fn logged_out_text(provider: Provider, text: &str) -> bool {
    let t = text.to_lowercase();
    let any = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    // A key of its own that is refused is not fixed by logging in.
    if t.contains("external api key") {
        return false;
    }
    match provider {
        Provider::Claude | Provider::Mock => any(&[
            "please run /login",
            "not logged in",
            "oauth token has expired",
            "oauth token revoked",
        ]),
        Provider::Codex => any(&[
            "not logged in",
            "run `codex login`",
            "run codex login",
            "your access token could not be refreshed",
            "please log in again",
        ]),
        Provider::Cursor => any(&["not logged in", "agent login", "cursor-agent login"]),
        Provider::Amp => any(&["not logged in", "amp login"]),
        Provider::Gemini => any(&["not signed in", "set an auth method", "login required"]),
    }
}

/// Whether the CLI's own final error result (never a stray line) says it is not logged in: the
/// words above, or an authentication refusal of the CLI's own API request.
pub fn logged_out_result(provider: Provider, text: &str) -> bool {
    if logged_out_text(provider, text) {
        return true;
    }
    let t = text.to_lowercase();
    if t.contains("external api key") {
        return false;
    }
    let any = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    match provider {
        Provider::Claude | Provider::Mock => any(&[
            "invalid api key",
            "authentication_error",
            "authentication_failed",
        ]),
        Provider::Codex => any(&["401 unauthorized"]),
        Provider::Cursor => any(&["authentication required"]),
        Provider::Amp => any(&["invalid api key"]),
        Provider::Gemini => any(&["authentication required"]),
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
        assert!(logged_out_result(
            Provider::Claude,
            "Invalid API key · Please run /login"
        ));
        assert!(logged_out_result(
            Provider::Claude,
            "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\
             \"message\":\"OAuth token has expired. Please obtain a new token or refresh your \
             existing token.\"}}"
        ));
        assert!(logged_out_text(Provider::Codex, "Not logged in"));
        assert!(logged_out_result(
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
    fn a_stray_line_or_a_refused_key_is_not_a_login() {
        // Any line may carry an MCP server's or a tool's 401: only the CLI's own result counts.
        assert!(!logged_out_text(
            Provider::Codex,
            "mcp: 401 Unauthorized from https://x"
        ));
        assert!(logged_out_result(
            Provider::Codex,
            "unexpected status 401 Unauthorized"
        ));
        assert!(!logged_out_text(
            Provider::Cursor,
            "tool: authentication required"
        ));
        assert!(!logged_out_text(
            Provider::Amp,
            "fetch failed: unauthorized"
        ));
        // A key of the user's own that is refused: logging in would not fix it.
        assert!(!logged_out_result(
            Provider::Claude,
            "Invalid API key · Fix external API key"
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
            assert!(!logged_out_result(provider, text), "{provider:?}: {text}");
        }
        assert!(claude_auth_error("no_credential"));
        assert!(!claude_auth_error("rate_limit"));
    }
}
