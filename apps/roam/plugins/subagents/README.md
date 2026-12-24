# Subagents

Subagents are helpers any agent in a session can start: each a conversation of the session with its own
name, model, folder and tools. Callers can message children and wait for results. The main agent can also
stop and archive them. The bar, list and tabs let people follow and message each agent.

## What it adds

- **Subagents** (thing kind `pi.subagents.tools`, a configuration): a switch (`enabled`, on until switched) and its
  Use tick ("Start and message subagents", agents only, Viewer), which gives the agents the subagent tools while the
  switch is on; and Agents pick their own tools (`manage`, kept in `disabled`, the switches off besides `enabled`):
  off, the agents don't get the kind's own tools below. Pi has one, seeded at Global, so every session has the tools
  unless it is switched off, a place disables it, or a place overrides it with its own (Override here, switched its
  own way).
- **The subagents themselves** live on the session's agent thing (`pi.sessions.agent`, the sessions plugin's): each a
  row with its name (unique among the session's subagents not archived), model, location, tools allowlist, whether it
  was forked, and whether it is archived.
- **The subagents' bar**, **list** and **tab** (`SubagentsBar`, `SubagentPane`), placed by the coding app's session
  frame, and the subagent tools' cards in the transcript.
- **Open subagent…**, a command menu command.

## For agents

While the effective Subagents thing grants Use and is enabled, each conversation with code mode can
call `pi__subagents__tools__spawn` directly or from a script. Both paths share the same permission
checks, registration and result. Scripts can discover the other actions with
`api("pi__subagents__tools")`. Every agent can spawn, send, answer and list. Only the main agent
can update and stop other agents through these tools.

The collaboration section names the spawn tool and explains report delivery.
Request `api("pi__subagents__tools")` for a handoff example. Ordinary sessions
can work directly or delegate at any level. Reading, editing, running commands, encountering errors
and repeating a check do not add delegation reminders. The explicit `/swarm` workflow is separate.

- `spawn({ name, task, handoff?, context?, model?, location?, tools?, wait? | once?, schema? })`: starts a subagent working on
  `task` at once. `context: "fresh"` (default) starts with the task alone, `"fork"` from your conversation as it was
  before this turn. `model` and `location` (`{ folder, machine? }`) left out: yours (the model as it is now). `tools`:
  an allowlist of direct tools, `codemode` and whole code-mode namespaces; left out: all of yours; `[]`: none but code
  mode with spawn, send, answer and list.
  The default tool selection inherits the caller's allowlist. It returns the name, conversation and tools granted.
  Independent assignments can run alongside the caller's work. State the interfaces and give each writer
  separate files. Keep shared edits and final checks with the integrator. Omit `wait` to continue immediately.
  Use `wait: true` for a blocking dependency, or group blocking calls in a script with `Promise.all`.
  An asynchronous report reaches its immediate caller, even after that caller has replied.
  It does not automatically propagate up the tree. A member relying on a child should collect its
  result before reporting completion.
- `handoff` is optional. Plain tasks without shared context pass through unchanged.
  `objective` and `constraints` are for information safe to share down the branch. A new objective
  replaces the inherited one. Constraints accumulate. These fields survive a restart and are copied
  from the delegator even if a different conversation supplied fork history.
  `additionalContext`, `validation` and `priorAttempt` are specific to the recipient.
  The assignment and checks appear under `<original_task>`. Previous changes, test evidence and
  open risks appear separately under `<prior_attempt>`. A fresh assignment does not copy chat history.
  `purpose` selects guidance for delivery (default), diagnosis or review. Use fresh context for
  independent acceptance, ask for reproducible evidence and verify the result after any repair.
  The purpose does not grant or restrict tools.
- `send({ to, message, wait? })`: a message to a subagent, or `to: "main"`; it reaches the receiver at its next step,
  also mid-turn. The main agent's send restores an archived subagent.
- `answer({ name })`: its latest answer now, never waiting:
  `{ state: working | idle | failed | stopped, text?, result? }`.
- `update({ name, model?, location?, tools? })`: changes its model, location or tools; `null` goes back to yours
  (the model as it is now).
- `stop({ name, archive? })`: stops its work; `archive` also puts it away.
- `list({ archived? })`: the agents and the tools the caller may give. Nested agents include their parent conversation key.

Without `wait`, a call answers at once and the subagent's answer comes back as a message from it
(`<sender kind="subagent" …>`, with its outcome), also mid-turn: the script ends, the agent keeps working and ends the
turn when done, never polling. With `wait: true` on spawn or send the call resolves with `{ text }`, `{ result }` or
`{ error }` instead, and nothing is reported; `once: true` on spawn waits the same and archives it once it answered (for
fan-out); `schema` (a JSON Schema of an object, on a spawn with `wait` or `once`) gives it a `reply` tool, and the call
resolves with `{ result }`. A subagent's final answer is its report; its `send` is for questions and notes while it
works. A subagent changes its own model, thinking and location with `pi__sessions__session__configure`, never its
tools.

```ts
const all = await Promise.all(["src", "test"].map((dir) => tools.pi__subagents__tools__spawn({
	name: "dead-" + dir, task: `List dead code in ${dir}/.`, tools: ["read"], once: true,
	schema: { type: "object", properties: { items: { type: "array", items: { type: "string" } } }, required: ["items"] },
})));
return all.map((a) => a.result?.items ?? a.error);
```

The Subagents things themselves: `pi__subagents__tools__config({ thing })` answers `{ enabled, disabled }`;
`__switch({ thing, tool?, on })` (`tool`: `subagent`, left out, the subagent tools, or `manage`) and
`__make({ workspace?, enabled?, disabled? })` (answers `{ thing, applies }`; a make takes the switches in effect
there for those it leaves out) need Admin for agents, so a session's own agents can't switch their subagents back on. They can still delete an override
living in their own session (they are its Editors): to keep a session's subagents off, switch off or disable the
Subagents thing at a place above it, or lock Pi's in `pi.json`. While `manage` is off where the Subagents thing is in
effect, the agents don't get these three tools, and a call of one is refused.

## For people

- **The bar** above the composer counts running branches. A parent and its active children count as one.
  The failure count and total include individual agents at all visible levels. Press the bar to open the list.
- **The list** groups branches by status. Use the count beside a name to expand its children.
  Search by name past eight agents. A child stays visible when its parent is archived. Archive all applies only
  to completed branches. Restore individual conversations in the Archived section.
- **Open a tab** by clicking the name in the tree, a launch line, a report sender or Open subagent… in the
  command menu. A waiting spawn links to the child as soon as it registers. Each conversation keeps its
  own composer and tab. In a child tab, expand Worked for and then Message from Parent Agent to inspect
  the assignment. Answers and links to further delegations stay visible.
- **Stop** a running agent in the list or its composer. This targets just that conversation. Other agents,
  including its children, continue independently and can be stopped separately.
- A place's Settings has the Subagents thing: its switch and Agents pick their own tools (Edit: people at Editor),
  Override here to switch them another way below, or Disable here, and agents there and below start no subagents.

## Configuration

Pi's Subagents thing takes its switch (`enabled`) from `pi.json`; with `"lock": true` it is fixed everywhere (nobody
switches it, nor `manage`, which keeps the value it had; no place hides or overrides it):

