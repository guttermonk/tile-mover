//! tile-mover -- move live zellij panes between tabs from a shell.
//!
//! zellij can already do this: its plugin API has `break_panes_to_tab_with_id`,
//! and the UI binds `BreakPane`, `BreakPaneLeft` and `BreakPaneRight`. What it
//! has no equivalent of is a *command*. `zellij action move-pane` only moves a
//! pane inside its own tab, the BreakPane actions are reachable from keybinds
//! alone, and `zellij action send-keys` writes to a pane rather than going
//! through the keybind layer -- so a script holding a pane id has no way to put
//! that pane in another tab.
//!
//! This plugin is that command and nothing else. It takes one line over
//! `zellij pipe`, performs the move, and answers on the pipe's stdout with the
//! destination tab. There is no UI; `render` draws nothing.
//!
//! Why a pane id and a tab id rather than a direction: the panes being moved
//! need not be focused, and `BreakPaneRight` would have to be repeated once per
//! tab of distance with the pane focused for each step.
//!
//! What a move does NOT change, checked in a scratch session against zellij
//! 0.46.2 rather than assumed: the process keeps running -- same pid, same
//! connections, same scrollback -- a pane keeps whichever layer it was in, so a
//! floating pane arrives floating and a tiled pane arrives tiled, and a
//! floating pane keeps its x, y, width and height.

use std::collections::{BTreeMap, HashSet};
use zellij_tile::prelude::*;

const USAGE: &str = "usage: <pane-id>[,<pane-id>...] <tab-id>|new[:name] [--focus] [--float]";

#[derive(Default)]
struct TileMover {
    permission: Permission,

    /// Every pane in the session, from the last `PaneUpdate`. `None` until the
    /// first one arrives, which is the difference between "that pane does not
    /// exist" and "nothing is known yet".
    panes: Option<HashSet<PaneId>>,

    /// Requests that arrived before this plugin could act on them. Their CLI
    /// pipes are blocked, so each one is a caller still waiting for an answer.
    deferred: Vec<Request>,
}

#[derive(Default, PartialEq)]
enum Permission {
    #[default]
    Pending,
    Granted,
    Denied,
}

struct Request {
    /// The CLI pipe to answer on. This is `PipeSource::Cli`'s string, which is
    /// the `--name` the caller passed (or a generated id when it passed none),
    /// and is what the `cli_pipe_*` calls key on.
    pipe: String,
    panes: Vec<PaneId>,
    dest: Dest,
    focus: bool,
    float: bool,
}

enum Dest {
    /// A tab's STABLE id, as `zellij action current-tab-info` reports under
    /// `id:`. Deliberately not its position: `break_panes_to_tab_with_index`
    /// silently dropped panes whenever a tab's position had drifted from its id
    /// -- closing an earlier tab recompacts positions and leaves ids alone --
    /// and that was only fixed upstream in zellij-org/zellij#5990, after the
    /// 0.46.2 this is built against. The id-based call never had the bug.
    Tab(usize),
    New(Option<String>),
}

impl ZellijPlugin for TileMover {
    fn load(&mut self, _configuration: BTreeMap<String, String>) {
        // ChangeApplicationState covers the move itself, ReadCliPipes is what
        // lets a `zellij pipe` message reach `pipe` below at all, and
        // ReadApplicationState is for the pane manifest the existence check
        // below rests on.
        request_permission(&[
            PermissionType::ChangeApplicationState,
            PermissionType::ReadCliPipes,
            PermissionType::ReadApplicationState,
        ]);
        subscribe(&[EventType::PermissionRequestResult, EventType::PaneUpdate]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(status) => {
                self.permission = match status {
                    PermissionStatus::Granted => Permission::Granted,
                    PermissionStatus::Denied => Permission::Denied,
                };
            }
            Event::PaneUpdate(manifest) => {
                self.panes = Some(
                    manifest
                        .panes
                        .into_values()
                        .flatten()
                        .map(|pane| {
                            if pane.is_plugin {
                                PaneId::Plugin(pane.id)
                            } else {
                                PaneId::Terminal(pane.id)
                            }
                        })
                        .collect(),
                );
            }
            _ => {}
        }

        self.answer_deferred();
        false
    }

    fn pipe(&mut self, pipe_message: PipeMessage) -> bool {
        let PipeSource::Cli(pipe) = pipe_message.source else {
            return false;
        };

        // A payload of None is the pipe ending, which is what arrives after the
        // unblock below. There is nothing to do with it.
        let Some(payload) = pipe_message.payload else {
            return false;
        };

        // Hold the caller open for as long as this takes. Without it there is
        // no guarantee the `zellij pipe` process is still listening when the
        // answer is written, and the answer is the only way a script can tell a
        // completed move from a dropped one.
        block_cli_pipe_input(&pipe);

        match parse(&payload, pipe) {
            Err((pipe, why)) => reply(&pipe, Err(why)),
            Ok(request) => {
                self.deferred.push(request);
                self.answer_deferred();
            }
        }
        false
    }

    /// Headless. The plugin is launched by `zellij pipe --plugin`, which starts
    /// it in the background, and it has nothing to show in any case.
    fn render(&mut self, _rows: usize, _cols: usize) {}
}

