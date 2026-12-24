# Goal

Start with `/goal <objective>` in the main conversation. Include the outcome, constraints and checks that would prove it. For example, `/goal Repair CSV export, check the filtered rows and run the export tests --review strict`. The goal stays in this conversation across restarts and context compaction. A branch starts without a running goal.

## Controls

- `/goal` or `/goal status` opens the current goal. The strip above the composer opens the same pane. Expand a step for its acceptance criterion, file versions and linked tool output.
- `/goal pause` or Stop halts the current run and preserves progress. `/goal resume [additional instructions]` starts a new run against the same goal. New instructions require fresh evidence. A pending question or agent report can wake a waiting goal.
- `/goal edit` opens the editor. `/goal edit <new objective>` replaces a paused goal's plan and evidence. `/goal verify` asks for a fresh final check. Editing just the limits keeps the plan. Pause a busy run before switching or revising.
- `/goal clear` archives the focused goal and removes its strip. Unfinished goals are cancelled. Completed goals keep their result and evidence. `/goal history` shows earlier goals. Creating a goal preserves the previous one. `/goal focus <number>` brings back an open goal without starting work. Resume it explicitly.
- `/goal settings` opens the defaults. `/goal settings --review strict --rounds 32` changes defaults for future goals in this conversation. Use `--` before a literal objective containing reserved command words or option names. A local skill named goal is available as `/skill:goal`.

## Optional Goal Dashboard

Install the `examples/goal-dashboard` folder from **Plugins → Add plugin** for an expandable breakdown of evidence,
remaining allowances and review rejections. The selected goal supplies the figures, including in history.
All commands, evidence, review and execution controls work without this extension.

## Execution and review

Use `--guided` for a Grill Me interview. A real question card parks the goal. The delivered answer and its status stay linked to the original conversation across restarts. A skipped choice never counts as consent.

Start the objective with `/swarm` to require a team, for example `/goal --guided --review strict -- /swarm Review the proposed export format`. After clarification and planning, the coordinator starts the board and waits for its members. Completion requires a closed board and a member report from that run. Goal does not grant permissions, merge changes or start an independent team on its own.

The agent uses `goal_update` to plan checks with optional parent steps, record evidence, and submit a candidate. `--ordered` enforces the order of checks. `--flexible` is the default. Checks marked `proof: result` require successful receipts listed in `goal_progress.sources`. Reading a board or asking a question preserves prior evidence. A correction to the proposed answer can reuse confirmed session events. Changes to the workspace require fresh evidence. Checks marked `proof: file` require a current file version. For text deliverables use `proof: answer`. An independent reviewer receives the objective, subsequent directions, settled interview answers, member reports, proposed answer, check summaries, cited tool excerpts and recent results. It has no file or tool access. Tool outputs are excerpts with links to the original results. File checks compare versions of named regular files in the working folder up to 8 MiB each. Recheck earlier work after writes.

- `--review quick` is the default for new conversations. It checks the plan and recorded evidence without another model call.
- `--review standard` selects conditional review. Multi-step goals, teams, file checks and outcomes without simple read receipts get independent review.
- `--review strict` reviews every completion candidate. A separate request to the selected model gets the requirements, evidence and proposed answer, with no tools. A rejection returns specific gaps for repair. If a check itself is wrong, the agent can replace the plan once before recording fresh evidence. The revised proposal is reviewed against the original objective. Three rejected attempts or an unusable review pause progress for the user.

The default allowance is 64 main conversation rounds, four consecutive rounds without progress and no token cap. Use `--rounds`, `--idle` and `--budget` to override them. Counts persist across automatic continuations and pauses. When a limit interrupts review, resuming picks up corrections already in the queue that were actually delivered. Unrelated chat while paused is excluded. Raise an exhausted allowance explicitly, for example `/goal resume --rounds 96`. Token totals follow the conversation's usage ledger, including review. Limits are checked at response boundaries. An in-flight response can cross a cap. Separately running agents have their own ledgers.

## Optional live verification

The default suite uses scripted model responses. To run two paid tests from `apps/roam`, supply `DEEPSEEK_API_KEY` in the environment and run the following command.

```sh
AMAZME_LIVE_GOAL=1 node --conditions=source --test plugins/goal/test/goal-live.test.ts
```

The tests route synthetic conversations to DeepSeek Flash through the worker test harness. They withhold tools on the first turn of the continuation case and corrupt one proposed answer in each case. The real model must reject the damaged answer, correct it and pass review. The second case also drives a real interview card, worker restart and a read-only Swarm assignment. The limits are 12 and 26 HTTP requests respectively, including members and reviews. Automatic provider retries are disabled.