```jsonc
{ "kinds": { "pi.subagents.tools": { "value": { "enabled": false }, "lock": true } } }
```

## Rules

- Archive (Participant on the session's agent thing) archives or restores a subagent; registering one and choosing
  its tools (Start subagents, Editor) are the agents' only: people never set a subagent's tools.
- A spawn's model must be one the session's model providers offer; a subagent never runs on another model than the
  one asked for.
- Namespaces are granted whole: a single tool inside a namespace can't be named. Code mode with spawn, send, answer and list
  (and a one-shot's `reply`) is always kept; the namespace itself is never given.
- Archiving stops a subagent's work as a person's Stop does and withdraws what stays queued. The main conversation's
  Stop never reaches a subagent. A person's Stop of a subagent is reported to each sender once: "The user stopped this
  subagent."
- A subagent's message to an archived sibling is refused; only the main agent's send (and a person's) restores one.
- No cap: subagents run on the session's one worker and share its budget.
- Switching it off or losing Use only stops offering the tools: subagents already running go on, messages already
  sent still arrive, and pending deliveries resume after a restart. A script's call after the switch is refused.

## Live verification

The opt-in test in `test/deepseek-live.test.ts` uses a temporary workspace and the built-in DeepSeek provider.
It makes paid `deepseek-flash` calls with high thinking for a synthetic order check. The main agent delegates to Lead, who asks
Reviewer to verify two subtotals. The test checks the nested conversation keys, model inheritance, handoff, tabs and final answer.
This deliberately prescribed scenario checks the interaction and does not measure autonomous delegation.
With `DEEPSEEK_API_KEY` and `CHROMIUM_BIN` already set, run this from the repository root.

```sh
AMAZME_LIVE_SUBAGENTS=1 PI_ROAM_BROWSER_TESTS=1 npm --prefix apps/roam test -- plugins/subagents/test/deepseek-live.test.ts
```

## More
The page-side extension points of this plugin and every other, with code: `pi:ui-extension-points`.

`pi:target-api` ("Subagents" in "9. Sessions and the agent thing"), `pi:sessions` ("Subagents on A"). Related plugins:
`pi.sessions` (the agent thing holding them), `pi.transcript` (their transcripts and composers), `pi.harness`.
