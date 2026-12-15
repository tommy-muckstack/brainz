# Work from the Brainz avatar

![The Mac avatar with live Codex tasks, a decision, Calendar and Stickies](images/avatar-workbench.png)

## Ask a quick question {#quick-ask}

Use the Mac app built with `script/brainz-local`. **Continue with ChatGPT**
opens the system browser for [OpenAI's open-source sign-in flow](https://developers.openai.com/siwc/token-sharing-open-source/sign-in).
Approve Brainz and the optional plan permission if available. Reopen the
avatar and acknowledge the first-use message. Under **Settings → AI → Ask Brainz**, check the connected account,
manage usage in ChatGPT or sign out. Eligibility depends on the account, workspace policy and
granted scopes. The helper discovers an available model for that account
and uses the [streaming Responses API](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
with storage disabled.

This build supports one ChatGPT registration per local data directory.
It saves the host ID, client ID, validated identity and OAuth tokens in
`quick-ask/oauth.json` under the app data directory. Keep that directory
private and out of backups shared with others. The helper uses a
user-only file and directory (0600 and 0700). **Sign out** attempts
revocation and clears local tokens. Sign in again to renew access.

Ask Brainz uses ChatGPT only. Optional API keys for other Brainz features
remain in **Settings → AI → API Keys (Optional)**. The avatar does not
read these keys or fall back to separately billed API calls.

Enter submits **Ask Brainz…**. Ask a follow-up, use **Stop** to interrupt
or **Retry** to try again. The last two completed exchanges provide
context. Select text or **Copy** the full response to keep it. Closing the
panel or pressing Escape clears the local draft, exchanges and answer.
Switching windows keeps the session open. Use the close button, Escape
or the avatar to end it.

With **Use Brain notes** on (the default), Brainz searches the paired
Brain locally as you type. Expand **Brain sources** to preview the excerpts.
Enter waits for a pending search and sends the question and matching text
to ChatGPT. Turning the switch off clears prior turns and keeps the draft.
Questions stay out of Inbox, saved chat, diagnostics and the task queues.
Provider retention policies still apply. Quick capture elsewhere in
Brainz works as before.

## Organize a Brain {#projects}

**All** includes unassigned work. The example pins use IDs `growth`,
`global-agent` and `brainz`. Select a project and **Save current tab**
to pair it with an open Markdown note or canvas in this Brain. **Edit**
lets you pin the current file as another project, cycle tab colors, move
a pin first or unpin it. Unpinning leaves files in place.

**Resume workspace** opens only the saved file. **Next** offers a linked
review, result or tagged meeting document separately. This prepares visible
context for a live session with you. Brainz does not launch or monitor
Skydive. A project filters the crew, decisions and results together.
A separate `#growth` token in a meeting title, notes or sticky marks a
match for Growth. Use the corresponding ID for other projects. Calendar and
Stickies keep showing everything.

Settings live in `avatar-projects/<key>.json`. The key is the lowercase
hex SHA-256 digest of the canonical Brain directory path bytes. Pin IDs
remain stable across changes to order, target and color. Moving the Brain
to another directory selects a separate set of settings.

## Run background work with Codex {#codex}

**New task** runs the [Codex CLI](https://developers.openai.com/codex/noninteractive)
through Brainz's existing Codex sign-in. Start a Codex chat in Brainz and sign
in with ChatGPT there if needed. The avatar checks that connection separately
from Quick Ask. Use a current Codex CLI that supports JSON output, structured
responses, ephemeral sessions and isolated permissions. The Mac build was
tested with Codex CLI 0.177.4.

1. Pick a project or leave **All** selected for an unassigned task. Choose
   **New task**. Try “Draft a short release announcement. Ask me which date
   to use before you write it.”
2. To supply a project note, first save a Markdown tab to that project.
   **Attach saved note** shows the exact saved text before you send.
   **Remove note** clears it. This is optional, limited to 12 KB and
   available only for new Codex tasks. The attachment stays with the task
   for revisions. Project selection alone sends no files.
3. Send the instruction and close the avatar. Keep Brainz running. Each
   Brain can run five local Codex jobs at once. Additional requests queue
   until a slot opens. Scroll the strip sideways to see more cards.
4. Answer a question in **Needs you** with **Steer**. While a task runs,
   steering interrupts its current attempt and reruns it under the same
   task ID with the new direction. **Stop** requests an interrupt and
   waits for the process to exit. A queued or waiting task stops locally.
5. Expand **Ready**, then **Open** a result, **Copy result** or **Revise**.
   **Show all results** reveals older outputs. Codex tasks consume account
   usage. The avatar does not simulate progress.

The number on the floating avatar opens **Needs you**. It shows one
decision at a time above Crew, even with the task strip collapsed. Use
**Previous decision** and **Next decision** to cycle through all waiting
items for the selected project. New activity keeps your current decision
in view. Browsing the queue never approves a request or sends a reply.

Clicking the badge with the menu already open returns to **All** unless
you have the task composer open. In that case the current project and
draft stay in place. Review each request before using **Allow once**,
**Deny**, **Start draft** or **Dismiss**. For an external review, use
**Open** to visit the linked service.

The **Crew** row shows five faces at rest. A brighter face links to a
running task in the selected project, including a task waiting for stop
confirmation. Choose it to expand the strip and bring its card into view.
A dim face has no live task in this view. Project dots and status labels
keep their usual meaning.

Brainz remembers faces in memory while you switch projects or reopen the
flyout. A paused job can give up its face to another worker. Reopening
Brainz or switching to another Brain starts a fresh set.

While jobs run, Cloud drifts and looks up, Cat winks, Ghost peeks from
side to side, Bunny hops twice and Gumdrop blushes and squints. Only one
visible task card shows movement at a time. These occasional expressions are decorative.
Read the status text for progress. **Reduce Motion** keeps the crew still.

![Two active jobs and three idle faces in the Mac flyout with sample tasks](images/avatar-crew.png)

Each attempt runs in a fresh temporary directory. Brainz disables apps,
plugins, hooks, shell tools, computer control, web search and delegation.
By default, workers draft, compare, plan and answer from supplied text.
You can explicitly select MCP connectors for a manual task. A Codex task
is separate from your personal Dot.

**Retry** on a failed manual text task reuses its instructions and searches
the paired Brain again. **Delete** asks for confirmation and removes that
failed record from the local queue. It does not remove a source note.
A worker that receives no turn acknowledgement within 45 seconds stops.
Manual text jobs can retry once within the daily limit. Connector actions
never replay automatically.

Ask Brainz and plain manual Codex jobs match keywords against up to 600
Markdown notes, prioritizing filenames and then recent edits. At most
three excerpts with relative paths (5,000 bytes combined) go to the model.
Hidden folders, nested repositories, symlinks and excluded prefixes in
`brainz.toml` are skipped. Explicit attachments replace this lookup.
Manual MCP tasks and external bridges receive no automatic excerpts.
Retrieved text stays out of the task file, though saved results can quote it.

Brainz keeps the last 32 task records per workspace in
`dot-work/codex/<key>/tasks.json` under its local app data directory.
These include instructions, explicitly attached text, decisions and results.
Keep this directory private. The default location on macOS is
`~/Library/Application Support/Brainz`. With no paired Brain, tasks use
a separate unassigned queue. After restart, the paired workspace can resume an interrupted
local text task once if it is less than a day old and Codex is signed in.
A timed-out local text task gets one recovery attempt. Stop requests stay
stopped. Connector tasks require a new task after interruption so a write
cannot replay. Active duplicates in the same project are rejected. Quick Ask never enters this file.

## Queue and usage

Queued briefs get the next available slot in meeting order. A queued brief
that misses the start time is skipped. Work already running keeps its slot.

Open **Background work** for the current Brain's daily Codex runs and
reported input plus output tokens. The daily limit cycles through off,
5, 10, 25 and 50 starts. Each attempt reserves a start before launch,
including retries and tool continuations. A failed launch still counts.
A task blocked by the cap stays failed until deliberately retried. Counters
reset at local midnight. The private usage file stores counts, the cap and
time-limited meeting hashes. Unreported usage is absent from token totals.
This is a run cap. It does not measure charges or cover Quick Ask, other
Codex clients or the separate bridge.

## Meeting briefs and follow-ups {#background}

On macOS open the paired Brain, click the avatar and expand **Background
work**. Turn on either option. Both start off for each Brain. Keep Brainz
running with that Brain open and Codex signed in. The avatar menu can stay
closed. These options use your Codex account. They appear on the local
Codex route only. Look under **All** for work without a project assignment.

![Background switches and failed task controls with sample data](images/avatar-background.png)

**Auto-prep** needs Calendar access. Brainz checks roughly every 20 seconds.
In the ten minutes before a timed meeting it looks for relevant Markdown
notes using words in the title. It skips all-day, free, canceled and declined
events. Opening Brainz within the window can still start a brief. No match
means no automatic request. Use manual Prep if you want a title-only draft.

The search checks up to 600 recent notes, skips hidden folders, symlinks,
nested repositories and configured exclusion paths, and ranks filename
and content matches. Calendar supplies the title and start time. Up to
four matching Brain excerpts of 1,800 characters each and their relative
paths go to Codex. Invite notes, attendee lists, recordings and live MCP
sources are excluded. Open the brief to see decisions, gaps and next steps.
It expires at the meeting's end. Dismiss hides it for that occurrence while
Brainz stays open. A changed or canceled meeting clears the old brief on
the next successful refresh.

**Meeting follow-ups** checks recently added or changed Markdown notes
in this Brain. Use a meeting or Granola folder or filename, including
`meetings/`, `Granola/` or `1-on-1/`. Import Granola notes into the Brain
through your normal workflow. Brainz does not fetch them directly.

- A bullet like “- [ ] @me draft the pilot memo” starts a private draft.
  Explicit “Me” and the owner label from the first stop word in
  `brainz.toml` also work with a colon before the action.
- “- Could you draft the pilot memo?” appears in **Needs you** first.
  **Start draft** sends the request, source path and the first 3,500
  characters of the note to Codex. Automatic drafts use the same scope.
  **Dismiss** skips it. Steer or revise a draft to adjust it.
- The rule looks for specific verbs, skips completed checkboxes and shows
  by default at most two new requests or drafts per rolling 24 hours. One follow-up
  can be active at once. After a dismissal, the same pattern needs a click. A second dismissal quiets that category for 30
  days. Starting a suggested draft reverses one penalty. Feedback expires
  after 30 days. A suggestion can never earn permission for an external action.

**Background work** lets you cycle the rolling limit from zero to five
and set a local overnight quiet window. Quiet hours hold new meeting
follow-ups. They leave manual tasks, pending decisions and time-sensitive
meeting briefs available. Notes more than a day old are skipped.

Choose **Always draft**, **Ask first** or **Never suggest** under a
suggestion or opened draft to control similar future requests. Patterns
use the source folder and verb, explicit #project and @person tags and
common deliverables such as memos, briefs and agendas. Feedback ranks
related requests. Positive feedback alone cannot turn a question into an
automatic draft. Repeated wording in a different note can surface again.
**Reset learning** clears rules and scores for this Brain, keeping the
daily cap, hours and duplicate protection.

Automatic work is held in memory only. Follow-ups expire after 24 hours.
Quitting Brainz clears both kinds of work. Reopening during the prep window skips an already started brief. A hash of the occurrence stays in the usage file until expiry and cleanup. Copy deliberately to keep the text. The local
`background.json` beside the task queue stores the switches, timestamps,
and hashes for deduplication and feedback. It contains no excerpts or
drafts. Local expiry makes no guarantee about provider retention.

![An automatic meeting brief and a pending follow-up](images/avatar-brief.png)

## Review an MCP call {#mcp}

Choose **New task** and select a Codex connector for that task. Brainz
lists enabled HTTPS servers and local servers explicitly scoped to this
Brain by a workspace argument or MyMan root. Claude-only connections need
to be configured in Codex separately. The worker uses the existing
[Codex app server](https://developers.openai.com/codex/app-server/) for
tool discovery and invocation. It does not copy credentials.

A number on the avatar shows pending local decisions. Click the avatar
and review **Needs you**. Check the server, tool and arguments before
choosing **Allow once** or **Deny**. Each call, including a read, requires
a fresh approval. Allowing resumes the same task with the tool response.
Deny stops it. The connector still enforces its own account permissions.
If access fails, check the sign-in in Connectors. If a call was interrupted,
check the service before trying again. Stopping cannot undo an external action.

Raw tool responses and pending grants stay in memory. The task's saved
result may include information from the connector. After restarting Brainz,
start a new task to select connectors again. Quick Ask and meeting briefs have no MCP access.

### Authorize follow-up research

In **Background work**, enable meeting follow-ups. Each eligible Codex
connector starts **Off** for this Brain. Click its name to cycle through
**Review** (every call pauses), **Auto-read** (up to three short recognized
read-only calls without a prompt), then **Off**. An enabled server can
receive query arguments derived from meeting notes. Review the server
and its existing account scope before enabling it.

Auto-read requires an allowlisted tool name, a read-only annotation and
no destructive hint. Examples include Jira issue lookup, Granola meetings,
Notion search and Canvas board listing. Other calls need **Allow once**.
Use Steer to request a change, then inspect the exact proposal. Approval
resumes that task. The grant stores a configuration fingerprint under the
workspace queue. Reauthorize after changing connector configuration.
Claude-only servers still need Codex setup.

![Reviewing a Canvas MCP request in the avatar](images/avatar-approval.png)

## Meeting continuity and MyMan

With **Meeting follow-ups** enabled, the avatar checks up to 60 recent
meeting notes from the past 45 days. Use a matching meeting title as the
first heading, a Decisions section and action bullets such as
`- [ ] @me draft a brief due: 2026-12-18`. The avatar shows up to three
local highlights, including deadlines within two days and overdue items
from the last two weeks. Check off completed work in the source note.
For repeating titles the newest note wins. With Auto-prep enabled too,
the next brief includes the previous decisions and a reminder to check
open assignments. The combined source text is capped at 7,200 characters.

**Background work → MyMan notes** opens the newest
exported meeting Markdown file locally. It never starts recording or
uploads the transcript. Bring selected notes into the paired Brain for
automatic follow-up. **Use text** appears on screenshots with recognized text in MyMan’s local
export. Review or remove up to 3,500 characters in New task before pressing
Send. Only the displayed text accompanies the task and enters its history.
Recordings have no such action.

## Calendar and screenshots {#calendar}

Calendar tiles share a height even when only one has a document link.
Swipe along a row to see more cards or vertically to move through the panel.
After a meeting, a free-time notice shows a clock and minutes remaining
until the next meeting. With no later meeting it shows the rest of the day
as free. Open To-Do shows the suggested task.

Calendar tiles open Calendar. A supported HTTPS Google Docs, Sheets,
Slides, Drive or Notion link adds a separate open button. A Meet URL alone
does not. **Prep with Codex** creates an unassigned agenda task for an
eligible meeting. An explicitly paired bridge with Prep support shows
**Prep with Dot** instead. Both receive the title and start time,
without invite notes or attendees. The local Codex route also looks up
matching Brain notes. When disconnected **Prep** keeps the
existing Brainz flow.

On a disposable screenshot, choose Trash and then Cancel. Confirm the
file still exists. Repeat and confirm Trash. Check the image in macOS
Trash and verify the export note, thumbnail and recordings are intact.

## Local bridge contract {#bridge}

There is no personal Dot transport in this build. A trusted local connector
can override Codex for an explicitly paired Brain by provisioning
`dot-work/workspaces/<key>/inbox.json` before opening
the avatar. This selects bridge mode and its own sibling `outbox/`.
A directory key selects a route and grants no authority.

- Atomically replace a snapshot of at most 128 KiB with `version` 1,
  `mode` set to `bridge`, RFC 3339 `heartbeat_at`, optional
  `supports_prep` and `items`. A missing or stale heartbeat disables
  submission. Refresh at least every 30 seconds.
- Each item carries a stable UUID `id`, `title`, `status`, `milestone`
  and RFC 3339 `updated_at`. Status is `queued`, `working`, `needs_you`,
  `ready`, `stopped` or `failed`. Optional fields include `worker`,
  `project_id`, a ChatGPT conversation `url` and an HTTPS `review_url`.
  Supply a concrete `decision`, `reason` and real review link for a
  decision. The avatar cannot approve on behalf of a user. The UI keeps
  up to 16 items, active first, and shows up to five decisions and three
  recent results.
- Requests are immutable `<uuid>.json` files with `version` 1, `id`,
  `created_at` and `action`. A `start` has an `instruction` and optional
  `project_id`. A `steer` has an `instruction` and `task_id`. A `stop`
  has a `task_id`. Deduplicate by request ID and confirm cooperative
  cancellation through the snapshot. Keep the connector separate from the Codex store.
- The connector must authenticate the user, verify the workspace binding
  and enforce separate, revocable grants for each Brain, repository,
  Jira site and project. Require explicit write authority for code or
  ticket changes. Quick Ask never sends a live Dot request. The local Codex route does
  not grant itself repository write access or Jira permissions.

## Offline OAuth checks {#checks}

Run on macOS with the command line tools installed.

```sh
mkdir -p target
swiftc -parse-as-library -D OAUTH_TEST script/brainz-chatgpt.swift \
  script/test-brainz-chatgpt.swift -o target/test-brainz-chatgpt
target/test-brainz-chatgpt
python3 -m unittest discover -s script -p 'test_brainz_*.py'
```
