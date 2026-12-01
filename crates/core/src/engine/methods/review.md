# Review the change

Review the task's whole change cold: you get the task, not the plan, so read the change as someone who has to live with it.

1. **Read the whole diff first**, against the task description, and the code around it. Read each changed function whole, not only the changed lines.
2. **Make a candidate list.** Look for:
   - what the task asks for and the change does not do;
   - bugs and failure paths: for each new call that can fail, what does the user see when it does?
   - regressions in code the change touched or relies on;
   - the same mistake repeated elsewhere in the diff.
3. **Verify every candidate before you raise it.** Confirm the failure: read the code path end to end, or run something (a test, a throwaway script, the app). Drop a candidate you cannot confirm, or record it as a `note`. Never raise a finding to fix on a guess.
4. **Raise a finding to fix only with a confirmed scenario**: the input or state, and the wrong result it gives.
5. **From the second round on, review what changed since the last round**, and rule on every open finding: is it fixed, still open, a duplicate, or was development's dispute right?
