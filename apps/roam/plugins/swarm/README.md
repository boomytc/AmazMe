# Swarm

Use `/swarm` with a goal and acceptance criteria. The coordinator splits independent assignments and reviews results.
The Swarm plugin owns the board, roster, history, workspace lifecycle and overview. The subagent runtime owns
conversations, permission checks and delivery. Existing boards and pane links keep their identifiers.
Use `/skill:swarm` to invoke a local skill with the same name.

## Working with a team

- Give each independent deliverable one owner. Use a short public title per task and a shared `thread` name for
  tasks with the same outcome. Multiple threads can use the same channel. Use channels to control delivery.
- Add a read-only verifier early for complex changes. Link defects to the author by message number, rerun
  checks after each repair, and verify the combined result. The board, overview and monitor use the existing
  run. They require no additional narrator or monitoring agent.
- Set `writes: true` for authors. Readers and reviewers share the working folder. A read-only assignment
  describes the task. It does not revoke inherited tools or replace permission checks. Concurrent authors get Git
  worktrees by default. Use `workspace: "clone"` (also `"branch"`) for a separate Git database without a remote.
  Both start at committed HEAD. Use `inspect` and review the changes before passing the inspected head to `merge`.
  Cleanup retains unmerged work, changed branches and local files, including ignored files. These are separate
  checkouts on the same machine. They do not sandbox processes.
- Give an independent reviewer `dependencies: ["author"]`. A waiting reviewer wakes when the last dependency
  finishes. For follow-up work use `add` with `fork: "member-name"` to inherit completed conversation history.
  With a running source, the fork uses the boundary before its current turn. The new member keeps the source
  member's selected model unless you specify another. Other members copy the coordinator's model at launch.
- A member may delegate a smaller task. The team goal and checkout boundaries, including a read-only
  assignment, accompany the child as context. The member remains responsible for verifying results and
  reporting to the board. An ordinary child does not become a board member.
- Address one member with `@name`, a channel with `@#area`, or everyone with `@all`. Everyone receives main.
  Set `channels` in priority order. The first channel is the default for posts. The channel actions create, list,
  subscribe, unsubscribe and archive manage the roster. Archived channels remain readable.
- Read pages with `read_board({since: next})`, starting at zero. Use the returned `next` cursor, including while
  paging through busy boards. Use `channel` for explicit history or `"*"` for all channels. `swarm_wait` defaults
  to mentions. Use `mentions_only: false` for any subscribed message. End the turn when parked.
- When a handoff stalls, the monitor checks actual activity, missed mentions and outstanding dependencies.
  It retries a missed handoff once, then cites the messages for the coordinator. Routine checks use no model.

## Overview

Ask for a change in the conversation, for example “Show risks and decisions first, with compact task progress below.
Hide the team list.” The coordinator updates native sections through the `overview` action. Select a message number
to see the evidence. Changes apply to this run. Summaries stay on their own board and reuse coordinator
turns and the closing report.

## Optional Swarm Board

Install the `examples/swarm-board` folder from **Plugins → Add plugin** for the graph, playback and device defaults.
Use **Save as default on this device** to reuse the layout and field order across sessions. A layout set for a
particular run takes precedence. Turning off the extension restores the native overview without changing the run.
Re-enable it to use the saved default again, or select **Reset default** to clear it.

The monitor follows board changes and schedules a check only for unresolved handoffs or interrupted pauses. After a restart it uses the recorded timestamps. A paused or finished board has no scheduled check. Git workspace management requires a POSIX execution environment for its ownership checks, integration and cleanup.
