//! The stream parsers against real (sanitized) output captured from each CLI.
#![allow(clippy::unwrap_used)]

use ca_core::agent::cursor::CursorParser;
use ca_core::agent::limits::LimitScope;
use ca_core::agent::stream_json::StreamJson;
use ca_core::agent::{AgentEvent, LineParser, Parsed, ResultInfo};

struct Parsed_ {
    events: Vec<AgentEvent>,
    result: Option<ResultInfo>,
}

fn parse(name: &str, mut parser: impl LineParser) -> Parsed_ {
    let path = format!(
        "{}/tests/fixtures/streams/{name}.ndjson",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut events = Vec::new();
    let mut result = None;
    for line in std::fs::read_to_string(path).unwrap().lines() {
        for p in parser.parse(line) {
            match p {
                Parsed::Event(e) => events.push(e),
                Parsed::Result(r) => {
                    assert!(result.is_none(), "{name}: two result events");
                    result = Some(r);
                }
            }
        }
    }
    let sessions = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::Session { .. }))
        .count();
    assert_eq!(sessions, 1, "{name}: session reported {sessions} times");
    Parsed_ { events, result }
}

fn tool_names(events: &[AgentEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolUse { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

fn texts(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn claude_killed_run_has_no_result() {
    let p = parse("claude-killed", StreamJson::default());
    assert!(p.result.is_none());
    assert_eq!(tool_names(&p.events)[0], "Write");
}

#[test]
fn claude_resumed_run_completes() {
    let p = parse("claude-resumed", StreamJson::default());
    let r = p.result.unwrap();
    assert!(r.succeeded());
    assert!(r.text.unwrap().contains("DONE"));
    assert!(r.cost_usd.is_some());
    assert!(r.turns.is_some());
}

#[test]
fn claude_structured_output_is_read() {
    let p = parse("claude-structured", StreamJson::default());
    let r = p.result.unwrap();
    assert!(r.succeeded());
    let s = r.structured.unwrap();
    assert_eq!(s["echo"], "hi");
    assert!(tool_names(&p.events).contains(&"Bash"));
    let results = p
        .events
        .iter()
        .filter(|e| matches!(e, AgentEvent::ToolResult { .. }))
        .count();
    assert!(results >= 1);
}

#[test]
fn claude_read_only_refusal_still_succeeds_with_an_answer() {
    let p = parse("claude-readonly", StreamJson::default());
    let r = p.result.unwrap();
    assert!(
        r.succeeded(),
        "the turn succeeds even though the write was refused"
    );
    assert!(r.text.unwrap().contains("couldn't"));
}

#[test]
fn cursor_killed_run_has_no_result() {
    let p = parse("cursor-killed", CursorParser::default());
    assert!(p.result.is_none());
}

#[test]
fn cursor_resumed_run_completes() {
    let p = parse("cursor-resumed", CursorParser::default());
    assert!(p.result.unwrap().succeeded());
    assert!(!tool_names(&p.events).is_empty());
}

#[test]
fn cursor_ask_mode_answers_in_text() {
    let p = parse("cursor-ask", CursorParser::default());
    let r = p.result.unwrap();
    assert!(r.succeeded());
    assert!(r.text.unwrap().contains("Ask mode"));
    assert_eq!(tool_names(&p.events), ["read"]);
}

#[test]
fn cursor_tool_calls_become_tool_events() {
    let p = parse("cursor-shell", CursorParser::default());
    let uses: Vec<_> = p
        .events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolUse { name, input, .. } => Some((name.clone(), input.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(uses[0].0, "shell");
    assert_eq!(uses[0].1["command"], "printf hi > c.txt");
    assert!(
        p.events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolResult { .. }))
    );
    assert!(!texts(&p.events).is_empty());
}

#[test]
fn amp_killed_run_reports_an_error_result() {
    let p = parse("amp-killed", StreamJson::default());
    let r = p.result.unwrap();
    assert_eq!(r.subtype.as_deref(), Some("error_during_execution"));
    assert!(r.is_error);
    assert!(!r.succeeded());
}

#[test]
fn amp_blocked_turn_reports_success_but_tool_errors_are_visible() {
    let p = parse("amp-blocked", StreamJson::default());
    assert!(
        p.result.unwrap().succeeded(),
        "Amp calls this success; judging the work is the engine's job"
    );
    assert_eq!(tool_names(&p.events), ["shell_command", "apply_patch"]);
}

#[test]
fn amp_runs_complete() {
    for name in ["amp-resumed", "amp-shell"] {
        let p = parse(name, StreamJson::default());
        assert!(p.result.unwrap().succeeded(), "{name}");
        assert!(texts(&p.events).contains("DONE"), "{name}");
    }
}

#[test]
fn claude_usage_limit_takes_the_structured_reset_time() {
    let p = parse("claude-rate-limited", StreamJson::default());
    let r = p.result.unwrap();
    assert!(!r.succeeded());
    assert_eq!(
        r.rate_limit,
        Some(ca_core::agent::limits::RateLimit {
            resets_at: Some(1_764_359_100),
            scope: LimitScope::Account,
        })
    );
    // Only the result and the rate_limit_event count, never what the agent said.
    assert!(texts(&p.events).contains("rate limiter"));
}

#[test]
fn claude_usage_limit_falls_back_to_the_text() {
    let r = parse("claude-rate-limited-text", StreamJson::default())
        .result
        .unwrap();
    assert_eq!(r.rate_limit.and_then(|l| l.resets_at), Some(1_764_359_100));
}

#[test]
fn an_ordinary_claude_error_is_not_a_limit() {
    let mut parser = StreamJson::default();
    let line = r#"{"type":"result","subtype":"error_max_turns","is_error":true,"result":"Reached the maximum number of turns","session_id":"s"}"#;
    let Some(Parsed::Result(r)) = parser.parse(line).into_iter().last() else {
        panic!("no result");
    };
    assert_eq!(r.rate_limit, None);
    // An agent's success that mentions limits is a success.
    let line = r#"{"type":"result","subtype":"success","is_error":false,"result":"Fixed: you've hit your usage limit message now shows the reset","session_id":"s"}"#;
    let Some(Parsed::Result(r)) = parser.parse(line).into_iter().last() else {
        panic!("no result");
    };
    assert!(r.succeeded());
    assert_eq!(r.rate_limit, None);
}

#[test]
fn amp_errors_carry_their_text() {
    let r = parse("amp-error", StreamJson::amp()).result.unwrap();
    assert_eq!(
        r.text.as_deref(),
        Some("Rate limit exceeded for this model; try again later")
    );
    assert_eq!(
        r.rate_limit,
        Some(ca_core::agent::limits::RateLimit {
            resets_at: None,
            scope: LimitScope::Run,
        })
    );
}

#[test]
fn cursor_reports_a_usage_limit_only_when_the_stream_ends() {
    let mut parser = CursorParser::default();
    let p = parse("cursor-usage-limit", CursorParser::default());
    assert!(p.result.is_none());
    let path = format!(
        "{}/tests/fixtures/streams/cursor-usage-limit.ndjson",
        env!("CARGO_MANIFEST_DIR")
    );
    for line in std::fs::read_to_string(path).unwrap().lines() {
        parser.parse(line);
    }
    let r = parser.finish(&[]).unwrap();
    assert!(r.rate_limit.is_some());
    // Or on stderr alone.
    let mut quiet = CursorParser::default();
    let tail = ["Error: You've hit your usage limit for Auto".to_string()];
    assert!(quiet.finish(&tail).unwrap().rate_limit.is_some());
    assert!(CursorParser::default().finish(&["boom".into()]).is_none());
}

fn result_of(parser: &mut StreamJson, lines: &[&str]) -> ResultInfo {
    let mut result = None;
    for line in lines {
        for p in parser.parse(line) {
            if let Parsed::Result(r) = p {
                result = Some(r);
            }
        }
    }
    result.unwrap()
}

#[test]
fn an_earlier_refusal_does_not_make_a_later_error_a_limit() {
    let rejected = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1764359100,"rateLimitType":"five_hour"}}"#;
    let allowed = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1764359100}}"#;
    let max_turns = r#"{"type":"result","subtype":"error_max_turns","is_error":true,"result":"Reached the maximum number of turns"}"#;
    let api_500 = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":500,"result":"API Error: 500"}"#;
    // Refused, then allowed again (a fallback model, overage), then another error.
    let r = result_of(&mut StreamJson::default(), &[rejected, allowed, max_turns]);
    assert_eq!(r.rate_limit, None);
    // Still refused, but the result is not a limit.
    let r = result_of(&mut StreamJson::default(), &[rejected, api_500]);
    assert_eq!(r.rate_limit, None);
    // A weekly Opus limit holds back Opus only.
    let opus = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1764359100,"rateLimitType":"seven_day_opus"}}"#;
    let limit = r#"{"type":"result","subtype":"success","is_error":true,"result":"You've hit your Opus limit · resets Mon 12am"}"#;
    let r = result_of(&mut StreamJson::default(), &[opus, limit]);
    assert_eq!(
        r.rate_limit.unwrap().scope,
        LimitScope::Model(Some("opus".into()))
    );
    // A plain 429 holds back only this run.
    let busy = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"result":"API Error: 429 Too Many Requests"}"#;
    let r = result_of(&mut StreamJson::default(), &[busy]);
    assert_eq!(r.rate_limit.unwrap().scope, LimitScope::Run);
}

