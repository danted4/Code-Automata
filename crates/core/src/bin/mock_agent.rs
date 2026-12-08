//! `mock-agent`: a scripted stand-in for an agent CLI, for tests and dev builds.
//!
//! Speaks Claude Code's stream-json on stdout and takes the same session flags:
//!
//! ```text
//! mock-agent --scenario <file> [--session-id <id> | --resume <id>] [--record <file>] [--read-only | --review]
//! ```
//!
//! The prompt is read from stdin. The scenario is JSON:
//!
//! ```json
//! { "rules": [ { "whenPrompt": "dev-2", "steps": [...], "resumeSteps": [...], "onceFile": "f" } ],
//!   "steps": [...], "resumeSteps": [...] }
//! ```
//!
//! The first rule whose `whenPrompt` text appears in the prompt (or, for a list, every one of its
//! texts) is played; with no match, the
//! top-level `steps` are. A rule with `onceFile` plays only while that file does not exist and
//! creates it, so a step can fail or hang the first time and behave on a retry. `resumeSteps`, when
//! present, replaces `steps` for a `--resume` invocation. Each step is one of:
//!
//! | Step | Effect |
//! | --- | --- |
//! | `{"text": "…"}` | assistant text |
//! | `{"thinking": "…"}` | assistant thinking |
//! | `{"tool": {"name", "input", "output", "isError", "durationMs"}}` | a tool_use, a silent pause of `durationMs`, then its tool_result |
//! | `{"invalidUtf8": "stdout" \| "stderr"}` | a line of bytes that are not UTF-8 |
//! | `{"toolStart": {"name", "input"}}` | a tool_use whose result never comes |
//! | `{"write": {"path", "content"}}` | write a file under the cwd (refused with `--read-only`) |
//! | `{"stderr": "…"}` | a line on stderr |
//! | `{"sleepMs": n}` | pause |
//! | `{"waitFile": {"path", "ms"}}` | wait until the file exists, at most `ms` (default 5000) |
//! | `{"spawnChild": {"command", "pidFile"}}` | start `command` with `sh -c` (`cmd /C` on Windows), inheriting stdout, and write its pid |
//! | `{"spawnChild": {"sleepMs", "pidFile"}}` | start a copy of this binary that sleeps for `sleepMs` (inheriting stdout) and write its pid; every platform |
//! | `{"result": {"subtype", "text", "isError", "structured", "costUsd"}}` | the final result line (`costUsd`, default 0, is reported as Claude Code reports it: the session's running total; `denials` is passed through as `permission_denials`) |
//! | `{"rateLimit": {"inSecs": n, "type", "text"}}` | Claude's usage-limit ending: a rejected `rate_limit_event` of `type` (default `five_hour`) resetting in `n` seconds (no `inSecs`: no reset time) and an error result saying `text` (default "You've hit your session limit") |
//! | `{"loggedOut": {"text"}}` | Claude's ending without a login: an error result saying `text` (default "Not logged in · Please run /login") with `api_error` `no_credential` |
//! | `{"exit": n}` | exit now with code n |
//! | `{"hang": true}` | never finish |
//!
//! Each invocation is appended to the `--record` file as one JSON line: the arguments, the prompt,
//! the cwd, whether it was a resume, and its `PATH`.

use std::io::{Read, Write};
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    std::process::exit(run());
}

