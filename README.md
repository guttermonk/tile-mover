# tile-mover

Move live zellij panes between tabs from the command line.

zellij can already do this. Its plugin API has `break_panes_to_tab_with_id`, and
its UI binds `BreakPane`, `BreakPaneLeft` and `BreakPaneRight`. What it has no
equivalent of is a *command*:

- `zellij action move-pane` only moves a pane inside its own tab.
- The `BreakPane*` actions are reachable from keybinds alone — `zellij action
  break-pane` is not a subcommand.
- `zellij action send-keys` writes to a pane rather than going through the
  keybind layer, so it cannot press those keys either.

So a script holding a pane id has no way to put that pane in another tab.
tile-mover is a headless plugin that fills in the missing command.

## Use

```sh
zellij pipe --plugin file:/path/to/tile-mover.wasm --name tile-mover \
  -- "terminal_7 3"
```

```
<pane-id>[,<pane-id>...] <tab-id>|new[:name] [--focus] [--float]
```

| | |
|---|---|
| `<pane-id>` | `terminal_7`, `plugin_2`, or a bare number (a terminal), as `zellij action list-panes` prints them and `$ZELLIJ_PANE_ID` holds them. Several, comma-separated, move together. |
| `<tab-id>` | A tab's **stable id**, as `zellij action current-tab-info` reports under `id:`. Not its position. |
| `new[:name]` | Move into a new tab instead, optionally named. |
| `--focus` | Also move focus to the destination tab. Off by default, so a move does not disturb where you are looking. |
| `--float` | Float the panes after the move. Only needed to turn a *tiled* pane into a floating one; a pane that was already floating stays floating. |

It prints the destination tab id and exits 0, or prints `tile-mover: <reason>`
to the pipe and exits 1. So a shell caller can just branch on the exit code:

```sh
if zellij pipe --plugin "file:$wasm" --name tile-mover -- "$pane $tab" >/dev/null
then
  zellij action focus-pane-id "$pane"
fi
```

### Tab id, not tab position

`break_panes_to_tab_with_index` silently dropped panes whenever a tab's position
had drifted from its id — closing an earlier tab recompacts positions and leaves
ids alone — and that was only fixed in
[zellij#5990](https://github.com/zellij-org/zellij/pull/5990), after the 0.46.2
this is built against. The id-based call never had the bug, so this takes an id
and nothing else.

## What a move preserves

Checked by driving a scratch zellij 0.46.2 session from a script, not assumed:

- **The process.** Same pid, so connections, scrollback and whatever the program
  was in the middle of all survive. This is the whole point: a pane you have
  put work into can follow you instead of being restarted.
- **The layer.** A floating pane arrives floating; a tiled pane arrives tiled.
  `--float` is therefore only for deliberately changing that.
- **A floating pane's geometry.** Same x, y, width and height on the other side,
  so nothing needs restoring. There is deliberately no geometry option here —
  `zellij action change-floating-pane-coordinates --pane-id` already sets those
  from a shell, and a second way to say it could only disagree.

## A pane that does not exist is an error

zellij answers a move of a nonexistent pane with the destination tab id and no
error, which is indistinguishable from having moved something. tile-mover checks
the pane manifest first and fails instead, because a caller holding a *remembered*
pane id needs that to fail — failing is what tells it the id is stale. A batch
containing one bad id moves nothing.

## Permissions

On first use zellij asks you to approve `ChangeApplicationState` (the move),
`ReadCliPipes` (receiving the piped line at all) and `ReadApplicationState` (the
pane manifest behind the check above). Approve once with `y`; the grant is
remembered in `~/.cache/zellij/permissions.kdl`, keyed by the plugin's path.

A request that arrives while that prompt is still unanswered is held, not
dropped, and is carried out as soon as you approve — so the caller blocks rather
than silently doing nothing.

## Build

```sh
cargo build --release --target wasm32-wasip1
# -> target/wasm32-wasip1/release/tile-mover.wasm
```

or `nix build`, which puts it at `result/bin/tile-mover.wasm`. The flake also
exposes `overlays.default` and a devShell with zellij in it.

Built against `zellij-tile` 0.46.2.
