# Work from the Brainz avatar

![The Mac avatar with synthetic tasks, a decision, Calendar and Stickies](images/avatar-workbench.png)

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

## Try the synthetic crew {#demo}

Use an isolated app data directory for the demo. From the checkout, after
building the Mac app, start the sample worker and open the app.

```sh
data="$(mktemp -d)"
python3 script/brainz-dot-demo.py --root "$data/dot-work" &
worker=$!
"$HOME/Applications/Brainz.app/Contents/MacOS/brainz" --user-data-dir "$data"
```

The default data location without an override is
`~/Library/Application Support/Brainz`. The worker refuses to replace a
non-demo inbox. It handles synthetic examples only. Keep its inputs
fictional. It never needs an OpenAI login, reads notes or contacts Dot.

1. Open the avatar. A fresh demo has three working tasks, one decision and
   one ready result. Scroll sideways for more cards. Workstream labels
   identify the sample job. Only new milestone text animates.
2. In Growth, expand **Ready** and open the sample result. Start a **New
   task**. Switch to Global Agent and **Steer** the onboarding brief.
   Start and steer requests produce a sample result after 30 idle seconds.
3. **Stop** a different task. Wait for **Stop requested** to change to
   **Stopped**. End the demo worker with `kill "$worker"` in the same
   shell. After 45 seconds the last snapshot becomes offline and sending
   is disabled. Restart the worker with the same directory to resume.

## Calendar and screenshots {#calendar}

Calendar tiles open Calendar. A supported HTTPS Google Docs, Sheets,
Slides, Drive or Notion link adds a separate open button. A Meet URL alone
does not. **Prep with Dot** appears for eligible upcoming meetings when
the route supports it. Demo Prep uses a fixed fictional request. A paired
bridge gets the meeting title and start time only, without invite notes or
attendees. Otherwise **Prep** keeps the existing Brainz flow.

On a disposable screenshot, choose Trash and then Cancel. Confirm the
file still exists. Repeat and confirm Trash. Check the image in macOS
Trash and verify the export note, thumbnail and recordings are intact.

## Local bridge contract {#bridge}

There is no live connector in this build. The shared
`dot-work/inbox.json` accepts only demo snapshots and uses
`dot-work/demo-outbox/`. A trusted local connector must explicitly provision
`dot-work/workspaces/<key>/inbox.json` for the paired Brain before opening
the avatar. This selects bridge mode and its own sibling `outbox/`.
A directory key selects a route and grants no authority.

- Atomically replace a snapshot of at most 128 KiB with `version` 1,
  `mode` (`demo` or `bridge`), RFC 3339 `heartbeat_at`, optional
  `supports_prep` and `items`. A missing or stale heartbeat disables
  submission. Refresh at least every 30 seconds.
- Each item carries a stable UUID `id`, `title`, `status`, `milestone`
  and RFC 3339 `updated_at`. Status is `queued`, `working`, `needs_you`,
  `ready`, `stopped` or `failed`. Optional fields include `worker`,
  `project_id`, a ChatGPT conversation `url` and an HTTPS `review_url`.
  Supply a concrete `decision`, `reason` and real review link for a
  decision. The avatar cannot approve on behalf of a user. The UI keeps
  up to 16 items, active first, and shows up to three decisions and three
  recent results.
- Requests are immutable `<uuid>.json` files with `version` 1, `id`,
  `created_at` and `action`. A `start` has an `instruction` and optional
  `project_id`. A `steer` has an `instruction` and `task_id`. A `stop`
  has a `task_id`. Deduplicate by request ID and confirm cooperative
  cancellation through the snapshot. Never consume the demo queue.
- The connector must authenticate the user, verify the workspace binding
  and enforce separate, revocable grants for each Brain, repository,
  Jira site and project. Require explicit write authority for code or
  ticket changes. No Brain access, coding, ticket creation or live Dot
  requests are provided by Quick Ask or the demo.

## Offline OAuth checks {#checks}

Run on macOS with the command line tools installed.

```sh
mkdir -p target
swiftc -parse-as-library -D OAUTH_TEST script/brainz-chatgpt.swift \
  script/test-brainz-chatgpt.swift -o target/test-brainz-chatgpt
target/test-brainz-chatgpt
python3 -m unittest discover -s script -p 'test_brainz_*.py'
```
