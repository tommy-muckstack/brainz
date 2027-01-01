# Work from the Brainz avatar

See [Quick Actions, Recent and Watch](QUICK_ACTIONS.md) for the macOS selection Service, opt-in work tabs, source review, privacy controls and notification-only Actions.

## Start locally

Open the avatar to capture a screenshot, record a meeting, or create a sticky.
On a fresh Mac, **Try a sample note** creates an editable local checklist with
fictional data. **Open a Brain** opens the folder picker. You can leave the
Brain and AI provider disconnected while using the local tools.

The command field stays at the top. Click the header of Work, Calendar,
Sticky Notes or Captures to expand or collapse that section. Brainz saves
each choice on this Mac. The clock opens local activity. Decisions appear
first. Only outstanding decisions count toward the avatar badge. Queued work
waits for capacity. A second face appears while an optional reviewer is
checking a passage or when a suggestion is available.

## Choose context

With **Brain notes** set to **Auto-read** in Crew settings, each direct task
and follow-up searches the current Brain and other Brains opened on this Mac
with the same provider and Auto-read permission. The active Brain gets a small
ranking boost. A worker can request a second local search using more specific
terms. Excluded folders are skipped. Say “use only the attachment” to limit
the answer. Use **+** to pin an excerpt from a recent meeting or note.
The pinned Markdown note is also offered if available. Select a source to
preview its text. Select it again to remove it. You can include up to three
excerpts of up to 2,000 bytes each. These are snapshots. Reopen the picker
and search again to use a later version. The active provider receives your
request, applicable instructions and selected text. The excerpts remain
with a specialist task for revisions or with that Quick chat for follow-ups.
Changing projects clears the source selection.

## Choose a specialist

Type in the avatar. Brainz chooses the lead automatically.
Brainz handles general work, Meetings prepares agendas and follow-ups,
Strategy weighs options and Coding reviews pasted code and proposes patches.
Coding has no shell or file access. Use **Crew settings → Agents and prompts** to override the lead.
The pencil edits that role’s instructions on this Mac for this Brain.
Choose **Default** and then **Save** to restore the built-in instructions.

Use **+** beside a specialist for a particular check. Strategy looks for
unsupported assumptions, Coding looks for technical risks and Meetings
checks commitments. The lead must identify a unique passage that benefits
from the check. Without one, Brainz skips the second run. When needed,
the same provider evaluates your request and that passage in a fresh
session with the reviewer’s instructions. A passage may quote source
material. The reviewer can return one proposed edit with a reason.
Use **Apply** to accept it or **Keep draft** to dismiss it. The original stays intact until you edit it.
A missing suggestion is not a guarantee that the work is correct.
If the lead needs a decision, answer it first. **Work** lists current
work and recently finished results. Scroll sideways through the cards.
Open a run to steer it, answer a question or review the result.

### Market intelligence

Open **Agents and prompts** with an empty composer and select **Onboarding
flows** or **PLS triggers**. Edit the example before sending. You can also
ask directly for onboarding inspiration, a UI pattern or product-led sales
signals. Look for **Market intelligence · Read only** below the composer.

Flow research compares setup steps, the moment a user first gets value,
and where each approach could fail. Sales research proposes account signals,
time windows, false positives and when to skip outreach. Both ask for
source links, a test and a guardrail. Proposed thresholds are hypotheses.

These requests use permitted Mobbin or public search tools when available.
The market tool list excludes private company sources and write tools.
The onboarding and sales examples also have dated public references. If
there was no live search, Brainz says so on the result. No messages are sent.

### What stays private

- Direct specialist tasks use the text you supply. They skip automatic
  Brain searches and connector discovery. The selected AI provider still
  processes your request. Use **Quick chat** for a conversation with
  optional sources, or the dotted **+** for work with Brain sources.
- Role instructions, tasks, logs and feedback live under the local app
  data directory, scoped to the paired Brain. A private plan cannot be
  submitted through a bridge. **My prompts** in the meeting menu
  opens your local templates for the current Brain.
