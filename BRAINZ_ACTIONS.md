# Research and Actions in the avatar

Pair a Brain and sign in to your chosen AI provider. Open the avatar, then open the mode picker below the input. The input stays at the top as you scroll. You can still create a sticky from the plus tile in Sticky Notes.

## Images in Quick chat

Paste a screenshot with **⌘V**, drag files onto the avatar input or use the image button. An attachment routes the message to Quick chat. Remove an image with the × on its thumbnail. Send a question or just the images. You can add more in the follow-up field.

Attach up to four PNG, JPEG, WebP, GIF or TIFF files per message, each up to 20 MB and 32 megapixels. Brainz sends a resized still image to your chosen provider when you submit. The chat retains the last two completed turns for follow-ups. Image data stays out of the Brain and local Activity log. The question text still appears in Activity.

## Research

Use Research when a decision depends on evidence. This mode only offers recognized read operations. Which sources are available depends on your connections and their tool descriptions.

> Should we invest in activation or retention next quarter? Compare recent customer conversations, usage and open Jira issues for the same segment. Count distinct customers, link the evidence, surface contradictions and tell me what would change the recommendation.

> Give me three different ways to solve the biggest problem, including one we can try this week without engineering. For each one, name the riskiest assumption and the cheapest way to test it.

Check citations and sampling gaps before treating a conclusion as a roadmap decision. A missing source or a failed query leaves a gap in the evidence.

## Actions

Use Actions for requests that may change something or need to resume later.

> Find a free 30-minute slot for me and alex@example.com on Tuesday between 1 and 4 PM Eastern. Propose a follow-up invite with a short agenda.

> Check whether PR 42 in owner/repo has merged. If it is open, check every hour for two days. When it merges, draft a release note for me.

Open **Needs you** to see the next request. Check the destination, account, content and time. Choose **Approve** to allow one request, **Deny** to stop it, or **Open** to review the complete agent artifact. In the artifact, use the input to request a revision to a tool call. The pending request is read-only. Closing the window leaves it undecided. A proposed private draft only needs a yes or no. Each external change needs its own approval. Calendar invites recheck the organizer and guests immediately before sending. If availability is unknown or busy, no invitation is sent.

A watch needs a successful read and separate approval to repeat that read. Checks can run every 15 minutes to 24 hours for up to 30 days. Waiting tasks free their worker slot. Stop a task to cancel future checks. Keep Brainz running with the same Brain paired and provider signed in. Overdue checks resume when available. If a write was interrupted, verify the destination before trying again.

## Connect sources

In the avatar gear, choose **Off**, **Review** (default) or **Auto-read** for each available source. Auto-read permits a limited set of small reads without a prompt. **Research before meetings** is opt-in and uses eligible Auto-read MCP sources. Tool results can go to the selected AI provider. Queries go to the relevant service. Keep confidential sources off unless that use is appropriate. Task state, including watch arguments, is stored locally.

- **Jira, Mixpanel, Notion and Slack** use compatible signed-in Codex MCP connections. The MCP bridge requires Codex even when Claude handles reasoning. Slack posting requires a compatible send tool and an approved Actions request. A regular Slack draft stays a draft.
- **GitHub** uses an authenticated GitHub CLI (`gh auth status`). Built-in branch creation and file writes target `brainz/` branches. Verify the workflow and branch before allowing a workflow run.
- **Google Calendar, Gmail, Drive and Docs** use the Google Workspace CLI. Install it with the helper below and follow its sign-in instructions. Gmail reads return message metadata and snippets.
- **Browser tests** use Node.js, installed Chrome and Playwright in a temporary profile. Use a test site and review all steps. Clicks may change data. Redirects and cross-origin requests are blocked, so some sites will fail.

From the repository root, run `script/brainz-actions-setup check` to inspect installed tools. Run `script/brainz-actions-setup google`, `browser` or `both` to install the optional packages under `~/.config/brainz/actions` using npm. Sign in separately. The helper does not connect accounts. Reopen the gear after setup.

## Continue a task

Open a local result from Work. Wide windows show the document and conversation side by side. In a narrow window use **Ask Brainz** or the sparkle icon to switch views. Enter sends a message and Shift-Enter adds a line. Send another message while a task reply is running to steer it. If the agent needs clarification, answer in the same input. Tool approvals still go through **Needs you**.

The conversation uses the original request, current section and recent replies, within context limits. A task keeps its specialist. Research stays read-only. Actions can propose changes for approval. Choosing a separate reviewer runs a text-only check. Chat alone does not give an agent access to private links or signed-in browser sessions.

Open a reply in the document or use its plus or pencil icon to append or replace text. Use **Activity and versions** to restore an earlier version. The original task and its replies stay together.

## Track a decision

1. Open a task or meeting section. Choose **… → Track decision** to create an editable snapshot linked to that section. Keep the recommendation you chose, the evidence, what you deferred and the metric that could change your mind.
2. The initial review date is 30 days away. Use **7d**, **30d** or **90d** to reschedule. The avatar’s **Decisions** list shows what is due and opens the record directly. This does not create a calendar event.
3. In chat, use **+** to draft a question about evidence, ideas, a roadmap, an experiment or the outcome. Edit the prompt before sending. When results arrive, record what happened and choose **Mark reviewed**. You can reopen it later.

**Decision history** is a separate source in Crew settings. Research and Actions can request relevant excerpts from explicitly tracked decisions within the same Brain and project. Unassigned tasks search only unassigned decisions. Each lookup asks by default. Ordinary chat and notes are excluded from the decision search. Decisions live in the local document and are removed with it.

