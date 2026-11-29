# corex

corex is a terminal diff viewer for [Rex](https://www.superlogical.com/rex) that brings the narrative LLM walkthroughs of [Codiff](https://github.com/nkzw-tech/codiff) to a Rex tab.

It reads and writes Codiff's version 4 walkthrough format, so a walkthrough authored for Codiff opens in corex and the other way around.

The project is in early development.

## Opening corex in Rex

`corex install` adds an action to Rex that opens corex over the current window with shift+cmd+r and closes it again with the same key. It asks what to review in the command palette, where nothing means the local changes and the words are read as a shell reads them, so `"/tmp/my repo"` stays one path, and starts in the directory of the focused terminal. When the palette can't ask, it opens the local changes. A corex that fails within a minute, such as outside a repository, keeps its terminal open so the error can be read.

The install writes `corex.lua` and `corex_open.lua` beside Rex's `init.lua`, adds `require("corex")` to `init.lua`, and reloads Rex's configuration. `corex.lua` holds the settings, which a second install keeps:

```lua
local settings = {
  -- key = "shift+cmd+r",    -- the key that opens and closes corex, or false for none
  -- placement = "overlay",  -- overlay, tab, split, or zoomed
  -- direction = "right",    -- of a split: right or down
  -- args = { "-w" },        -- arguments corex always starts with
}
```

Run `rex config reload` after changing them. `corex_open.lua` holds the action and the path of corex, so run `corex install` again after moving corex. `rex do corex_toggle target="pr 12" placement=tab` opens a review without asking, and `corex uninstall` removes all of it.

## Settings

corex reads settings from `config.toml` in `$XDG_CONFIG_HOME/corex`, or in `~/.config/corex` when `XDG_CONFIG_HOME` is unset. Every setting is optional, and these are the defaults:

```toml
diff_style = "split"     # or "unified"
show_whitespace = false  # true shows whitespace-only changes, which also changes walkthrough hunk ids
theme = "auto"           # or "dark" or "light", where auto follows the terminal's background

agent = "claude"         # or "pi", the agent that writes walkthroughs
claude_model = "sonnet"
# claude_effort = "high"  # low, medium, high, xhigh, or max
# pi_model = "provider/model"
# pi_thinking = "low"     # off, minimal, low, medium, high, xhigh, or max
# walkthrough_prompt = "Write in Korean."
```

## Pull requests

`corex pr 75`, `corex '#75'`, or a pull request's URL opens a GitHub pull request of the repository, read with `gh`, which must be installed and logged in. A number goes to the GitHub repository of `origin`, or of another remote when `origin` isn't on GitHub, and a URL must name a repository that one of the remotes points at. The hunk ids are Codiff's, such as `src/app.rs:pull-request:75:h1`, so a walkthrough written in either tool opens in the other. `-w` writes a walkthrough with the pull request's title and description as context. `COREX_GH_PATH` points corex at another `gh`, and GitLab merge requests aren't supported.

## Review comments

A pull request shows its review comments under the lines they are on, threads that nobody resolved and that GitHub still places on a line, as Codiff does. Press Enter on a comment for the whole thread.

Press `c` to write a comment on the cursor's line. In Rex, corex asks for the text in Rex's command palette, which takes it through the system's input method, and elsewhere, or when Rex can't ask, in a box at the bottom of the screen. Drafts show under their lines and are saved per pull request in `$XDG_STATE_HOME/corex/drafts.json`, or `~/.local/state/corex/drafts.json`. On a draft, `e` edits it, `E` edits it in `$VISUAL` or `$EDITOR`, `d` deletes it, and `a` asks the agent about it. A draft whose line is gone from the pull request shows under its file as outdated.

Press `V` to select lines of one hunk and `c` to comment on all of them, and Esc to let the selection go. On a draft, `P` sends it as a comment right away. `S` submits a review: choose Comment, Approve, or Request changes, in Rex's palette or with `c`, `a`, or `r`, write a summary or leave it empty, and every draft that still fits its line goes with it. Drafts that went out are cleared, and the pull request is read again to show them.

## Walkthroughs

`corex -w` asks an agent to write a walkthrough of the review. It reviews local changes, or the HEAD commit when there are none, and works the same with any other target. The diff shows while the agent works, and the walkthrough opens when it is ready. `--agent`, `--model`, and `--effort` override the settings for one run.

corex keeps each walkthrough in `$XDG_CACHE_HOME/corex/walkthroughs`, or `~/.cache/corex/walkthroughs`, so the same review with the same settings opens at once next time. Press `R` to have the agent write it again, starting from the walkthrough on screen, and the new one replaces the cached one. While the agent works, corex reports its progress to Rex with the [program status protocol](https://www.superlogical.com/rex/docs/build/program-status), so an unfocused tab shows when the walkthrough is ready or has failed.

corex runs `claude` or `pi` from `PATH` with their tools turned off, so the agent answers from the diff that corex sends it. `COREX_CLAUDE_PATH` and `COREX_PI_PATH` point corex at another program. `--walkthrough-file` opens a walkthrough that already exists.

## Keys

Key bindings go in the `[keys]` table of the same file. The format follows [herdr](https://github.com/herdrdev/herdr): each action takes one key or a list of keys, and listing an action replaces all of its default keys. An empty string or list unbinds the action.

```toml
[keys]
move_down = ["j", "down"]  # the defaults for the cursor
move_up = ["k", "up"]
next_file = ["n", "f"]
toggle_diff_style = "ctrl+s"
help = ""
```

A key is a character or a key name such as `enter`, `tab`, `down`, `pagedown`, or `f5`, with optional `ctrl`, `alt`, `shift`, or `cmd` modifiers joined by `+`. A capital letter means Shift. Press `?` in corex to see every action and its keys, all of which can be rebound. A few keys stay fixed: Ctrl-C always quits, the question box takes Enter to ask, Esc to cancel, and Backspace to erase, and any key other than `move_down` and `move_up` closes a popup.

Keys work with the Korean input method on, as in Rex and other terminals with the kitty keyboard protocol: corex asks for each key as its place on the keyboard and reads ㅓ as `j`, ㄲ as `R`, and ㅓ with Shift as `J`, by the two-set layout. The comment and question boxes take keys as typed, so Korean text composes there as usual.

## Moving around

`j` and `k` move a cursor one row, and the view follows it with three rows to spare. Page keys move the cursor and the view together, the mouse wheel scrolls the view and keeps the cursor on screen, and a click moves the cursor. `n`, `p`, `]`, `[`, `}`, and `{` put the cursor on the next or previous file, stop, hunk, or chapter at the top of the screen. The sidebar follows the cursor. In a split diff the cursor is on the new side, and `o` moves it to the old side and back.

## Asking the agent

Press `a` to ask the agent about the line under the cursor, or click a line of code to ask about it. Type the question, in Rex's command palette when corex runs in Rex, and press Enter. The agent answers from the file's patch and the list of changed files, as Codiff's Ask does, and the answer opens in a popup that Esc closes and `A` opens again. corex keeps no comments for local reviews, so only the last question and its answer stay.

## Refreshing

When you review local changes, alone or on a branch, corex checks the working tree every few seconds and says when it has changed. Press `r` to read the changes again. A walkthrough follows the new diff: an agent updates the one it wrote, starting from it, and a walkthrough file is read again on every refresh, even when the diff is the same, so its author can update it, with a message when it no longer fits.

## Viewed files

Press `v` to mark what the cursor is on as viewed: a file in the tree, a card in a walkthrough, or every card of a stop from its title or prose. Clicking a file or card header toggles that one too. Viewed files and cards collapse. In a pull request, corex starts from the files you have marked viewed on GitHub, and marking or unmarking a whole file there saves it to GitHub too. A mark GitHub refuses is undone with a message, and a pull request with commits newer than the review must be refreshed before files are marked. Marks are saved per repository in `$XDG_STATE_HOME/corex/viewed.json`, or `~/.local/state/corex/viewed.json`, and a mark lapses once the file's diff changes.