- There is no person-to-person handoff. A shared repository is not a
  grant to another person to read your conversation. Any future sharing
  must identify the recipient and allowed action, preview the precise
  excerpt, check access at delivery and allow revocation. Keep versions,
  notes, prompts, credentials and prior turns out of that payload by default.

## Find a product opportunity

In a paired Brain, describe a goal, a symptom or a constraint in Ask Brainz.
Try “How might we get more shops to try two-way texting?”, “Activation has
stalled. Where should we focus?” or “Find a quick win for retention without
backend changes.” Look for **Opportunity · Read only** before sending.
For other wording, choose **Find a product opportunity** under **Agents and
prompts**. It keeps your text and lets you edit before sending.

Brainz asks Research to check permitted sources, compare alternatives, and
propose a measurable test. Look for customer evidence, a comparable flow,
implementation assumptions, a primary metric and a guardrail. Treat missing
data as a gap. The existing connector permissions and approval steps apply.
A request to work offline, attached notes, Quick chat or a private specialist
selection keeps automatic opportunity research off.

**Coding review** is on by default for recognized opportunities. Turn it
off before sending or say “skip the review.” It uses one additional run
when available. The reviewer gets the request, the latest direction, up to
9,000 characters of the proposal and the prototype. It cannot open tools or
inspect the codebase. Its critique appears separately in the result.

For UI proposals, open **Try prototype** in the result to step through
the proposed interaction. Use **Back**, **Restart** or **Back to brief**.
These screens simulate the flow locally. They cannot send messages, change
production data or run code.

## Ask a quick question {#quick-ask}