fn shell(line: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/D", "/S", "/C"]).raw_arg(format!("\"{line}\""));
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c").arg(line);
        cmd
    }
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `mock-agent --dump-args <file> ARGS...`: write ARGS to <file> as JSON and exit (tests that
    // check how arguments survive a launcher such as a Windows .cmd shim).
    if let [flag, file, rest @ ..] = args.as_slice()
        && flag == "--dump-args"
    {
        let _ = std::fs::write(file, json!(rest).to_string());
        return 0;
    }
    // A child started by a portable spawnChild step: `mock-agent --sleep-ms n`. With
    // `--pid-file f` it first writes its own pid there (tests that start it from a shell).
    if let [flag, ms, rest @ ..] = args.as_slice()
        && flag == "--sleep-ms"
    {
        if let [pf, file] = rest
            && pf == "--pid-file"
        {
            let _ = std::fs::write(file, std::process::id().to_string());
        }
        std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(60_000)));
        return 0;
    }
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let Some(scenario_path) = flag("--scenario") else {
        eprintln!("mock-agent: --scenario <file> is required");
        return 2;
    };
    let resume = flag("--resume");
    let session_id = resume
        .clone()
        .or_else(|| flag("--session-id"))
        .unwrap_or_else(|| "mock-session".to_string());
    // Read-only and review runs both refuse the scripted write steps.
    let read_only = args.iter().any(|a| a == "--read-only" || a == "--review");

    let mut prompt = String::new();
    let _ = std::io::stdin().read_to_string(&mut prompt);

    if let Some(record) = flag("--record") {
        let cwd = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let line = json!({ "args": args, "prompt": prompt, "cwd": cwd, "resume": resume.is_some(),
                "path": std::env::var("PATH").unwrap_or_default() });
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(record)
        {
            // One write of the whole line: being killed mid-line (a pause right after start)
            // must not leave half a record for the next invocation to run into.
            let _ = f.write_all(format!("{line}\n").as_bytes());
        }
    }

    let scenario: Value = match std::fs::read_to_string(&scenario_path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => {
            eprintln!("mock-agent: cannot read scenario {scenario_path}: {e}");
            return 2;
        }
    };
    let rule = scenario
        .get("rules")
        .and_then(Value::as_array)
        .and_then(|rules| {
            rules.iter().find(|r| {
                // `whenPrompt` is one text, or a list of texts that must all appear (one task's
                // step: its title and the step's marker).
                let matches = match r.get("whenPrompt") {
                    Some(Value::String(w)) => prompt.contains(w.as_str()),
                    Some(Value::Array(all)) => {
                        !all.is_empty()
                            && all
                                .iter()
                                .all(|w| w.as_str().is_some_and(|w| prompt.contains(w)))
                    }
                    _ => false,
                };
                let once = r.get("onceFile").and_then(Value::as_str);
                matches && once.is_none_or(|f| !std::path::Path::new(f).exists())
            })
        });
    if let Some(f) = rule.and_then(|r| r.get("onceFile")).and_then(Value::as_str) {
        let _ = std::fs::write(f, "used");
    }
    let source = rule.unwrap_or(&scenario);
    let steps = match (resume.is_some(), source.get("resumeSteps")) {
        (true, Some(Value::Array(s))) => s.clone(),
        _ => source
            .get("steps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    };

    emit(&json!({ "type": "system", "subtype": "init", "session_id": session_id }));
    for (n, step) in steps.iter().enumerate() {
        if let Some(text) = step.get("text").and_then(Value::as_str) {
            assistant(&session_id, json!({ "type": "text", "text": text }));
        } else if let Some(text) = step.get("thinking").and_then(Value::as_str) {
            assistant(&session_id, json!({ "type": "thinking", "thinking": text }));
        } else if let Some(tool) = step.get("tool") {
            let id = format!("tool-{n}");
            assistant(
                &session_id,
                json!({ "type": "tool_use", "id": id, "name": tool.get("name"), "input": tool.get("input") }),
            );
            if let Some(ms) = tool.get("durationMs").and_then(Value::as_u64) {
                std::thread::sleep(Duration::from_millis(ms));
            }
            tool_result(
                &session_id,
                &id,
                tool.get("output").and_then(Value::as_str).unwrap_or(""),
                tool.get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            );
        } else if let Some(tool) = step.get("toolStart") {
            assistant(
                &session_id,
                json!({ "type": "tool_use", "id": format!("tool-{n}"), "name": tool.get("name"), "input": tool.get("input") }),
            );
        } else if let Some(write) = step.get("write") {
            let id = format!("tool-{n}");
            let path = write
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("out.txt");
            assistant(
                &session_id,
                json!({ "type": "tool_use", "id": id, "name": "Write", "input": { "file_path": path } }),
            );
            if read_only {
                tool_result(
                    &session_id,
                    &id,
                    "Write is not available in read-only mode",
                    true,
                );
            } else {
                let content = write.get("content").and_then(Value::as_str).unwrap_or("");
                match std::fs::write(path, content) {
                    Ok(()) => tool_result(&session_id, &id, "written", false),
                    Err(e) => tool_result(&session_id, &id, &e.to_string(), true),
                }
            }
        } else if let Some(stream) = step.get("invalidUtf8").and_then(Value::as_str) {
            let bytes: &[u8] = b"\xff\xfe not utf-8 \xc3\x28\n";
            if stream == "stderr" {
                let _ = std::io::stderr().write_all(bytes);
            } else {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(bytes);
                let _ = out.flush();
            }
        } else if let Some(line) = step.get("stderr").and_then(Value::as_str) {
            eprintln!("{line}");
        } else if let Some(wait) = step.get("waitFile") {
            // Until a file exists (a child writing its pid), at most `ms` (default 5000).
            let path = wait.get("path").and_then(Value::as_str).unwrap_or("");
            let limit = wait.get("ms").and_then(Value::as_u64).unwrap_or(5000);
            let start = std::time::Instant::now();
            while !std::path::Path::new(path).exists()
                && start.elapsed() < Duration::from_millis(limit)
            {
                std::thread::sleep(Duration::from_millis(20));
            }
        } else if let Some(ms) = step.get("sleepMs").and_then(Value::as_u64) {
            std::thread::sleep(Duration::from_millis(ms));
        } else if let Some(child) = step.get("spawnChild") {
            let spawned = match child.get("sleepMs").and_then(Value::as_u64) {
                Some(ms) => std::env::current_exe().and_then(|me| {
                    std::process::Command::new(me)
                        .args(["--sleep-ms", &ms.to_string()])
                        .spawn()
                }),
                None => shell(
                    child
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or("sleep 60"),
                )
                .spawn(),
            };
            match spawned {
                Ok(c) => {
                    if let Some(pid_file) = child.get("pidFile").and_then(Value::as_str) {
                        let _ = std::fs::write(pid_file, c.id().to_string());
                    }
                }
                Err(e) => eprintln!("mock-agent: spawn failed: {e}"),
            }
        } else if let Some(result) = step.get("result") {
            emit(&json!({
                "type": "result",
                "subtype": result.get("subtype").and_then(Value::as_str).unwrap_or("success"),
                "is_error": result.get("isError").and_then(Value::as_bool).unwrap_or(false),
                "result": result.get("text").and_then(Value::as_str).unwrap_or(""),
                "structured_output": result.get("structured").cloned().unwrap_or(Value::Null),
                "session_id": session_id,
                "num_turns": steps.len(),
                "total_cost_usd": result.get("costUsd").and_then(Value::as_f64).unwrap_or(0.0),
                "permission_denials": result.get("denials").cloned().unwrap_or_else(|| json!([])),
            }));
        } else if let Some(limit) = step.get("rateLimit") {
            let resets_at = limit.get("inSecs").and_then(Value::as_i64).map(|secs| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                i64::try_from(now).unwrap_or(0) + secs
            });
            let kind = limit
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("five_hour");
            let text = limit
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("You've hit your session limit");
            let mut info = json!({ "status": "rejected", "rateLimitType": kind });
            if let Some(at) = resets_at {
                info["resetsAt"] = json!(at);
            }
            emit(&json!({
                "type": "rate_limit_event",
                "rate_limit_info": info,
                "session_id": session_id,
            }));
            emit(&json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": text,
                "session_id": session_id,
                "num_turns": steps.len(),
            }));
        } else if let Some(logged_out) = step.get("loggedOut") {
            // Claude Code's ending without a login, as captured (`claude-logged-out.ndjson`).
            let text = logged_out
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("Not logged in · Please run /login");
            emit(&json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": text,
                "api_error": "no_credential",
                "api_error_status": null,
                "session_id": session_id,
                "num_turns": steps.len(),
                "total_cost_usd": 0,
            }));
        } else if let Some(code) = step.get("exit").and_then(Value::as_i64) {
            return i32::try_from(code).unwrap_or(1);
        } else if step.get("hang").and_then(Value::as_bool) == Some(true) {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
    }
    0
}

fn emit(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn assistant(session_id: &str, block: Value) {
    emit(&json!({
        "type": "assistant",
        "session_id": session_id,
        "message": { "role": "assistant", "content": [block] },
    }));
}

fn tool_result(session_id: &str, id: &str, output: &str, is_error: bool) {
    emit(&json!({
        "type": "user",
        "session_id": session_id,
        "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": id, "content": output, "is_error": is_error }
        ] },
    }));
}
