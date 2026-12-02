---
name: rexview
description: Write a narrative walkthrough of a code change and open it in rexview, the diff viewer inside Rex. Use when the user writes "$rexview" or "/rexview", says "open rexview" or "show me in rexview", or asks to walk through or review a change in rexview.
---

<!-- "rexview install" wrote this skill. To remove it, run "rexview uninstall". -->

# rexview

Write the walkthrough yourself, since you hold the conversation that produced the change. rexview owns the format, checks the walkthrough against the diff, and shows it, so this skill only hands it over.

1. **Read the guide.** It explains the format, the hunk ids, and the rules, and ends with the JSON schema:

   ```bash
   rexview --walkthrough-guide
   ```

2. **Pick the change.** Default to the local changes. If the user named a target, such as a commit, a branch, a range, or a pull request, use that, written as rexview takes it: `HEAD`, `main`, `main..feature`, or `pr 12`. Anchor every hunk id against that diff.

3. **Write the JSON** to a new temporary file outside the repository, such as `$TMPDIR/rexview-walkthrough-<id>.json`, with a file-writing tool or a quoted heredoc (`<<'EOF'`).

4. **Check it** against the diff, naming the repository so the check reads the right one:

   ```bash
   rexview --walkthrough-file $TMPDIR/rexview-walkthrough-<id>.json --check [target] /path/to/repository
   ```

   When a hunk id doesn't resolve, the check fails and lists the diff's real ids. Fix the document and check it again until it says every hunk id resolves.

5. **Open it in Rex**, in place of a review rexview already shows, with the same words after `target=`:

   ```bash
   rex do rexview_open target="--walkthrough-file $TMPDIR/rexview-walkthrough-<id>.json [target] /path/to/repository"
   ```

   Quote a path with spaces inside `target`, as a shell would: `target="--walkthrough-file '$TMPDIR/my walkthrough.json' '/path/my repository'"`. `placement=tab`, `placement=split`, or `placement=overlay` chooses where it opens.

   When `REX_BLOCK` is unset, or `rex do` fails because the action doesn't exist, you are not in Rex or rexview isn't installed there. Tell the user to run the same `rexview --walkthrough-file …` command without `--check` in a terminal, and stop.

Write the walkthrough only into the temporary file. Once it opens, say so in a sentence, without summarizing the walkthrough.