Use the Mac app built with `script/brainz-local`. **Continue with ChatGPT**
opens the system browser for [OpenAI's open-source sign-in flow](https://developers.openai.com/siwc/token-sharing-open-source/sign-in).
Approve Brainz and the optional plan permission if available. Reopen the
avatar and acknowledge the first-use message. Under **Settings → AI → Ask Brainz**, check the connected account,
manage usage in ChatGPT or sign out. Eligibility depends on the account, workspace policy and
granted scopes. The helper discovers an available model for that account
and uses the [streaming Responses API](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
with storage disabled.

Quick Ask stores one ChatGPT registration per local data directory in
macOS Keychain. On first use after an upgrade, the helper migrates the
legacy OAuth profile and verifies it before removing the file. Unlock
Keychain to retry if migration fails. **Sign out** attempts revocation and
clears local tokens. Codex and Claude manage their own CLI sessions.

On macOS, Brainz also migrates saved Notion backup and pasted MyMan tokens
on access. MyMan manages its own issued credentials. Reconnect any existing
MyMan connectors in each client to replace old launch settings that may
contain a token. New registrations keep secrets out of connector JSON and
TOML. The actions launcher passes the credential to the running companion.
After Node or the companion changes, reconnect to approve the new binaries.
Previous backups and copies of old settings may still contain credentials.

**Settings → AI → Ask Brainz** selects the avatar provider on this Mac.
Codex is the default and keeps the existing ChatGPT connection. Select
**Claude** to use the Claude.ai sign-in from Brainz Chat. Check connection
there after signing in. This affects new questions, manual tasks, meeting
prep and enabled follow-ups, including relevant excerpts. Open answer notes
and existing jobs stay with their original provider. Switch back to that
provider to resume or revise an older task. The choice does not change your
accounts or the separately paired bridge.

Claude uses the Brainz Claude CLI or a compatible installed CLI in a temporary
directory with built-in tools, native MCP and session persistence disabled.
The existing Codex app server still brokers explicitly configured MCP calls.
Crew inherits eligible Codex connections. Permission overrides, including
Auto-read, stay separate per Brain and provider.

Optional API keys for other Brainz features
remain in **Settings → AI → API Keys (Optional)**. The avatar does not
read these keys or fall back to separately billed API calls.

Select **Quick chat** in the role picker and press Enter in **Ask Brainz…** to open a floating answer note. Each new
question from the avatar opens its own session. For a follow-up, type
in the note. The last two completed exchanges provide context. Use
**Stop** to interrupt or **Retry** to try again. Select text or **Copy**
the full response. Scroll wide tables sideways.

In Quick chat, **Auto search** starts on and looks up matching notes on each turn.
Turn it off in **+** or select explicit excerpts instead.
**Sources** shows the exact excerpts included for that turn when there are
matches. With no paired Brain or no matches, only the question and recent
turns are used. Changing Brains blocks further requests from the old note.

For a question about a meeting with a named person, the local search gives
priority to their latest dated one-on-one recap. It recognizes paths like
`people/alex-lee/1-1s/2026-12-15-alex-lee.md`, prefers a recap over the
same day's transcript and honors an explicit matching YYYY-MM-DD date.
Give the full name for people with the same first name. Check **Sources**
to see what the provider received.

Click outside, click the avatar again or press Escape to close the flyout
and clear the unsent question. Answer notes keep streaming independently
and stay visible across app switches. Close an answer note with its ×, Escape or Command-W to
cancel that response and clear its local session. Brainz does not restore
these notes after quit. Questions stay out of Inbox, saved chat, diagnostics
and task queues. Provider retention policies still apply. Quick capture
elsewhere in Brainz works as before.

![A sample answer with formatted steps and a table](images/avatar-answer-note.png)

## Save an unsent Slack draft from Ask Brainz

Try “Draft a Slack message for #pilot using my meeting with Alex Lee.”
The completed answer opens for editing. A single #channel in your question
prefills the destination. For other Slack questions choose **Slack draft…**.
Use **Back** or Escape to return to the answer and its sources. Returning
to draft review keeps your edits until you ask another question or close
the note.

1. Review the text, especially any private details from the meeting.
2. Enter a channel name and choose **Find** or press Enter. You can also
   paste a Slack channel or DM link, or a Slack ID. Check the destination.
3. Choose **Save draft to …**. This submits the edited message and chosen
   destination to Slack as an unsent draft. On confirmation, Brainz opens
   the conversation in Slack. Only you can send it from Slack.

The answer provider and Slack connection are separate. Slack requires a
connected Slack app under the Brainz Codex sign-in, even for a Claude
answer. Find uses `slack_list_user_conversations` for channel names.
Only the explicit save action can call `slack_send_message_draft`.
The model receives no Slack tools. This flow cannot post or schedule.
It does not attach files or forward the source notes. For an existing
draft or uncertain result, check **Drafts & Sent** before trying again.
Without a connector, copy the message manually. Crew jobs still produce
local results only.

![Editable Slack draft review in Ask Brainz](images/avatar-slack-review.png)

## Local activity

Click the history icon next to the work list to review the latest 500 events for
this Brain. **Refresh** reads new events. **Clear…** asks for confirmation.
Each task has one row with its latest status. Select it to read the timeline,
including the provider and task ID. The face matches the worker recorded for
the task. Older events can also use a matching task ID in this Brain’s queue.
When no worker is known, Activity shows a neutral icon. Questions stay
separate, even if you ask the same thing twice.
Submitted questions and follow-ups remain here when an answer note closes.
The log includes task titles and state changes, approvals and MCP tool names.
Automatic work uses category labels in place of meeting details. The log
excludes answers, attached excerpts, tool arguments and responses. Questions
and task titles may contain sensitive information. The file is local plaintext
with user-only permissions under the app data directory at
`dot-work/activity/<key>/events.json`, outside the paired repo and bridge
queues. It can be included in ordinary Mac backups.

## Organize a Brain {#projects}

The avatar opens with all projects together. Use the gear beside the work list to
manage projects or focus on one temporarily. Closing the gear returns to all
work. New local tasks can use an explicit tag such as `#growth` or a label
such as `[Growth]` without picking a project. The example pins use IDs `growth`,
`global-agent` and `brainz`. Select a project and **Save current tab**
to pair it with an open Markdown note or canvas in this Brain. **Edit**
lets you pin the current file as another project, cycle tab colors, move
a pin first or unpin it. Unpinning leaves files in place.

Choose a project in the Work gear, then **Edit → Window layout…**.
Choose **Add windows from…**, check individual windows and save. Each
project has a separate layout per display setup on this Mac. Use **Update
layout**, **Restore layout** or **Forget layout** for the current setup.
Select **Always restore when this setup reconnects** only if you want
automatic placement. Otherwise a matching setup offers a restore.

**Resume workspace** opens the saved file and then restores its layout
if **Restore with Resume workspace** was checked. Missing or ambiguous
windows require a choice. **Undo** moves unchanged windows back and keeps
the note open. Project layouts live under `desktop-layouts/<key>.json`
in local app data. They store display identifiers, app identifiers and
relative bounds, without window titles or document paths. **Next** offers a linked
review, result or tagged meeting document separately. This prepares visible
context for a live session with you. Brainz does not launch or monitor
Skydive. A project filters the crew, decisions and results together.
A separate `#growth` token in a meeting title, notes or sticky marks a
match for Growth. Use the corresponding ID for other projects. Calendar and
Stickies keep showing everything.

Local meeting briefs use a single clear project match. Put a label such as
`[Growth]` in the title or a standalone `#growth` tag in the title or invite
notes. This check stays local. Auto-prep also checks the Brain notes it
already scans. A note with the exact meeting name as its filename stem or
top-level heading can supply a project tag or match a saved project target.
Conflicting evidence leaves the brief under **All** as **Meeting brief**.

Click the folder on a Ready brief to choose a project or **No project**.
When Calendar supplies a shared event ID, that choice overrides matches for
the series in this Brain. The local queue stores the project choice and a
hash of the calendar name and event ID in `meeting-projects.json`. The
choice survives brief expiry. A different event ID or calendar name starts
fresh. Ordinary tasks and older briefs without a series key can be filed
individually. Opening a result still uses the main card.

Settings live in `avatar-projects/<key>.json`. The key is the lowercase
hex SHA-256 digest of the canonical Brain directory path bytes. Pin IDs
remain stable across changes to order, target and color. Moving the Brain
to another directory selects a separate set of settings.

### Catch me up

Select a project in the gear menu and choose **Catch me up**, or type
“Catch me up on Growth” in Ask Brainz. With a project selected, “Catch me
up” works too. Resume workspace still opens the saved file.

The local worker checks the pinned Markdown file and project tags among
the latest 500 eligible notes. It uses up to eight matching notes, twelve
recent project results or requests, and three linked Slack threads. Review
the source list in Needs you when prompted. The worker reads the approved
threads through the final page and leaves out any it cannot finish. It
never scans a channel. The provider gets bounded excerpts, including the
end of long threads. Disabled and unavailable sources appear in the result.

Ready shows up to three changes with a source and a suggested action.
The first run establishes a baseline. Each successful catch-up stores source
fingerprints with its local result. Deleting that result falls back to the
last retained catch-up for this project. With no retained catch-up, the
next run starts fresh. Catch-ups run only when requested.

## Run background work {#codex}

With Codex selected, starting a task from **Crew** runs the [Codex CLI](https://developers.openai.com/codex/noninteractive)
through Brainz's existing Codex sign-in. Start a Codex chat in Brainz and sign
in with ChatGPT there if needed. The avatar checks that connection separately
from Quick Ask. Use a current Codex CLI that supports JSON output, structured
responses, ephemeral sessions and isolated permissions. The Mac build was
tested with Codex CLI 0.177.4.

Hover over a Crew face for a brief greeting. Each worker has a different
expression. Reduce Motion keeps the row still.

![Cat greets the pointer above a sample reminder](images/crew-hover.gif)

1. Choose the dotted **+** and type your instructions. Try “Draft a short release announcement. Ask me which date
   to use before you write it.”
2. To supply a project note, first save a Markdown tab to that project.
   **Attach saved note** shows the exact saved text before you send.
   **Remove note** clears it. This is optional, limited to 12 KB and
   available only for new local tasks. The attachment stays with the task
   for revisions. Project selection alone sends no files.
3. Start the task and close the avatar. Keep Brainz running. Each
   Brain can run five local jobs at once. Additional requests queue
   until a slot opens. Scroll the strip sideways to see more cards.
4. Answer a question in **Needs you** with **Answer**. While a task runs,
   steering interrupts its current attempt and reruns it under the same
   task ID with the new direction. **Stop** requests an interrupt and
   waits for the process to exit. A queued or waiting task stops locally.
5. Choose **Open** on a Ready card to edit the result. Opening clears the
   unread dot for that version. New agent work can bring it back.
   **Original** and **My edits** switch versions in ordinary task notes.
   **Copy** takes the visible version. Use the pencil beside **Open** on
   ordinary tasks to request a revision.
6. To remove a finished local run, choose the trash icon and **Delete run**.
   Confirming closes its open result window and removes the run and its
   edits. The source meeting, Brain notes and local history stay intact.

Manual edits stay with the local task. Opening a grouped meeting brief
saves it locally. A bridge result can open its external destination.
Edits to bridge text last only while its window is open.

![Editable worker note with its author and a sample agenda](images/avatar-result-note.png)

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

With the menu closed, the avatar shows the faces of local workers running
now. Click the faces to open **Crew**. Queued and stopping jobs stay in the
menu. The numbered badge counts decisions waiting for you.

A dot beside a result marks unread work from the last 24 hours.
Opening the result clears its indicator. Opening the menu keeps it unread.
The in-memory view of read state resets when you switch Brains
or restart the app. Dismissed and expired jobs are excluded.

The queue supports five concurrent jobs. A role can have more than one
job in progress. Open **Details** to inspect the active workers or steer a
task. The dotted **+** queues work when all five slots are busy.

With local Codex connected, **All** shows up to two suggestions within
Crew. Choose one to review the task, edit it or assign a colorful worker.
Start it when ready. Dismissing a suggestion leaves the original to-do
and source note unchanged. The disconnected and bridge routes keep their
existing shortcuts.

Choose **Draft Slack message** in the empty task field to start a private
draft. Tasks that mention Slack stay in draft mode through revisions.
They skip MCP, including follow-up research grants. Copy from the result
note to use the text yourself. Brainz does not send or schedule the draft.
The external bridge cannot accept these requests.

While jobs run, Cloud drifts and looks up, Cat winks, Ghost peeks from
side to side, Bunny hops twice and Gumdrop blushes and squints. Only one
visible task card shows movement at a time. These occasional expressions are decorative.
Read the status text for progress. **Reduce Motion** keeps the crew still.

![Five workers occupied and a dotted queue button](images/avatar-queue.png)

Each attempt runs in a fresh temporary directory. Brainz disables apps,
plugins, hooks, shell tools, computer control, web search and delegation.
By default, workers draft, compare, plan and answer from supplied text.
Manual tasks with no attachment and meeting follow-ups can propose calls
to the Brain’s eligible MCP connectors.

**Retry** on a failed manual text task reuses its instructions and searches
the paired Brain again. **Delete** asks for confirmation and removes that
failed record from the local queue. It does not remove a source note.
A worker that receives no turn acknowledgement within 45 seconds stops.
Manual text jobs can retry once within the daily limit. Connector actions
never replay automatically.

Ask Brainz and plain manual jobs match keywords against up to 600
Markdown notes, prioritizing filenames and then recent edits. At most
three excerpts with relative paths (5,000 bytes combined) go to the model.
Hidden folders, nested repositories, symlinks and excluded prefixes in
`brainz.toml` are skipped. Explicit attachments replace this lookup.
External bridges and subsequent manual tool calls receive no automatic excerpts.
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

Choose the gear beside the work list to open **Background work** for the current Brain's daily Codex runs and
reported input plus output tokens. The daily limit cycles through off,
5, 10, 25 and 50 starts. Each attempt reserves a start before launch,
including retries and tool continuations. A failed launch still counts.
A task blocked by the cap stays failed until deliberately retried. Counters
reset at local midnight. The private usage file stores counts, the cap and
time-limited meeting hashes. Unreported usage is absent from token totals.
This is a run cap. It does not measure charges or cover Quick Ask, other
Codex clients or the separate bridge.

## Meeting briefs and follow-ups {#background}

On macOS open the paired Brain, click the avatar and choose the gear beside the work list. Auto-prep starts on. Meeting follow-ups are opt-in. Keep Brainz
running with that Brain open and Codex signed in. The avatar menu can stay
closed. These options use your Codex account. They appear on the local
Codex route only. Look under **All** for work without a project assignment.

![Background controls in the Crew settings](images/avatar-work-settings.png)

**Auto-prep** is on until you switch it off, and needs Calendar access.
Brainz checks roughly every 20 seconds.
In the 30 minutes before a timed meeting it looks for relevant Markdown
notes using words in the title. It skips all-day, free, canceled and declined
events. Opening Brainz within the window can still start a brief. No match
means no automatic request. Use manual Prep if you want a title-only draft.

Briefs use editable Markdown prompts on this Mac. **My prompts**
in a brief opens your local folder in Finder. Interview and one-on-one
titles select their matching prompt; other meetings use the general meeting
prompt. See [customize agent prompts](CAPTURE.md#customize-agent-prompts) for
the question and follow-up prompt files too.

The search checks up to 600 recent notes, skips hidden folders, symlinks,
nested repositories and configured exclusion paths, and ranks filename
and content matches. Calendar supplies the title and start time. Up to
four matching Brain excerpts of 1,800 characters each and their relative
paths go to Codex. Invite notes, attendee lists, recordings and live MCP
sources are excluded. Open the brief to see decisions, gaps and next steps.
An untouched automatic preview expires at the meeting's end. Dismiss hides it for that occurrence while
Brainz stays open. A changed or canceled meeting clears the old brief on
the next successful refresh.

**Meeting follow-ups** checks recently added or changed Markdown notes
in this Brain. Use a meeting or Granola folder or filename, including
`meetings/`, `Granola/` or `1-on-1/`. Import Granola notes into the Brain
through your normal workflow. Brainz does not fetch them directly.

- After enabling follow-ups, a new “- [ ] @me draft a Slack message to Sam about the pilot” creates a draft in **Ready** once the worker finishes.
- A bullet like “- [ ] @me draft the pilot memo” starts a private draft.
  Explicit “Me” and the owner label from the first stop word in
  `brainz.toml` also work with a colon before the action.
- “- Could you draft the pilot memo?” appears in **Needs you** first.
  **Start draft** sends the request, source path and the first 3,500
  characters of the note to the selected provider. Automatic drafts use the same scope.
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

Unopened background previews are temporary. Follow-ups expire after 24 hours.
Quitting Brainz clears temporary work. Reopening during the prep window skips
an already started brief. A hash of the occurrence stays in the usage file
until expiry and cleanup. The local
`background.json` beside the task queue stores the switches, timestamps,
and hashes for deduplication and feedback. It contains no excerpts or
drafts. Local expiry makes no guarantee about provider retention.

## Review an MCP call {#mcp}

Choose an available worker and describe the task. Crew checks Brainz’s
Codex connections automatically. It includes enabled HTTPS servers and
local servers explicitly scoped to this
Brain by a workspace argument. Claude-only connections need
to be configured in Codex separately. The worker uses the existing
[Codex app server](https://developers.openai.com/codex/app-server/) for
tool discovery and invocation. It does not copy credentials.

A number on the avatar shows pending local decisions. Click the avatar
and review **Needs you**. Check the server, tool and arguments before
choosing **Allow once** or **Deny**. Each manual call, including a read, requires
a fresh approval. Allowing resumes the same task with the tool response.
Deny stops it. The connector still enforces its own account permissions.
If access fails, check the sign-in in Connectors. If a call was interrupted,
check the service before trying again. Stopping cannot undo an external action.

Raw tool responses and pending grants stay in memory. The task's saved
result may include information from the connector. After restarting Brainz,
start a new task to reconnect. Quick Ask, meeting briefs, attached notes,
screenshot tasks and Slack drafts skip general MCP discovery.

### Authorize follow-up research

Open **Crew settings → Connector access** only to change permissions.
Eligible servers start in **Review**. Every call pauses in **Needs you**.
**Off** excludes the server from new Crew jobs in this Brain. **Auto-read**
allows up to three short, recognized read-only calls on a meeting follow-up.
The server can receive search terms derived from meeting notes. Manual
jobs still ask before every call. Changes always need separate approval.

Existing Review and Auto-read grants keep their configuration checks.
Earlier versions represented Off by removing a grant. Those entries now
start in Review like other connections without a saved preference. New
Off overrides persist. A disconnected server with no tools is skipped.

Auto-read requires an allowlisted tool name, a read-only annotation and
no destructive hint. Examples include Jira issue lookup, Granola meetings,
Notion search and Canvas board listing. Other calls need **Allow once**.
Use Steer to request a change, then inspect the exact proposal. Approval
resumes that task. The grant stores a configuration fingerprint under the
workspace queue. Reauthorize after changing connector configuration.
Claude-only servers still need Codex setup.

![Reviewing a Canvas MCP request in the avatar](images/avatar-approval.png)

## Working with a meeting brief {#live-questions}

Start recording from a calendar event to associate the brief with that
occurrence. The calendar label opens the meeting day. A recording without
a unique calendar match has its own ad hoc brief. For a separate conversation,
select the dotted **+**, type a title and choose **New topic**.

Move the pointer to the left edge of the brief to show **Contents**.
Move away to hide it. The page and chat stay in place. The top-left
button keeps the outline open until you toggle it again. On small screens
the toolbar can switch between the page, outline and chat.

In chat, drag a selection to the top or bottom edge to keep scrolling.
Use **Copy** beside the author for the complete Markdown reply, including
folded text, tables and sources. Questions also have a copy button.

- **Find in Brain** searches the paired Brain by name or text. Click a
  result to attach the note to your next message. You can remove it
  before sending. Attach up to four files totaling 64 KB.
- You can also ask “Pull the interview template from my Brain” or
  “Read `Notes/Interview.md`”. This uses the Brain notes connector and
  its read approval settings. Search results can be excerpts.
- **Save to Brain** beneath a reply proposes an editable Markdown path.
  Asking chat to save a new note also brings up the file controls. Review
  the reply and choose **Create file**. If a file already exists, review
  it and choose **Append**, **Replace file** or **Rename**. Save unsaved
  editor changes first. The chat shows the verified local path. Click it
  to open the file. Your usual Brain sync settings still apply.

- **Ask Brainz** opens chat. Press Enter to ask or Shift-Enter for a new
  line. A solo question includes the selected section and recent items
  from this meeting, including notes. Start with “Draft a follow-up” for
  a private draft that can be marked **Done**. Use the reply controls to
  open, append or replace the current section.
- Select **+** in chat to request Strategy or Coding review. Meetings
  works from the selected section and request. The reviewer receives
  the request and one passage if a check is needed. The choice resets after submission.
- The history icon opens **Activity** and shows related worker progress and changes. Select a version
  to preview or restore it. Each section keeps the original and up to
  29 more past versions. Edits made in a typing session are grouped.

**Thumbs down** saves a local preference before deleting a run. A standalone
result closes. In a meeting it removes just the rated item and its versions.
Removing the last item also removes the empty brief. There is no undo for
deletion. Feedback stores an identifier, a category, a rating and a timestamp
without the conversation text. Up to 200 votes inform the worker and
suggestions for 30 days.

Use the toolbar to edit links, choose table dimensions or add a canvas.
Click a table cell to edit and press Tab to move between cells. Drag a box
or label on the canvas, double-click to rename it, or select **Connect** and
click another object to add or remove an arrow.

[In-call suggestions](CAPTURE.md#in-call-suggestions) use up to three recent
ratings per live request category within 30 days. A negative balance routes
similar work to review. A positive balance can allow an indirect request
to start a private draft. Ratings stay in the local settings for this Brain.
They grant no new tool permissions. New Markdown agent logs live in the
local task directory under **Agent log**, outside the paired Brain. Existing
files in a Brain are left alone.

## Meeting continuity

With **Meeting follow-ups** enabled, the avatar checks up to 60 recent
meeting notes from the past 45 days. Use a matching meeting title as the
first heading, a Decisions section and action bullets such as
`- [ ] @me draft a brief due: 2026-12-18`. Crew shows at most two personal
reminders for recognized actions due within two days or overdue by up to
two weeks. **Open note** opens the original file in this Brain. Dismiss
hides the reminder locally, without completing the task or editing the
source. Decisions stay in meeting prep.
For repeating titles the newest note wins. With Auto-prep enabled too,
the next brief includes the previous decisions and a reminder to check
open assignments. The combined source text is capped at 7,200 characters.

**Background work → Meeting notes** opens the latest local Brainz
meeting note or transcript. **Use text** appears on Brainz screenshots
with recognized text. Review or remove up to 3,500 characters in the task field before pressing
**Start**. Only the displayed text accompanies the task and enters its history.
Recordings have no such action.

## Calendar and screenshots {#calendar}

Calendar tiles share a height even when only one has a document link.
Swipe along a row to see more cards or vertically to move through the panel.
After a meeting, a free-time notice shows a clock and minutes remaining
until the next meeting. With no later meeting it shows the rest of the day
as free. Open To-Do shows the suggested task.

Calendar tiles open Calendar. A supported HTTPS Google Docs, Sheets,
Slides, Drive or Notion link adds a separate open button. A Meet URL alone
does not. With Codex connected, choose a worker or the queue button
and use the meeting shortcut before typing to start an unassigned brief.
The shortcut disappears for meetings that have active or ready prep. An explicitly paired bridge with Prep support shows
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

### Concept wireframes

Ask for a sketch in a task, for example “Show an upgrade prompt with a second way to talk to sales.” Product opportunities and market inspiration can include a wireframe automatically. Try “Compare a docked assistant with a floating panel” or “Show that idea as an inline prompt” in task chat. Each reply keeps its own image carousel in chat. Use the arrows to browse and **Insert into document** to add only the current image to your task.

Hover over a picture to **Expand** or **Copy PNG** at double resolution. Choose **Done** to return from the expanded view. **Try prototype** opens the separate interactive flow when available.

Brainz draws up to six concepts per reply using seven local layouts. Labels come from the response. The surrounding placeholders and chart shapes are illustrative. Only the layout and bounded text fields are saved with the task. Unsupported drawings leave the written answer available.

![A trial modal with the sales link annotated](images/concept-modal.png)
![The same assistant docked and floating](images/concept-assistants.png)

### Suggested tasks and calendar moves

Suggested tasks show a short heading derived from the original to-do. The
full request stays in the task. The working animation shows a connector
icon during supported tool stages. Reduce Motion keeps it still.

In the paired Brain, select a suggestion like “Move our Studio meeting
to Friday at 11 AM” or enter that request in the avatar. Review the
request and send it. Brainz uses Actions for direct scheduling requests
and leaves drafts private. A calendar search identifies an editable timed
occurrence. Review the current time, proposed time and guest notification
before approving the move. A conflicting event blocks the move. Resolve
overlaps manually before trying again.

Mac Calendar requires Calendar access and an editable, organized event.
It saves only this occurrence and verifies the local copy. Account sync and
guest delivery depend on the server. Google Calendar uses the connected
Workspace CLI, checks the primary calendar and organizer, changes the
start and end of the existing invite, requests guest updates and reads it
back. A missing connection, ambiguity or failed verification requires
attention. Check the calendar before retrying an uncertain operation.
