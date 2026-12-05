# rexview

rexview is a terminal diff viewer for [Rex](https://www.superlogical.com/rex). It shows Git changes as a file tree beside a split or unified diff, and it can ask an LLM agent to write a narrative walkthrough that explains the changes in order.

![rexview opened with shift+cmd+r beside Pi in Rex, where a comment on the walkthrough goes to Pi with m and Pi changes the code](https://raw.githubusercontent.com/jong-kyung/rexview/main/docs/demo.gif)

rexview reads and writes the version 4 walkthrough format of [Codiff](https://github.com/nkzw-tech/codiff), so a walkthrough written for Codiff opens in rexview and the other way around.

The project is in early development.

## Installation

rexview runs on macOS and Linux, on Apple silicon, ARM, and Intel or AMD processors. Install it with Homebrew:

```sh
brew install jong-kyung/tap/rexview
```

Or with the install script, which puts rexview in `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/jong-kyung/rexview/main/install.sh | sh
```

With Rust installed, `cargo install rexview` builds it from crates.io instead.

The script checks the download against its checksum. `REXVIEW_INSTALL_DIR` sets another directory, and `REXVIEW_VERSION` installs another release, such as `REXVIEW_VERSION=0.1.0`. Run in a terminal, the script then sets rexview up: with Rex there, it runs `rexview install`, and otherwise `rexview skill`, which offers the [agent skill](#the-agent-skill) alone. Homebrew says to run them.

### Upgrading

`rexview upgrade` replaces rexview with its latest release, after checking the download against its checksum. `rexview upgrade 0.1.0` installs that release instead, and `rexview upgrade --check` only says whether a newer one is out. A rexview that Homebrew installed upgrades with `brew upgrade jong-kyung/tap/rexview`, which `rexview upgrade` points to.

Once a day, rexview also looks for a newer release while you review, and the bottom line says when one is out. Set `REXVIEW_NO_UPDATE_CHECK=1` to turn that off.

Then run `rexview install`, unless the install script ran it, to open rexview from Rex, as [Opening rexview in Rex](#opening-rexview-in-rex) describes.

## Usage

### Choosing what to review

Run rexview inside a Git repository. Without arguments it shows the local changes, and an argument picks something else to review.

| Command | What it shows |
| --- | --- |
| `rexview` | The local changes, staged, unstaged, and untracked |
| `rexview 3f2a1c9` | One commit, against its first parent |
| `rexview main` | The current branch against where it left `main`, with the local changes |
| `rexview main..feature` | The changes from `main` to `feature` |
| `rexview main...feature` | The changes on `feature` since it left `main` |
| `rexview pr 75` | Pull request 75 on GitHub, also written `rexview '#75'`, or as its URL with or without `pr` |
| `rexview ../other-repo` | The local changes of another repository, and any target above can come after the path |

The top bar names what is on screen, and `q` quits.

### Moving around

A cursor marks one row of the diff, and the view follows it with a few rows to spare. The tree on the left follows the cursor too.

| Key | What it does |
| --- | --- |
| `j`, `k` | Move the cursor down or up one row |
| `ctrl+d`, `ctrl+u` | Move half a page down or up |
| `pagedown`, `pageup` | Move a page down or up |
| `g`, `G` | Jump to the top or the bottom |
| `n`, `p` | Go to the next or previous file. In a walkthrough, go to the next or previous stop, which goes on into the next chapter |
| `/` | Find text in the paths and the changed lines, ignoring case, and in a walkthrough's prose too. Folded files and cards with matches open, and in the file tree only the files with matches show. Esc leaves the one with the cursor open. The bottom bar counts the lines with matches, such as `3/12`. Enter goes to the next line with matches, Shift+Enter or Alt+Enter to the previous one, and Esc closes the search with the cursor on the last one |
| `]`, `[` | Go to the next or previous hunk |
| `h`, `l` | Scroll long lines left or right |
| `s` | Switch between the split and unified diff for this review, where the `diff_style` setting picks the one it starts with |
| `o` | Move the cursor to the other side of a split diff |
| `tab` | Move the focus between the tree and the diff |
| `b` | Hide the sidebar so the diff takes its room, or show it again, which `tab` does too |
| `,` | Change the [settings](#settings) |
| `?` | Show every key |
| `q` | Quit |

The mouse wheel scrolls the view and keeps the cursor on screen, and a click moves the cursor. Every key can be changed in the settings, as [Keys](#keys) describes.

### Walkthroughs

`rexview -w` asks an agent to write a walkthrough of what you review. Without a target it covers the local changes, or the last commit when there are none, and it works the same with any other target. The diff shows while the agent works, and the walkthrough replaces it when it is ready.

A review that Rex's key or Toggle rexview opens gets a walkthrough without `-w`, unless the `walkthrough` setting is `false` or no agent is installed.

The agent is the one the settings choose, Codex, Claude Code, or `pi`. When they choose none, it is the first of those that is installed, in that order, or Codex when none is, and the one in use must be logged in. rexview looks for each on `PATH`, for `codex` also inside Codex.app or ChatGPT.app, and for `pi` also in `~/.pi/agent/bin`, or the `bin` of `PI_CODING_AGENT_DIR`, where Pi's installer puts it. It sends the agent the diff with its tools turned off, or with Codex in a read-only sandbox, so the agent answers from the diff. These options change the agent for one run:

| Option | What it does |
| --- | --- |
| `--agent codex`, `--agent claude`, `--agent pi` | Choose the agent |
| `--model <name>` | Choose the agent's model |
| `--effort <level>` | Set the reasoning effort of Codex or Claude, or pi's thinking level |

rexview keeps every walkthrough it receives, so the same review with the same settings opens at once the next time. Press `r` to read the changes again and have the agent write the walkthrough again, starting from the one on screen, even when the changes are the same. While the agent works, rexview tells Rex how it is going, so a tab in the background shows when the walkthrough is ready or has failed.

`rexview --walkthrough-file <path>` opens a walkthrough that already exists, such as one written for Codiff. Adding `--check` only says whether its hunk ids resolve in the diff, and why not when they don't. `rexview --walkthrough-guide` prints how to write one, with its JSON schema, for an agent that writes walkthroughs itself.

### Asking the agent

Press `a` to ask the agent about the line under the cursor, or click a line of code. Type the question under the line and press Enter. The agent answers from the file's changes and the list of changed files, and the question and its answer show under the line, with the answer's markdown shown: code, bold and italic text, headings, lists, quotes, and code blocks. Each line keeps its last question until rexview quits, `d` on the answer deletes it, or the line's number or code changes, and asking about the line again replaces it once the answer is in. Questions about different lines can wait at once.

### Marking files viewed

Press `v` to mark what the cursor is on as viewed. In the file tree that is the file, and in a walkthrough it is a card. Clicking the `[ ] Viewed` checkbox at the right end of a file's or card's header marks it too. A viewed file or card folds to its header, and unmarking it brings it back.

Press `z`, or click the rest of a header, to fold or unfold a file or card without marking it. A fold lasts until rexview quits or the file changes, and marking a file or card lets its fold go.

While you read a file or card, its header stays at the top of the diff. The cursor moves over the headers, the code, and the comments, and steps over the rest, such as a walkthrough's prose, which the mouse wheel scrolls through.

rexview remembers the marks for each repository. A mark lapses when the file's changes change, so a file you have read stays read only while it is the same.

### Refreshing

While you review local changes, alone or on a branch, rexview checks the repository every few seconds and says so at the bottom when something has changed. Press `r` to read the changes again. A walkthrough follows the new diff: an agent updates the walkthrough it wrote, and a walkthrough file is read again, so whoever wrote it can update it too.

### Pull requests

`rexview pr 75` reads a pull request with the GitHub CLI, `gh`, which must be installed and logged in. A number refers to the GitHub repository of a remote, picked as the GitHub CLI picks it: `upstream`, then `github`, then `origin`, then any other. So in a fork's clone, whose `origin` is the fork and whose `upstream` is the repository it was forked from, `rexview pr 75` reads the upstream's pull request 75. A URL must name a repository that one of the remotes points at, so the fork's own pull requests open by their URL. GitLab merge requests aren't supported.

A pull request shows the review comments under the lines they are on, leaving out resolved threads and threads on lines that are gone. Each comment and reply shows whole as its own card, under who wrote it, with its markdown and its line breaks. A link shows its text underlined, and a click opens it when its address starts with `https://`. A link to anything else, such as a file or an app, shows only its text, since its address is out of sight. A comment on its way to GitHub shows under your name, marked as sending, and an agent's answer shows under the agent's name, right after what it answers. rexview starts from the files you have marked viewed on GitHub, and marking or unmarking a whole file in rexview saves it to GitHub too.

| Key | What it does |
| --- | --- |
| `c` | Write a comment on the cursor's line, which Enter sends to GitHub at once |
| `S` | Submit a review that comments, approves, or requests changes |

A comment is written under its line, in split style in that line's half, as on GitHub. The text is headed by your name as git knows it, `user.name` or else `user.email`. Enter adds the comment, Shift+Enter starts a new line, and Esc cancels. Where the terminal can't tell Shift+Enter from Enter, Alt+Enter starts a new line too. A review's summary is written in a box at the bottom of the screen.

Once GitHub has a comment, rexview reads the pull request again to show it. A comment GitHub refuses comes back to be written under its line, with the reason beside it, so Enter sends it again and Esc lets it go. `S` asks whether the review comments, approves, or requests changes, and then for a summary, which may be empty.

### Comments for an agent

A local review takes comments too, which stay in rexview until it quits. Write them with `c`, delete one with `d` on it, ask the agent about one with `a`, and press `m` to send them all as markdown to the agent that made the change. Each comes with where it is and the diff around it:

````markdown
# Address these Review Comments

1. **src/app.rs** (New line 11)

   ```diff
   @@ -10,2 +10,3 @@ fn main() {
    10/10 |     let config = load();
   +  11 |     let value = parse().unwrap();
    11/12 |     run(value);
   ```

   This unwrap panics on bad input. Handle it.
````

`m` pastes the comments into the agent's terminal in Rex, where you can add to them and send them with Enter. The agent is the one rexview was opened from, such as by the agent's skill or with shift+cmd+r over its terminal. Otherwise it is a Codex, Claude Code, or Pi that runs in the repository in the same Rex session, and rexview asks which one when there are several. When no agent takes them, rexview says why and keeps the comments, so you can start the agent and press `m` again. A review's own comments stay only until rexview quits, so send them first. The `review_comments_prefix` setting changes the heading, and an empty one leaves it out.

## Opening rexview in Rex

`rexview install` adds an action to Rex that opens rexview in a pane split from the focused one, with shift+cmd+r, and closes it again with the same key. It asks what to review in the command palette, where nothing means the local changes and the words are read as a shell reads them, so `"/tmp/my repo"` stays one path, and starts in the directory of the focused terminal. When the palette can't ask, it opens the local changes. A rexview that fails within a minute, such as outside a repository, keeps its terminal open so the error can be read.

The install writes `rexview.lua` and `rexview_open.lua` beside Rex's `init.lua`, adds `require("rexview")` to `init.lua`, and reloads Rex's configuration. `rexview.lua` holds the settings, which a second install keeps:

```lua
local settings = {
  -- key = "shift+cmd+r",    -- the key that opens and closes rexview, or false for none
  -- placement = "split",    -- split, zoomed, overlay, or tab
  -- direction = "right",    -- of a split: right or down
  -- args = { "--agent", "pi" }, -- arguments rexview always starts with
}
```

Run `rex config reload` after changing them. `rexview_open.lua` holds the actions and the path of rexview, so run `rexview install` again after moving rexview. `rex do rexview_toggle target="pr 12" placement=tab` opens a review without asking, and `rex do rexview_open target="pr 12"` opens it in place of a review rexview already shows, rather than closing that one. `rexview uninstall` removes all of it.

Run `rexview` in a terminal of Rex, with any target, such as `rexview -w pr 10`, and it opens the same way, in a pane of its own that starts in that terminal's directory, which stays free. `--here` opens rexview in the terminal itself, as it does outside Rex or when Rex can't open the pane.

### The agent skill

An agent you work with can write a walkthrough of the changes it made for rexview. When `rexview skill` or `rexview install` finds Pi, Claude Code, or Codex, by `~/.pi/agent`, `~/.claude`, or `~/.codex`, or the directory `PI_CODING_AGENT_DIR`, `CLAUDE_CONFIG_DIR`, or `CODEX_HOME` names, it offers the skill, asking first. It writes the skill once, as `~/.agents/skills/rexview/SKILL.md`, where agents share their skills and Pi and Codex read them, and links Claude Code's `skills/rexview` to it, since Claude Code reads only its own. Ask the agent for `$rexview`, or to show its change in rexview. It reads `rexview --walkthrough-guide`, writes the walkthrough, and checks it with `--check`. With rexview installed in Rex, it then opens the walkthrough there with `rexview_open`, and otherwise it gives you the command that opens it.

Running either again writes rexview's skill anew without asking, and leaves a skill of the same name that someone else wrote. `rexview uninstall` keeps the skill without its steps in Rex, and `rexview skill --remove` and `rexview implode` remove the skill and the link rexview made.

## Removing rexview

`rexview implode` removes rexview and everything it keeps on your machine:

- The action in Rex, as `rexview uninstall` does, and the agent skill
- The settings in `~/.config/rexview`
- The viewed marks, in `~/.local/state/rexview`
- The walkthroughs in `~/.cache/rexview`
- rexview itself, with the link you ran it by

It lists what it will remove and goes ahead once you type `boom`, and `rexview implode --yes` goes ahead without asking. A rexview that Homebrew installed stays for `brew uninstall jong-kyung/tap/rexview` to remove, and so does a build in a Cargo target directory.

## Settings

rexview reads settings from `config.jsonc` in `$XDG_CONFIG_HOME/rexview`, or in `~/.config/rexview` when `XDG_CONFIG_HOME` is unset. The file is JSON that may hold comments and trailing commas. `rexview install` and `rexview skill` write it when there is none, with every setting at its default and commented out.

`,` in rexview, or `rexview settings`, changes them on a screen of their own, which opens over the window in Rex and in place of the review elsewhere. A change marks its line until Save, or ctrl+s, writes the changes into the file beside the comments already there, and Cancel, or Esc, asks before it drops them. The review takes the file as soon as it is saved, whoever saves it. Theme, keys, and `diff_style` show at once, `walkthrough` applies to the next review Rex's key opens, the agent's settings and the comments heading apply to the next question, walkthrough, or `m`, and `show_whitespace` reads the diff again. The model list has the models rexview knows for each agent, then any more its CLI lists, with the agent's own default first, and Enter on it types any other model. Keys are changed in the file itself, which Enter on the Keys line opens in `$VISUAL` or `$EDITOR`.

Every setting is optional, and these are the defaults:

```jsonc
{
  // Lets your editor complete and check the settings.
  "$schema": "https://raw.githubusercontent.com/jong-kyung/rexview/main/crates/rexview/config.schema.json",

  "diff_style": "split",      // or "unified"
  "show_whitespace": false,   // true shows whitespace-only changes, which also changes walkthrough hunk ids
  "theme": "auto",            // or "dark" or "light", where auto follows the terminal's background
  "walkthrough": true,        // false opens reviews from Rex's key without one, which -w asks for anywhere

  // "agent": "codex",        // or "claude" or "pi", unless set the first of them installed
  // "model": "gpt-5.5",      // the agent's model
  // "effort": "high",        // the agent's reasoning effort, or Pi's thinking level
  // "walkthrough_prompt": "Write in Korean.",
  // "review_comments_prefix": "# Address these Review Comments",
}
```

`model` and `effort` belong to `agent`, or to the agent rexview finds installed when `agent` isn't set. Unless they are set, Codex uses gpt-6.1-terra at medium effort, Claude Code uses Sonnet at the effort it picks, and Pi uses the model and thinking level it picks. Codex takes the efforts none, minimal, low, medium, high, xhigh, max, and ultra, Claude Code takes low, medium, high, xhigh, and max, and Pi takes off, minimal, low, medium, high, xhigh, and max. An agent picked with `--agent` other than the one in the settings uses its own defaults, so `--model` and `--effort` set its model and effort.

### Keys

Key bindings go in the `keys` object of the same file. The format follows [herdr](https://github.com/herdrdev/herdr): each action takes one key or a list of keys, and listing an action replaces all of its default keys. An empty string or list unbinds the action. A key you give takes it from the default that has it, so `"next_file": "j"` leaves `move_down` only the down arrow. A key two listed actions share stays with the first in the help's order, and a key that doesn't parse is left off, and the review says which keys it left off when it opens.

```jsonc
{
  "keys": {
    "move_down": ["j", "down"], // the defaults for the cursor
    "move_up": ["k", "up"],
    "next_file": ["n", "x"],
    "switch_side": "ctrl+s",
    "help": "",
  },
}
```

A key is a character or a key name such as `enter`, `tab`, `down`, `pagedown`, or `f5`, with optional `ctrl`, `alt`, `shift`, or `cmd` modifiers joined by `+`. A capital letter means Shift. Press `?` in rexview to see every action and its keys, all of which can be rebound. A few keys stay fixed: Ctrl-C always quits, text being written takes Enter to finish, Shift+Enter or Alt+Enter for a new line, Esc to cancel, and Backspace to erase, the search takes Enter, Shift+Enter, Alt+Enter, and Esc, and any key other than `move_down` and `move_up` closes the help.

### Files and environment variables

rexview keeps these files:

- Walkthroughs in `$XDG_CACHE_HOME/rexview/walkthroughs`, or `~/.cache/rexview/walkthroughs`, and the last look for a release in `upgrade.json` beside them
- Viewed marks in `$XDG_STATE_HOME/rexview/viewed.json`, or `~/.local/state/rexview/viewed.json`

These variables point rexview at other programs: `REXVIEW_CODEX_PATH` for `codex`, `REXVIEW_CLAUDE_PATH` for `claude`, `REXVIEW_PI_PATH` for `pi`, and `REXVIEW_GH_PATH` for `gh`.

## License

rexview is under the [MIT License](LICENSE). It includes portions of [Codiff](https://github.com/nkzw-tech/codiff), which is also under the MIT License, and the license file carries Codiff's notice too.
