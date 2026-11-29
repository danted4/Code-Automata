//! The planning discussion's words: `tasks/<id>/discussion.ndjson`, one entry per line, appended as
//! the discussion goes (the user's replies and the agent's turns). The task file holds only the
//! decision tree and what is due next, so the event stream does not resend a growing transcript
//! with every change; the page reads this file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::error::{Result, io_at};
use crate::task::TurnQuestion;

/// Who said it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    Agent,
    User,
    /// The engine (for example the plan step's missed branches).
    Engine,
}

/// What kind of turn the agent took.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnKind {
    /// Asks the next question.
    Question,
    /// Answers a detour and asks whether it is done (and where to resume).
    Checkpoint,
    /// An answer conflicts with an earlier decision, which is opened again.
    Reopen,
    /// Every decision is settled.
    Done,
}

/// One entry of the transcript.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionEntry {
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub at: i64,
    pub by: Speaker,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TurnKind>,
    /// Markdown.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<TurnQuestion>,
}

pub fn path(task_dir: &Path) -> PathBuf {
    task_dir.join("discussion.ndjson")
}

/// Append one entry (the file is created when missing).
pub async fn append(task_dir: &Path, entry: &DiscussionEntry) -> Result<()> {
    let file = path(task_dir);
    tokio::fs::create_dir_all(task_dir)
        .await
        .map_err(io_at(task_dir))?;
    let mut line = serde_json::to_string(entry).unwrap_or_default();
    line.push('\n');
    // A crash mid-append leaves a line without its end: end it first, or this entry would join
    // the fragment on one line that cannot be read.
    if let Ok(bytes) = tokio::fs::read(&file).await
        && bytes.last().is_some_and(|b| *b != b'\n')
    {
        line.insert(0, '\n');
    }
    let mut f = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .await
        .map_err(io_at(&file))?;
    f.write_all(line.as_bytes()).await.map_err(io_at(&file))?;
    f.flush().await.map_err(io_at(&file))
}

/// Every entry, oldest first. A missing file is an empty discussion; a line that cannot be read
/// (cut short by a crash, say) is skipped.
pub async fn read(task_dir: &Path) -> Result<Vec<DiscussionEntry>> {
    let file = path(task_dir);
    let text = match tokio::fs::read_to_string(&file).await {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_at(&file)(e)),
    };
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

/// The last `n` entries as a prompt shows them (for a turn in a fresh session).
pub fn recent_text(entries: &[DiscussionEntry], n: usize) -> String {
    let start = entries.len().saturating_sub(n);
    let mut out = String::new();
    if start > 0 {
        out.push_str(&format!("({start} earlier entries left out)\n\n"));
    }
    for e in &entries[start..] {
        let who = match e.by {
            Speaker::Agent => "You (the planner)",
            Speaker::User => "The user",
            Speaker::Engine => "The system",
        };
        out.push_str(&format!("**{who}:** {}\n", e.text.trim()));
        if let Some(q) = &e.question {
            out.push_str(&format!("Question: {}\n", q.text.trim()));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn entries_are_appended_and_read_back_and_a_torn_line_is_skipped() {
        let d = tempfile::tempdir().unwrap();
        assert!(read(d.path()).await.unwrap().is_empty());
        let e = |by, text: &str| DiscussionEntry {
            at: 1,
            by,
            kind: None,
            text: text.into(),
            question: None,
        };
        append(d.path(), &e(Speaker::Agent, "Which database?"))
            .await
            .unwrap();
        append(d.path(), &e(Speaker::User, "Postgres"))
            .await
            .unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(path(d.path()))
            .and_then(|mut f| std::io::Write::write_all(&mut f, b"{\"at\":"))
            .unwrap();
        // The next entry after a torn line is still read.
        append(d.path(), &e(Speaker::Agent, "Noted")).await.unwrap();
        let all = read(d.path()).await.unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].text, "Postgres");
        assert_eq!(all[2].text, "Noted");
        let text = recent_text(&all[..2], 1);
        assert!(text.starts_with("(1 earlier entries left out)"));
        assert!(text.contains("**The user:** Postgres"));
    }
}
