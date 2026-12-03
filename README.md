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
  - **Pick lines**: click a line in a side's diff to add just that line to the
    result (shift-click for a range); click a picked line to drop it. Picks
    go at the end of the result in click order, so you can interleave lines
    from different sides, and each keeps its side's colour in the result.
    Clicking a line of a side you took whole drops only that line.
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