## Product discovery

Open **Work → Crew settings → Product discovery** with a paired Brain. Edit the focus, goals and constraints. Each project and provider gets its own working document. You can also start from unassigned work. Opening the document starts no research.

1. Enable Auto-read only for sources you want checked. For Mixpanel or Looker, first run the desired report in Research in the same project. Use relative reporting windows where supported. A fixed date range stays fixed.
2. Choose sources in the discovery document. Review the exact calls. Recent Brain notes is optional and includes up to 16 distinct excerpts from Markdown files modified in the last 30 days across projects in the paired Brain. Excluded paths, hidden directories, nested repositories and symlinks are skipped. Modification time is a freshness hint.
3. Choose **Start discovery**. Brainz checks for recurring friction, adoption changes and conflicts with stated priorities. Ask for a specific cohort and time window in the focus. The focus guides interpretation, while the selected queries control what Brainz can read.

Use **Brainz → Connectors** for Mixpanel and Mobbin. The agent bridge uses Codex MCP connections including when Claude reasons about the results. For Looker, configure your organization's read-only Looker MCP server in Codex with a name containing `looker`. Watches support `run_look`, `run_dashboard` and `query`. Auto-read requires compatible read-only tool annotations and bounded arguments.

For design inspiration, connect Mobbin and ask a worker to search screens, flows or sections with generic UI terms. Brainz passes text or structured results to the worker. It does not forward image-only previews. Automatic jobs can use the same read-only searches, and a successful Mobbin search can be picked as a discovery source. App patterns are design references: findings cite them but they never count toward customer demand.

While work is running, click the activity beside **Work** and pick a worker to see its current step. The monitor only displays a role, a phase and a recognized connector name. Short calls may finish between refreshes. It never takes a screenshot.

## Watch a product decision

Open a task or meeting brief, choose **… → Track decision**, then write the agreed audience, success metric, constraints and what would change your mind. Choose **Watch** on the decision. Select sources and choose **Watch decision**. Monitoring is optional and requires the paired Brain and original provider.

- With no additional sources selected, the watch reviews the decision itself when it changes. You can include the document’s Notes. To find recurring themes, enable **Auto-read** for Brain notes in Crew and select the matching notes query. The query uses the first non-heading line of the decision. It searches the paired Brain across projects, respects excluded paths and sends up to 12 matching excerpts to your selected provider. Only enable this for appropriate material.
- For a linked issue or launch, first use Research to read the actual Jira issue, GitHub status, Mixpanel report or another supported source. Enable Auto-read for that source. In the original task, select up to three reads including matching notes. Review the exact arguments before starting. New choices come from successful reads in the current task session. A saved watch retains its selections across restarts. Changing connector settings can require a fresh read and setup.
- The app checks on this Mac every six hours for 30 days, slowing to daily after eight quiet checks. Checks wait while the app is closed or signed out. Changed evidence can consume two worker runs within your daily limit, one for analysis and one for independent review when a candidate clears the evidence threshold. **Check now** forces another review. A failure keeps the last findings and retries after two hours. Pause, mark reviewed or delete the document to stop. After pausing you can restart or clear the watch and feedback.
- The avatar puts approvals first and displays up to three recent or important conversations. Choose **All work** for the rest. A new priority signal takes you to its decision. **Mark seen** clears the indicator. Inspect the quotes before acting. The app checks that quotes occur in the supplied excerpts. You decide whether the conclusion follows.

A suggestion from one note stays quiet. A pattern generally needs three distinct sources for priority. A helpful vote lowers that threshold to two. A thumbs-down removes the finding and raises it to four. The watch remembers votes locally by normalized theme and evidence fingerprints. Repeated quotes and explicitly labeled accounts are deduplicated where possible. Put an account on its own line such as `Customer: Pilot shop A`. Source counts are approximate and do not establish the number of independent people. A scope, launch or QA concern grounded in a direct issue, report or build read can surface earlier.

Both kinds of watch use the same review process. A fresh pass with the selected provider checks the strongest claims against the excerpts, tests competing explanations and returns zero or one recommendation. A watch can surface one finding each day. The local Brain ranks pending results during the weekday review window from 4 to 8 PM local time. It surfaces at most three across watches each day, including any earlier urgent findings for directly sourced launch or quality problems. Similar themes in the same project are suppressed for a week. Explicit tasks and approvals remain available immediately. Nothing is sent to colleagues.

Expand a finding to record whether the recommendation **Worked** or **Didn’t work**. A negative outcome requires four sources for that theme in future checks. The watch shows local counts for checks, proposals, surfaced findings and outcomes. Use **Pause** and **Clear watch and feedback** to forget the history.

Use **Discuss** to bring a finding into the document’s chat. **Try prototype** opens a small clickable flow when the agent proposes one. When two variants pass navigation checks, switch between Option A and Option B. Back and Restart stay inside the prototype. These local screens have no executable code or connection to the real product. Expand the finding and choose **Prepare in Actions** to start a connected task from the draft, such as a staging test, issue correction or interview invite. Review each permission request in **Needs you**. A suggested test has not run until you see its result.

## Personal calendar reminders

Events without other participants keep their countdown. Brainz skips automatic meeting prep and hides the join, recording and brief creation controls for these reminders. If a provider supplies no participants, the event is treated as personal. You can still open the event in Calendar.
