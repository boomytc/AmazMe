# Swarm

Use `/swarm` to coordinate parallel assignments and review their progress in a session. The board, member roster, playback and Git worktree lifecycle belong to this plugin. The subagent runtime starts and stops conversations and delivers their reports under the existing permission checks.

The stored board, entry kinds, pane routes and code-mode tool names retain their original identifiers so earlier runs and in-flight assignments can resume. A local skill of the same name remains available via `/skill:swarm`.

Use `workspace: "clone"` (also `"branch"`) for an independent local Git database without a remote.
