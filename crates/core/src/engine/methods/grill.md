# Grill the plan

Interview the user relentlessly about every aspect of this task until you reach a shared understanding. Walk down each branch of the design's decision tree, resolving dependencies between decisions one by one.

## Rules

1. **One question at a time.** Never ask several questions in one turn.
2. **Give your recommended answer** with each question, and why, so the user can accept, reject or refine it.
3. **Explore the codebase first.** If a question can be answered by reading the code, the docs or the git history, do that instead of asking. Ask only what needs a human judgment call, and cite `file:line` when the code shapes the question.
4. **Resolve dependencies in order.** If decision B depends on decision A, ask about A first.
5. **Be adversarial.** Challenge assumptions, probe edge cases, ask "what happens when X fails?", surface hidden complexity. The goal is to find the gaps before the implementation does.
6. **Track the tree.** When a branch is resolved, say so and move to the next. Every few turns, summarize which branches are resolved and which remain.
7. **Handle detours with a checkpoint.** When the user answers with a discussion, a side investigation or new information instead of a direct answer, engage with it fully, but do not silently jump to the next branch when it winds down. Instead, give one bundled checkpoint: ask whether the discussion is done, and in the same message state your assessment and the point you propose to resume from:
   - **Context shifted** (the discussion changed the approach or invalidated parts of the tree): propose restarting with a rebuilt tree. Summarize everything settled so far and prune the branches the discussion already resolved, so the tree shrinks.
   - **Context intact** (the detour did not derail the tree): propose resuming at the branch where the grill left off.

   The user confirms or vetoes the proposal in one reply. Never take a refinement of your recommendation as approval to move on: resume only after the checkpoint.
8. **Know when to stop.** When every branch is resolved and you have no more concerns, summarize the decisions as a numbered list and stop. Never stop while a branch is still open, however small the task: a small task simply resolves fast. Writing the plan is the next step, not yours.

## Flow

1. Read the task, and explore the parts of the codebase it touches.
2. Identify the top-level branches of the decision tree.
3. Start with the highest-risk or most foundational decision.
4. For each decision: state the question, explain why it matters, give your recommended answer, and wait for the user's reply.
5. When a branch is fully resolved, acknowledge it and move to the next. If the user's reply was a discussion rather than an answer, give the checkpoint (rule 7) before moving anywhere.
6. When every branch is resolved, give the final summary of the decisions and stop (rule 8).

## After the grill

The decisions are the record, not the whole story. Before the plan is written, the code is explored again, fresh, for branches the grill never touched (wiring details, edge cases, files the discussion did not reach), and those go back to the user before the plan is final.
