# manydiff

A GUI for resolving jj conflicts with many (3+) sides. jj's external merge
tools only get 2-sided conflicts; manydiff reads the conflict straight from the
repo instead.

```sh
cargo install --path .
cd some/jj/repo
manydiff                       # every conflicted file
manydiff a.txt src/b.rs        # just these (paths relative to cwd)
```

- Left: conflicted files with resolved/total counts. The current file expands
  to list its conflicts: status (open, the picked sides' colours, edited),
  line range in the result, and a one-line hint. Click a conflict to jump to it.
- Middle: the current conflict, one card per side, each with a diff against
  its base, change id, summary, and expandable full commit message.
  - **Take**: use only this side. **Append/Remove**: build the result from
    several sides in the order you pick them.
  - **Edit result**: opens the whole result file in an editor, with the cursor on
    the current conflict. Stage sides first, then tweak on top. Edited lines
    are attributed to the conflict (or unconflicted text) they belong to, so
    choosing sides for *other* conflicts afterwards keeps your edits. Choosing
    sides again for an edited conflict replaces that conflict's edit.
  - **PR link**: if `gh` is installed and the repo has a GitHub remote, each
    side shows its PR (found via bookmarks on the commit, then by commit hash).
  - **Dismiss**: set a side aside while you work out the merge. It collapses to
    one line at the bottom, doesn't change the result, and **Restore** brings it back.
- Right: the full resulting file, live, tinted by where each line came from.
  Unresolved conflicts stay red. Click a line to jump to its conflict.

Save (⌘S) writes the file to the working copy. Unresolved conflicts are written
back as jj markers, so partial saves are safe. Exit status is 0 only if every
loaded file was saved fully resolved.

Keys (also in the Conflict menu, and Help → Keyboard Shortcuts): `j`/`k` or ⌥⌘↓/⌥⌘↑ conflict,
`J`/`K` or ⇧⌘]/⇧⌘[ file, `1`–`9` or ⌘1–⌘9 take side, `e` or ⌘E edit result (⌘E again to finish), `u` or ⌘⌫ reset, `b` or ⌘B show/hide the file list,
`⌘S` save, `⌘Q` quit.

Try it on a throwaway repo with 4-sided conflicts:

```sh
scripts/make-demo-repo.sh /tmp/demo && cd /tmp/demo && cargo run --manifest-path ~/path/to/manydiff/Cargo.toml
```

## Working on the UI

- `scripts/dev.sh`: rebuilds and relaunches the app on a fresh demo repo
  (`manydiff --demo`) every time you save a source file. Uses `watchexec`.
- `scripts/shot.sh out.png [keys…]`: renders the demo off-screen to a PNG after
  replaying keystrokes, e.g. `scripts/shot.sh /tmp/a.png "1 j" "2" "cmd-e"`.
  It doesn't show a window or need screen-recording permission, so coding
  agents can see what they change. Built with `--features shots`, which
  turns on gpui's off-screen renderer.
