# Work from the Brainz avatar

![The Mac avatar with live Codex tasks, a decision, Calendar and Stickies](images/avatar-workbench.png)

## Ask a quick question {#quick-ask}

Use the Mac app built with `script/brainz-local`. **Continue with ChatGPT**
opens the system browser for [OpenAI's open-source sign-in flow](https://developers.openai.com/siwc/token-sharing-open-source/sign-in).
Approve Brainz and the optional plan permission if available. Reopen the
avatar and acknowledge the first-use message. **Manage usage** opens
ChatGPT settings. Eligibility depends on the account, workspace policy and
granted scopes. The helper discovers an available model for that account
and uses the [streaming Responses API](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
with storage disabled.

This build supports one ChatGPT registration per local data directory.
It saves the host ID, client ID, validated identity and OAuth tokens in
`quick-ask/oauth.json` under the app data directory. Keep that directory
private and out of backups shared with others. The helper uses a
user-only file and directory (0600 and 0700). **Sign out** attempts
revocation and clears local tokens. Sign in again to renew access.

**API settings** opens the existing AI settings. With a configured OpenAI
key, **Use API key** explicitly selects separately billed API access for
this session. Brainz never switches providers automatically.

Enter submits **Ask ChatGPT…**. Ask a follow-up, use **Stop** to interrupt
or **Retry** to try again. The last two completed exchanges provide
context. Select text or **Copy** the full response to keep it. Closing the
panel or pressing Escape clears the local draft, exchanges and answer.
Questions have no automatic note, calendar, task or repository context.
They stay out of Inbox, saved chat, diagnostics and the task queues.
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

Each attempt runs in a fresh temporary directory. Brainz disables apps,
plugins, hooks, shell tools, computer control, web search and delegation.
The worker can draft, compare, plan and answer from supplied text. It cannot
change a repository, create tickets or read other notes. A Codex task is
separate from your personal Dot.

Brainz keeps the last 32 task records per workspace in
`dot-work/codex/<key>/tasks.json` under its local app data directory.
These include instructions, explicitly attached text, decisions and results.
Keep this directory private. The default location on macOS is
`~/Library/Application Support/Brainz`. With no paired Brain, tasks use
a separate unassigned queue. Interrupted work is marked failed on restart
and requires an explicit retry. Quick Ask never enters this file.

## Calendar and screenshots {#calendar}

Calendar tiles open Calendar. A supported HTTPS Google Docs, Sheets,
Slides, Drive or Notion link adds a separate open button. A Meet URL alone
does not. **Prep with Codex** creates an unassigned agenda task for an
eligible meeting. An explicitly paired bridge with Prep support shows
**Prep with Dot** instead. Both receive only the title and start time,
without invite notes or attendees. When disconnected **Prep** keeps the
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
  ticket changes. No Brain access, coding, ticket creation or live Dot
  requests are provided by the Codex task runner or Quick Ask.

## Offline OAuth checks {#checks}

Run on macOS with the command line tools installed.

```sh
mkdir -p target
swiftc -parse-as-library -D OAUTH_TEST script/brainz-chatgpt.swift \
  script/test-brainz-chatgpt.swift -o target/test-brainz-chatgpt
target/test-brainz-chatgpt
python3 -m unittest discover -s script -p 'test_brainz_*.py'
```