#[test]
fn a_blank_amp_result_does_not_hide_its_error() {
    let line = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"","error":"Rate limit exceeded"}"#;
    let r = result_of(&mut StreamJson::amp(), &[line]);
    assert_eq!(r.text.as_deref(), Some("Rate limit exceeded"));
}

#[test]
fn codex_items_become_events_and_the_last_message_is_the_answer() {
    use ca_core::agent::codex::CodexParser;
    let p = parse("codex-dev", CodexParser::default());
    assert_eq!(tool_names(&p.events), ["shell", "shell", "edit"]);
    let failed: Vec<bool> = p
        .events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult { is_error, .. } => Some(*is_error),
            _ => None,
        })
        .collect();
    assert_eq!(failed, [false, true, false]);
    assert!(
        p.events
            .iter()
            .any(|e| matches!(e, AgentEvent::Thinking { text } if text.contains("Reading")))
    );
    let r = p.result.unwrap();
    assert!(r.succeeded(), "a reconnect error is not the end: {r:?}");
    assert_eq!(
        r.structured.unwrap()["summary"],
        "Added the limit check in src/lib.rs"
    );
    assert_eq!(
        r.session_id.as_deref(),
        Some("0199a213-81c0-7800-8aa1-bbab2a035a53")
    );
}

