//! A plan's Mermaid diagrams: fenced code blocks whose info string is `mermaid`, found the way a
//! markdown renderer finds them (an opening fence of three or more backticks or tildes, indented at
//! most three spaces, closed by a fence of the same character at least as long). The page draws
//! them; one it cannot parse is sent back for a fix, and the fixed code is put back in place here,
//! by its place among the plan's Mermaid blocks, so nothing else in the plan changes.

/// One Mermaid block: where its code lies in the plan (byte offsets), the code, and how far its
/// opening fence is indented.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub code: String,
    pub indent: usize,
}

/// Would this line close a fenced block (three or more backticks or tildes, nothing after)?
pub fn closes_a_fence(line: &str) -> bool {
    fence(line).is_some_and(|(_, _, info)| info.is_empty())
}

/// The fence a line opens or closes: its character and length, or `None`.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let c = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = rest.chars().take_while(|x| *x == c).count();
    (n >= 3).then(|| (c, n, rest[n..].trim()))
}

/// The plan's Mermaid blocks, in order.
pub fn blocks(plan: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut offset = 0;
    // (fence char, fence length, is mermaid, where the code starts, indent)
    let mut open: Option<(char, usize, bool, usize, usize)> = None;
    for line in plan.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        match open {
            None => {
                if let Some((c, n, info)) = fence(text) {
                    let lang = info.split_whitespace().next().unwrap_or("");
                    open = Some((
                        c,
                        n,
                        lang.eq_ignore_ascii_case("mermaid"),
                        offset + line.len(),
                        text.len() - text.trim_start_matches(' ').len(),
                    ));
                }
            }
            Some((c, n, mermaid, start, indent)) => {
                if let Some((c2, n2, info)) = fence(text)
                    && c2 == c
                    && n2 >= n
                    && info.is_empty()
                {
                    if mermaid {
                        out.push(Block {
                            start,
                            end: offset,
                            code: plan[start..offset].to_string(),
                            indent,
                        });
                    }
                    open = None;
                }
            }
        }
        offset += line.len();
    }
    out
}

/// `plan` with the Mermaid blocks at these places replaced by the new code (places that do not
/// exist are ignored).
pub fn splice(plan: &str, fixes: &[(u32, String)]) -> String {
    let found = blocks(plan);
    let mut out = String::with_capacity(plan.len());
    let mut at = 0;
    for (i, b) in found.iter().enumerate() {
        let Some((_, code)) = fixes.iter().find(|(n, _)| usize::try_from(*n) == Ok(i)) else {
            continue;
        };
        out.push_str(&plan[at..b.start]);
        // Indented as far as the opening fence, so the block reads the same.
        let pad = " ".repeat(b.indent);
        for line in code.trim_end_matches('\n').lines() {
            if !line.is_empty() {
                out.push_str(&pad);
            }
            out.push_str(line);
            out.push('\n');
        }
        at = b.end;
    }
    out.push_str(&plan[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# Plan\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\nText.\n\n```rust\nfn main() {}\n```\n\n~~~~ Mermaid\nsequenceDiagram\n  A->>B: hi\n~~~~\n";

    #[test]
    fn finds_mermaid_blocks_only() {
        let b = blocks(PLAN);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].code, "flowchart LR\n  A --> B\n");
        assert_eq!(b[1].code, "sequenceDiagram\n  A->>B: hi\n");
        assert_eq!(&PLAN[b[0].start..b[0].end], b[0].code);
    }

    #[test]
    fn splices_only_the_named_block() {
        let fixed = splice(PLAN, &[(1, "sequenceDiagram\n  A->>B: hello".into())]);
        assert!(fixed.contains("A->>B: hello\n~~~~"));
        assert!(fixed.contains("A --> B"), "block 0 is untouched");
        assert!(fixed.contains("fn main() {}"));
        assert_eq!(splice(PLAN, &[(7, "x".into())]), PLAN, "no such block");
        // A fence inside a longer fence is code, not a block.
        let nested = "````md\n```mermaid\nx\n```\n````\n";
        assert!(blocks(nested).is_empty());
    }

    #[test]
    fn an_indented_block_stays_indented() {
        let plan = "- step\n\n  ```mermaid\n  flowchart LR\n    A --> B\n  ```\n";
        let b = blocks(plan);
        assert_eq!(b[0].indent, 2);
        let fixed = splice(plan, &[(0, "flowchart LR\n  A --> C".into())]);
        assert_eq!(
            fixed,
            "- step\n\n  ```mermaid\n  flowchart LR\n    A --> C\n  ```\n"
        );
        assert!(closes_a_fence("~~~") && closes_a_fence("  ````") && !closes_a_fence("```js"));
    }
}
