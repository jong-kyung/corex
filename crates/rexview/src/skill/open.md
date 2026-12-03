5. **Hand it over.** rexview opens it in a terminal, so give the user the same command without `--check`:

   ```bash
   rexview --walkthrough-file $TMPDIR/rexview-walkthrough-<id>.json [target] /path/to/repository
   ```

Write the walkthrough only into the temporary file. Once it checks, give the command in a sentence, without summarizing the walkthrough.