#[test]
fn codex_usage_limit_is_a_limit_on_the_account() {
    use ca_core::agent::codex::CodexParser;
    let r = parse("codex-usage-limit", CodexParser::default())
        .result
        .unwrap();
    assert!(!r.succeeded());
    let limit = r.rate_limit.unwrap();
    assert_eq!(limit.scope, LimitScope::Account);
    assert!(limit.resets_at.is_some());
    // With no turn result, the error line alone still says it.
    let mut parser = CodexParser::default();
    parser.parse(r#"{"type":"thread.started","thread_id":"t"}"#);
    parser.parse(r#"{"type":"error","message":"You've hit your usage limit."}"#);
    assert!(parser.finish(&[]).unwrap().rate_limit.is_some());
    assert!(CodexParser::default().finish(&["boom".into()]).is_none());
}

#[test]
fn gemini_deltas_join_and_tool_errors_show() {
    use ca_core::agent::gemini::GeminiParser;
    let p = parse("gemini-dev", GeminiParser::default());
    assert_eq!(tool_names(&p.events), ["run_shell_command", "write_file"]);
    let text = texts(&p.events);
    assert!(text.contains("Looking at the code."), "{text}");
    assert!(
        text.contains(r#"{"summary":"done","handoff":""}"#),
        "{text}"
    );
    assert!(p.events.iter().any(
        |e| matches!(e, AgentEvent::ToolResult { id, is_error: true, .. } if id == "write_file-2")
    ));
    let r = p.result.unwrap();
    assert!(r.succeeded());
    assert_eq!(r.text, None, "the answer is the run's text");
}

#[test]
fn gemini_quota_and_missing_login() {
    use ca_core::agent::gemini::GeminiParser;
    let r = parse("gemini-quota", GeminiParser::default())
        .result
        .unwrap();
    assert!(!r.succeeded());
    assert_eq!(r.rate_limit.unwrap().scope, LimitScope::Model(None));
    // Not signed in: exit 41 with no result, the reason only on stderr.
    let tail = ["Please set an Auth method in your settings.json".to_string()];
    let r = GeminiParser::default().finish(&tail).unwrap();
    assert!(r.text.unwrap().contains("not signed in"));
    assert!(r.rate_limit.is_none());
}

#[test]
fn an_older_claude_code_that_does_not_know_a_flag_says_which_and_what_to_do() {
    let tail = [
        "error: unknown option '--effort'".to_string(),
        "(Did you mean --verbose?)".to_string(),
    ];
    let r = StreamJson::default().finish(&tail).unwrap();
    assert!(r.is_error);
    let text = r.text.unwrap();
    assert!(
        text.contains("`--effort`") && text.contains("Default"),
        "{text}"
    );
    assert!(StreamJson::default().finish(&["boom".into()]).is_none());
    assert!(StreamJson::amp().finish(&tail).is_none());
}

#[test]
fn refused_tool_calls_are_read_with_their_telling_input() {
    let mut parser = StreamJson::default();
    let line = serde_json::json!({
        "type": "result", "subtype": "success", "is_error": false, "result": "done",
        "session_id": "s", "num_turns": 2,
        "permission_denials": [
            { "tool_name": "Bash", "tool_use_id": "t1",
              "tool_input": { "command": "cat > tests/_qa2.js <<'EOF'\nconst x = 1;\nEOF",
                              "description": "write a throwaway test" } },
            { "tool_name": "Write", "tool_use_id": "t2", "tool_input": { "file_path": "/tmp/a.js" } },
            { "tool_name": "Grep", "tool_use_id": "t3", "tool_input": { "pattern": "TODO", "path": "src" } },
            { "tool_name": "WebFetch", "tool_use_id": "t4", "tool_input": null },
            { "tool_name": "Task", "tool_use_id": "t5", "tool_input": {} },
            { "unexpected": true }
        ]
    })
    .to_string();
    let r = parser
        .parse(&line)
        .into_iter()
        .find_map(|p| match p {
            Parsed::Result(r) => Some(r),
            _ => None,
        })
        .expect("a result");
    assert_eq!(r.denials.len(), 5, "an entry without a tool is skipped");
    assert_eq!(r.denials[2].input, "TODO", "what was searched, not where");
    assert_eq!(
        (r.denials[3].input.as_str(), r.denials[4].input.as_str()),
        ("", "")
    );
    assert_eq!(r.denials[0].tool, "Bash");
    assert_eq!(
        r.denials[0].input,
        "cat > tests/_qa2.js <<'EOF' const x = 1; EOF"
    );
    assert_eq!(r.denials[1].input, "/tmp/a.js");
}

#[test]
fn a_live_claude_run_with_a_refused_call_reports_it() {
    // Captured from Claude Code 2.1.337 (`--permission-mode default`, a Bash redirection), trimmed.
    let p = parse("claude-denied", StreamJson::default());
    let r = p.result.unwrap();
    assert!(r.succeeded());
    assert_eq!(r.denials.len(), 1);
    assert_eq!(r.denials[0].tool, "Bash");
    assert_eq!(r.denials[0].input, "echo hello > out.txt");
}

#[test]
fn a_claude_run_without_a_login_says_so() {
    // Captured from Claude Code 2.1.339 with an empty CLAUDE_CONFIG_DIR, trimmed.
    let r = parse("claude-logged-out", StreamJson::default())
        .result
        .unwrap();
    assert!(!r.succeeded());
    assert!(r.logged_out);
    assert!(r.rate_limit.is_none());
    assert_eq!(r.text.as_deref(), Some("Not logged in · Please run /login"));
}

#[test]
fn expired_logins_and_missing_ones_are_told_from_other_errors() {
    use ca_core::agent::codex::CodexParser;
    use ca_core::agent::gemini::GeminiParser;
    let line = |v: serde_json::Value| v.to_string();
    // Claude: an expired token is an API 401.
    let mut claude = StreamJson::default();
    let expired = claude.parse(&line(serde_json::json!({
        "type": "result", "subtype": "success", "is_error": true,
        "result": "API Error: 401 OAuth token has expired. Please run /login",
        "api_error_status": 401
    })));
    let Some(Parsed::Result(r)) = expired.into_iter().next() else {
        panic!("no result")
    };
    assert!(r.logged_out);
    // A usage limit is not a login.
    let mut claude = StreamJson::default();
    let limit = claude.parse(&line(serde_json::json!({
        "type": "result", "subtype": "success", "is_error": true,
        "result": "You've hit your session limit · resets 3pm"
    })));
    let Some(Parsed::Result(r)) = limit.into_iter().next() else {
        panic!("no result")
    };
    assert!(!r.logged_out);
    assert!(r.rate_limit.is_some());
    // An ordinary error is neither.
    let mut claude = StreamJson::default();
    let plain = claude.parse(&line(serde_json::json!({
        "type": "result", "subtype": "error_during_execution", "is_error": true,
        "result": "Something broke"
    })));
    let Some(Parsed::Result(r)) = plain.into_iter().next() else {
        panic!("no result")
    };
    assert!(!r.logged_out);
    // Codex: a failed turn, and an error line without one.
    let mut codex = CodexParser::default();
    let failed = codex.parse(&line(serde_json::json!({
        "type": "turn.failed", "error": { "message": "unexpected status 401 Unauthorized" }
    })));
    let Some(Parsed::Result(r)) = failed.into_iter().next() else {
        panic!("no result")
    };
    assert!(r.logged_out);
    let r = CodexParser::default()
        .finish(&["Error: Not logged in".to_string()])
        .unwrap();
    assert!(r.logged_out);
    assert!(CodexParser::default().finish(&["boom".into()]).is_none());
    // Cursor reports it on stderr; Gemini's missing sign-in is a login too.
    let r = CursorParser::default()
        .finish(&["Error: Authentication required. Please run 'agent login'".to_string()])
        .unwrap();
    assert!(r.logged_out);
    let r = GeminiParser::default()
        .finish(&["Please set an Auth method in your settings.json".to_string()])
        .unwrap();
    assert!(r.logged_out);
    // Amp's error field.
    let mut amp = StreamJson::amp();
    let out = amp.parse(&line(serde_json::json!({
        "type": "result", "subtype": "error_during_execution", "is_error": true,
        "error": "Not logged in. Run `amp login`."
    })));
    let Some(Parsed::Result(r)) = out.into_iter().next() else {
        panic!("no result")
    };
    assert!(r.logged_out);
}

#[test]
fn a_login_read_from_stderr_only_in_the_cli_own_words() {
    use ca_core::agent::codex::CodexParser;
    // Amp and Claude Code may stop before any result, saying so on stderr.
    let r = StreamJson::amp()
        .finish(&["Not logged in. Run `amp login` first.".to_string()])
        .unwrap();
    assert!(r.logged_out);
    let r = StreamJson::default()
        .finish(&["Not logged in · Please run /login".to_string()])
        .unwrap();
    assert!(r.logged_out);
    // An MCP server's 401 on stderr is not Codex's login.
    assert!(
        CodexParser::default()
            .finish(&["mcp client: 401 Unauthorized".to_string()])
            .is_none()
    );
    // A successful result that talks about logins is a success.
    let mut claude = StreamJson::default();
    let ok = claude.parse(
        &serde_json::json!({
            "type": "result", "subtype": "success", "is_error": false,
            "result": "Added a login page; users who are not logged in see it."
        })
        .to_string(),
    );
    let Some(Parsed::Result(r)) = ok.into_iter().next() else {
        panic!("no result")
    };
    assert!(r.succeeded() && !r.logged_out);
}

#[test]
fn a_refused_key_of_the_users_own_is_an_error_not_a_login() {
    // Claude Code 2.1.339 with an invalid key: a 401 and "Fix external API key".
    let mut claude = StreamJson::default();
    let out = claude.parse(
        &serde_json::json!({
            "type": "result", "subtype": "success", "is_error": true,
            "result": "Invalid API key · Fix external API key",
            "api_error_status": 401, "api_error": "authentication_failed"
        })
        .to_string(),
    );
    let Some(Parsed::Result(r)) = out.into_iter().next() else {
        panic!("no result")
    };
    assert!(r.is_error && !r.logged_out);
}