impl TileMover {
    /// Answers every request that can now be answered, and leaves the rest
    /// queued. Called after each event as well as on arrival, because what a
    /// request waits for -- the permission result, the first pane manifest --
    /// arrives as an event and may already have done so.
    fn answer_deferred(&mut self) {
        if self.permission == Permission::Pending {
            return;
        }

        if self.permission == Permission::Denied {
            for request in std::mem::take(&mut self.deferred) {
                reply(
                    &request.pipe,
                    Err("permission denied for tile-mover".to_string()),
                );
            }
            return;
        }

        let Some(panes) = &self.panes else {
            return; // No manifest yet, so existence cannot be judged.
        };

        for request in std::mem::take(&mut self.deferred) {
            // Checked here rather than left to zellij, which answers a move of
            // a pane that does not exist with the destination tab id and no
            // error -- indistinguishable from having moved something. A caller
            // holding a remembered pane id needs that to fail, because failing
            // is what tells it the id is stale.
            let missing: Vec<String> = request
                .panes
                .iter()
                .filter(|pane| !panes.contains(pane))
                .map(name_pane_id)
                .collect();

            let outcome = if missing.is_empty() {
                perform(&request)
            } else {
                Err(format!("no such pane: {}", missing.join(", ")))
            };

            reply(&request.pipe, outcome);
        }
    }
}

/// `Ok` carries the destination tab id, which for a `new` destination is the
/// only way the caller learns which tab was made.
fn perform(request: &Request) -> Result<usize, String> {
    let moved = match &request.dest {
        Dest::Tab(tab_id) => break_panes_to_tab_with_id(&request.panes, *tab_id, request.focus),
        Dest::New(name) => break_panes_to_new_tab(&request.panes, name.clone(), request.focus),
    };

    let Some(tab_id) = moved else {
        return Err(
            "zellij refused the move -- check that the destination tab id exists".to_string(),
        );
    };

    // Only for deliberately turning a tiled pane into a floating one. A pane
    // that was already floating needs nothing: both the layer and the geometry
    // survive the move. There is no geometry option here for the same reason --
    // `zellij action change-floating-pane-coordinates --pane-id` already sets
    // those from a shell, and a second way to say it could only disagree.
    if request.float {
        float_multiple_panes(request.panes.clone());
    }

    Ok(tab_id)
}

/// Writes the answer, sets the exit code the `zellij pipe` process will carry,
/// and releases the caller -- in that order, so nothing is still buffered when
/// the CLI is let go.
fn reply(pipe: &str, outcome: Result<usize, String>) {
    match outcome {
        Ok(tab_id) => {
            cli_pipe_output(pipe, &format!("{tab_id}\n"));
            set_cli_pipe_exit_code(pipe, 0);
        }
        Err(why) => {
            cli_pipe_output(pipe, &format!("tile-mover: {why}\n"));
            set_cli_pipe_exit_code(pipe, 1);
        }
    }
    unblock_cli_pipe_input(pipe);
}

/// On failure the pipe id is handed back, because the caller still has to be
/// answered on it and the request it would have been carried in does not exist.
fn parse(payload: &str, pipe: String) -> Result<Request, (String, String)> {
    let mut words = payload.split_whitespace();

    let (Some(pane_ids), Some(dest)) = (words.next(), words.next()) else {
        return Err((pipe, USAGE.to_string()));
    };

    let panes = match pane_ids.split(',').map(parse_pane_id).collect() {
        Ok(panes) => panes,
        Err(why) => return Err((pipe, why)),
    };

    let dest = match dest.split_once(':') {
        Some(("new", name)) => Dest::New(Some(name.to_string())),
        _ if dest == "new" => Dest::New(None),
        _ => match dest.parse() {
            Ok(tab_id) => Dest::Tab(tab_id),
            Err(_) => return Err((pipe, format!("`{dest}` is not a tab id or `new`: {USAGE}"))),
        },
    };

    let mut request = Request {
        pipe,
        panes,
        dest,
        focus: false,
        float: false,
    };

    for word in words {
        match word {
            "--focus" => request.focus = true,
            "--float" => request.float = true,
            _ => return Err((request.pipe, format!("unknown flag `{word}`: {USAGE}"))),
        }
    }

    Ok(request)
}

/// The spelling `zellij action list-panes` prints and `$ZELLIJ_PANE_ID` holds.
/// A bare number is a terminal, as it is everywhere else in zellij's CLI.
fn parse_pane_id(word: &str) -> Result<PaneId, String> {
    let (constructor, number): (fn(u32) -> PaneId, &str) = match word.split_once('_') {
        Some(("terminal", number)) => (PaneId::Terminal, number),
        Some(("plugin", number)) => (PaneId::Plugin, number),
        _ => (PaneId::Terminal, word),
    };

    number
        .parse()
        .map(constructor)
        .map_err(|_| format!("`{word}` is not a pane id: {USAGE}"))
}

/// Back into the spelling the caller used, for error messages.
fn name_pane_id(pane_id: &PaneId) -> String {
    match pane_id {
        PaneId::Terminal(id) => format!("terminal_{id}"),
        PaneId::Plugin(id) => format!("plugin_{id}"),
    }
}

register_plugin!(TileMover);
