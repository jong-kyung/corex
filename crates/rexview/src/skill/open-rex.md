5. **Open it in Rex**, in place of a review rexview already shows, with the same words after `target=`:

   ```bash
   rex do rexview_open target="--walkthrough-file $TMPDIR/rexview-walkthrough-<id>.json [target] /path/to/repository"
   ```

   Quote a path with spaces inside `target`, as a shell would: `target="--walkthrough-file '$TMPDIR/my walkthrough.json' '/path/my repository'"`. `placement=tab`, `placement=zoomed`, or `placement=overlay` chooses where it opens.

   When `REX_BLOCK` is unset, or `rex do` fails because the action doesn't exist, you are not in Rex or rexview isn't installed there. Tell the user to run the same `rexview --walkthrough-file …` command without `--check` in a terminal, and stop.

Write the walkthrough only into the temporary file. Once it opens, say so in a sentence, without summarizing the walkthrough.
