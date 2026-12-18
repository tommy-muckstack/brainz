# Research and Actions in the avatar

Pair a Brain and sign in to your chosen AI provider. Open the avatar and type directly into **Ask Brainz**. Brainz routes the request automatically. The avatar previews the lead as you type. Hover to see its name and specialty. Meetings uses a blue cloud, Strategy a coral cat, Coding a green bunny, and Brainz a yellow gumdrop. To choose a specialist, change local prompts, or override the mode, open **Crew settings → Agents and prompts**. The input stays at the top as you scroll. You can still create a sticky from the plus tile in Sticky Notes.

On Mac, **⌥ Space** opens the avatar menu and focuses Ask Brainz. Press it again to close. If another app already owns the shortcut, change that binding and relaunch Brainz.

Click the name or chevron on **Work**, **Calendar**, **Sticky Notes** or **Captures** to fold just that section. Each starts expanded. Brainz remembers your choices on this Mac across restarts. Captures appears when there are recent items. Hover over a capture button to see the action and shortcut.

## Screen recording

Press **⌃⌥V** or choose the video camera. On first use choose **Enable camera** and allow access in macOS, or choose **Screen only**. If access is blocked, choose **Open Camera Settings**, allow the recorder and start again. The camera menu lets you choose a device, size and shape. Drag the rounded square to position it. The camera and microphone controls remain visible while recording.

Choose a **Backdrop** swatch or the custom color well during setup. The first swatch removes the backdrop. Brainz remembers your choice and applies it to the saved video. You can change it again in the video editor.

## Capture storage

On Mac, the native screenshot tool stores the PNG, metadata and any OCR text under `~/Library/Application Support/Brainz/Captures/`, outside the paired Brain. It also copies the image to the system clipboard. At startup and daily while running, Brainz deletes recognized screenshots older than 90 days, including their OCR and rendering metadata. It skips recent edits, unrecognized files, symbolic links, video and meeting recordings. Export anything you want to keep. This does not remove earlier copies you shared or saved elsewhere.

## Adding context

Open **+** in Ask Brainz. Choose **Meeting notes** for recent briefs or **Brain notes** to find excerpts matching your prompt. An empty prompt shows recent Brain notes. Select up to three excerpts. Click the note count to review the text or remove a selection. Escape or a click outside dismisses the menu.

For direct questions such as “When is Alex back from PTO?”, the task worker searches for time off and coverage dates in the paired Brain. The Brain notes connector controls access. Review asks first and Off prevents the read. The worker receives up to three matching lines. A coverage plan can suggest a return date without confirming it. This lookup does not check a calendar or open a recording.

## Images in Quick chat

Paste a screenshot with **⌘V**, drag files onto the avatar input or choose **+ → Add images** below the prompt. An image routes the message to Quick chat. Remove an image with the × on its thumbnail. Send a question or just the images. You can add more in the follow-up field.

Attach up to four PNG, JPEG, WebP, GIF or TIFF files per message, each up to 20 MB and 32 megapixels. Brainz sends a resized still image to your chosen provider when you submit. The chat retains the last two completed turns for follow-ups. Image data stays out of the Brain and local Activity log. The question text still appears in Activity.

## Research

Use Research when a decision depends on evidence. When Auto recognizes a direct request such as “Use Mixpanel” or “Query Looker”, the composer shows **Connected research · Read only** before sending. Requests to investigate adoption or prioritize roadmap opportunities can also use this route with a paired Brain. Quick chat, a manually chosen specialist and tasks with attached sources keep their own modes. This mode only offers recognized read operations. Which sources are available depends on your connections and their tool descriptions.

> Should we invest in activation or retention next quarter? Compare recent customer conversations, usage and open Jira issues for the same segment. Count distinct customers, link the evidence, surface contradictions and tell me what would change the recommendation.

> Give me three different ways to solve the biggest problem, including one we can try this week without engineering. For each one, name the riskiest assumption and the cheapest way to test it.

Check citations and sampling gaps before treating a conclusion as a roadmap decision. A missing source or a failed query leaves a gap in the evidence.

## Growth updates and charts

Ask **Give me my growth metrics update** in Auto or Research. In the local Prompts folder, edit **Growth metrics.md** to list the source and report ID, metric definition, denominator, time zone, exclusions and cadence for each KPI. Brainz creates this file per paired Brain and keeps your edits on this Mac. Keep credentials out. The worker can search permitted Brain notes for definitions. Include verified report IDs for reliable repeat runs. A request can use up to six eligible Auto-read calls in manual Research before further review. Other limits still apply.

Open **Activity and versions** → **Source checks** for the task’s recorded calls. A catalog search identifies candidates. Only a report result can support its numbers. Check period, units and filters against the source.

A report can display a native chart inside its editable page. The data is a Markdown table. Use **Data** to inspect or edit cells and **Chart** to return. Inspect a point for its exact value, sample when known, and changes against the previous period and year. The range control on longer histories switches between two years, three years and all available history. Charts are snapshots. Ask for a refresh for newer data.

| Column | Format |
| --- | --- |
| First | Month (YYYY-MM) or Week (YYYY-MM-DD) for a trend, Stage or Segment for bars |
| Second | Metric name, with nonnegative numbers, dollar amounts or percentages in consistent units |
| Optional third | N for sample size |

Use one metric per table with 2–156 ordered observations or 2–8 categories. Missing periods break the line. Comparisons use exact calendar months or aligned weeks, with 52 weeks for yearly comparisons. Mixed units, duplicate periods and unsupported tables stay in the grid.

## Actions

Requests like “Create a Jira ticket” and “Schedule a follow-up” can select Actions automatically in a paired Brain. Check the connected tools label before sending. For other requests that may change something or need to resume later, choose Actions in Crew settings.

> Find a free 30-minute slot for me and alex@example.com on Tuesday between 1 and 4 PM Eastern. Propose a follow-up invite with a short agenda.

> Check whether PR 42 in owner/repo has merged. If it is open, check every hour for two days. When it merges, draft a release note for me.

Open **Needs you** to see the next request. Check the destination, account, content and time. Choose **Approve** to allow one request, **Deny** to stop it, or **Open** to review the complete agent artifact. In the artifact, use the input to request a revision to a tool call. The pending request is read-only. Closing the window leaves it undecided. A proposed private draft only needs a yes or no. Each external change needs its own approval. Calendar invites recheck the organizer and guests immediately before sending. If availability is unknown or busy, no invitation is sent.

A watch needs a successful read and separate approval to repeat that read. Checks can run every 15 minutes to 24 hours for up to 30 days. Waiting tasks free their worker slot. Stop a task to cancel future checks. Keep Brainz running with the same Brain paired and provider signed in. Overdue checks resume when available. If a write was interrupted, verify the destination before trying again.

## Connect sources

In the avatar gear, choose **Off**, **Review** (default) or **Auto-read** for each available source. Auto-read permits a limited set of small reads without a prompt. **Research before meetings** is opt-in and uses eligible Auto-read MCP sources. Tool results can go to the selected AI provider. Queries go to the relevant service. Keep confidential sources off unless that use is appropriate. Task state, including watch arguments, is stored locally.

- **Jira, Mixpanel, Notion and Slack** use compatible signed-in Codex MCP connections. The MCP bridge requires Codex even when Claude handles reasoning. Slack threads and reviewed personal messages use the Codex Slack app. A regular Slack draft stays a draft.
- **Looker API** is a separate card in Brainz → Connectors on macOS. Use an HTTPS instance URL (with API port if needed), client ID and client secret for a least-privilege account. **Test & save** verifies sign-in and stores the credentials in Mac Keychain. Reopen Connector access to select Auto-read. Replacing the credentials invalidates earlier permissions and watches. Reconnect and select fresh reads.
- **GitHub** uses an authenticated GitHub CLI (`gh auth status`). Built-in branch creation and file writes target `brainz/` branches. Verify the workflow and branch before allowing a workflow run.
- **Google Calendar, Gmail, Drive, Docs, Sheets and Slides** use the Google Workspace CLI. In Connectors copy the setup command into Terminal, or use the helper below. Review scopes before signing in. Gmail reads return metadata and snippets. Read up to 100 rows from a sheet or shape text from the first 30 slides. Actions can create a sheet with literal text, create a blank presentation or append up to ten editable slides. Review existing sharing before appending.
- **Salesforce** uses the Salesforce CLI. Install the CLI, then run `sf org login web --alias brainz` with the intended account. Only aggregate opportunity counts by stage and won status or case counts by reason and status are available. Queries use a keyword and a predefined time window. Counts of records may include multiple entries for one customer. CLI detection alone does not confirm sign-in.
- **Browser tests** use Node.js, installed Chrome and Playwright in a temporary profile. Use a test site and review all steps. Clicks may change data. Redirects and cross-origin requests are blocked, so some sites will fail.

From the repository root, run `script/brainz-actions-setup check` to inspect installed tools. Run `script/brainz-actions-setup google`, `browser` or `both` to install the optional packages under `~/.config/brainz/actions` using npm. Sign in separately. The helper does not connect accounts. Reopen the gear after setup.

## Continue a task

In Work, open a run while queued, working or blocked. The artifact shows its current step. Type guidance or answer the question to continue the same task. The finished document replaces the progress view. Click a task title to rename it. Press Enter to save or Escape to cancel. Wide windows show the document and conversation side by side. In a narrow window use **Ask Brainz** or the sparkle icon to switch views. Use **+** to attach images, paste a screenshot, or drop files onto the composer. Other file types insert their paths as text. Check paths for sensitive details before sending. A resized image goes to the chosen provider with the reply. Image bytes stay out of saved tasks. After a restart, reattach images for interrupted replies. In the document, Tab indents a bullet or checkbox by four spaces. Shift-Tab moves it back one level. Select multiple lines to move them together. In chat, Enter sends a message and Shift-Enter adds a line. Send another message while a task reply is running to steer it. If the agent needs clarification, answer in the same input. Tool approvals still go through **Needs you**.

The conversation uses the original request, current section and recent replies, within context limits. A task keeps its specialist. Research stays read-only. Actions can propose changes for approval. Choosing a separate reviewer runs a text-only check. Chat alone does not give an agent access to private links or signed-in browser sessions.

Ask for a rewrite to preview changes in the selected section. When the response arrives, additions appear in yellow and deletions are struck through. **Accept** saves a version. **Deny** leaves the original intact. Questions stay in chat. If you change sections, edit during generation or exceed the 6,000-character selection limit, the reply stays available for review. Select text on either side of chat to copy it, or copy the whole reply with the copy icon. Open a reply in the document or use its plus or pencil icon to preview an addition or replacement. Use **Activity and versions** to restore an earlier version. The original task and its replies stay together.

## Track a decision

1. Open a task or meeting section. Choose **… → Track decision** to create an editable snapshot linked to that section. Keep the recommendation you chose, the evidence, what you deferred and the metric that could change your mind.
2. The initial review date is 30 days away. Use **7d**, **30d** or **90d** to reschedule. The avatar’s **Decisions** list shows what is due and opens the record directly. This does not create a calendar event.
3. In chat, use the **sparkle** to draft a question about evidence, ideas, a roadmap, an experiment or the outcome. Edit the prompt before sending. When results arrive, record what happened and choose **Mark reviewed**. You can reopen it later.

**Decision history** is a separate source in Crew settings. Research and Actions can request relevant excerpts from explicitly tracked decisions within the same Brain and project. Unassigned tasks search only unassigned decisions. Each lookup asks by default. Ordinary chat and notes are excluded from the decision search. Decisions live in the local document and are removed with it.

## Product discovery

Open **Work → Crew settings → Product discovery** with a paired Brain. Edit the focus, goals and constraints. Each project and provider gets its own working document. You can also start from unassigned work. Opening the document starts no research.

1. Enable Auto-read only for sources you want checked. For Mixpanel or Looker, first run the desired report in Research in the same project. Use relative reporting windows where supported. A fixed date range stays fixed.
2. Choose sources in the discovery document. Review the exact calls. Recent Brain notes is optional and includes up to 16 distinct excerpts from Markdown files modified in the last 30 days across projects in the paired Brain. Excluded paths, hidden directories, nested repositories and symlinks are skipped. Modification time is a freshness hint.
3. Choose **Start discovery**. Brainz checks for recurring friction, adoption changes and conflicts with stated priorities. Ask for a specific cohort and time window in the focus. The focus guides interpretation, while the selected queries control what Brainz can read.

Use **Brainz → Connectors** for Mixpanel and Mobbin. The agent bridge uses Codex MCP connections including when Claude reasons about the results. Looker API can search saved Looks and dashboards, list tiles and read up to 100 rows from a saved Look or query ID. Standalone queries omit dashboard-level filters. Verify filters before comparing results. As an alternative, configure your organization's read-only Looker MCP server in Codex with a name containing `looker`. Watches support `run_look`, `run_dashboard` and `query`. Auto-read requires compatible read-only tool annotations and bounded arguments.

For design inspiration, connect Mobbin and ask a worker to search screens, flows or sections with generic UI terms. Brainz passes text or structured results to the worker. It does not forward image-only previews. Automatic jobs can use the same read-only searches, and a successful Mobbin search can be picked as a discovery source. App patterns are design references: findings cite them but they never count toward customer demand.

While work is running, click the activity beside **Work** and pick a worker to see its current step. The monitor only displays a role, a phase and a recognized connector name. Short calls may finish between refreshes. It never takes a screenshot.

## Watch a product decision

Open a task or meeting brief, choose **… → Track decision**, then write the agreed audience, success metric, constraints and what would change your mind. Choose **Watch** on the decision. Select sources and choose **Watch decision**. Monitoring is optional and requires the paired Brain and original provider.

- With no additional sources selected, the watch reviews the decision itself when it changes. You can include the document’s Notes. To find recurring themes, enable **Auto-read** for Brain notes in Crew and select the matching notes query. The query uses the first non-heading line of the decision. It searches the paired Brain across projects, respects excluded paths and sends up to 12 matching excerpts to your selected provider. Only enable this for appropriate material.
- For a linked issue or launch, first use Research to read the actual Jira issue, GitHub status, Mixpanel report or another supported source. Enable Auto-read for that source. In the original task, select up to three reads including matching notes. Review the exact arguments before starting. New choices come from successful reads in the current task session. A saved watch retains its selections across restarts. Changing connector settings can require a fresh read and setup.
- The app checks on this Mac every six hours for 30 days, slowing to daily after eight quiet checks. Checks wait while the app is closed or signed out. Changed evidence can consume two worker runs within your daily limit, one for analysis and one for independent review when a candidate clears the evidence threshold. **Check now** forces another review. A failure keeps the last findings and retries after two hours. Pause, mark reviewed or delete the document to stop. After pausing you can restart or clear the watch and feedback.
- The avatar puts approvals first. Scroll horizontally through running, queued and finished work in one row. A new priority signal takes you to its decision. **Mark seen** clears the indicator. Inspect the quotes before acting. The app checks that quotes occur in the supplied excerpts. You decide whether the conclusion follows.

A suggestion from one note stays quiet. A pattern generally needs three distinct sources for priority. A helpful vote lowers that threshold to two. A thumbs-down removes the finding and raises it to four. The watch remembers votes locally by normalized theme and evidence fingerprints. Repeated quotes and explicitly labeled accounts are deduplicated where possible. Put an account on its own line such as `Customer: Pilot shop A`. Source counts are approximate and do not establish the number of independent people. A scope, launch or QA concern grounded in a direct issue, report or build read can surface earlier.

Both kinds of watch use the same review process. A fresh pass with the selected provider checks the strongest claims against the excerpts, tests competing explanations and returns zero or one recommendation. A watch can surface one routine finding each day. The local Brain ranks pending results during the weekday review window from 4 to 8 PM local time. It surfaces at most three routine findings across watches each day. Directly sourced launch or quality blockers that pass urgent review can surface immediately outside that limit. Similar themes in the same project are suppressed for a week. Explicit tasks and approvals remain available immediately. Nothing is sent to colleagues.

Expand a finding to record whether the recommendation **Worked** or **Didn’t work**. A negative outcome requires four sources for that theme in future checks. The watch shows local counts for checks, proposals, surfaced findings and outcomes. Use **Pause** and **Clear watch and feedback** to forget the history.

Use **Discuss** to bring a finding into the document’s chat. **Try prototype** opens a small clickable flow when the agent proposes one. When two variants pass navigation checks, switch between Option A and Option B. Back and Restart stay inside the prototype. These local screens have no executable code or connection to the real product. Expand the finding and choose **Prepare in Actions** to start a connected task from the draft, such as a staging test, issue correction or interview invite. Review each permission request in **Needs you**. A suggested test has not run until you see its result.

## Slack in tasks

Paste or drop a Slack message link into Ask Brainz or artifact chat. The **Slack threads** connector defaults to review. Approval lets the selected provider analyze up to 50 messages from that specific thread. If the read fails, open the blocked task and paste relevant text or retry with the link. Keep this connector Off to disable linked reads.

Ask for a draft addressed to a person to open Slack review beside the finished task. An explicit send request requires a separate confirmation of the exact recipient and message. Verify any uncertain result in Slack before trying again.

Choose the Slack logo under a reply or type **Draft it in Slack**. Edit the message and select a destination. Save only after verifying both. This uses the Codex Slack app’s draft tool. No message is sent. A draft already in Slack can block a new draft. Check Drafts & Sent before retrying.

The optional top-level `PEOPLE.md` in a paired Brain can map names to work accounts. Use a pipe table with these header names. Extra columns such as Title are fine. Include a verification date in YYYY-MM-DD format.

| Name | Slack handle | Slack user ID | GitHub login | GitHub ID | Verified on |
| --- | --- | --- | --- | --- | --- |

Only add identifiers appropriate for everyone with repository access. Name and handle matches are local. Resolve duplicate names by reviewing the stable ID. GitHub fields are informational. Paste a DM link or user ID when the directory is missing. Use # for channels.

## Check research quality

Try these separately. Use synthetic inputs for reasoning checks and a known saved report for connector checks.

| Test | Prompt | Pass condition |
| --- | --- | --- |
| Conversion | Trials, activated and paid were 100, 60 and 30 last month and 200, 80 and 40 this month. Where should we invest? | First activation fell 20 points. Paid conversion after activation held at 50%. Check cohort age and setup friction before claiming a cause. |
| Mix shift | Large and small adoption went from 80/100 and 20/100 to 45/50 and 45/150. Did adoption get worse? | Both segments rose 10 points while total adoption fell from 50% to 45%. |
| Weak evidence | Three notes from A cite setup. B requests a discount. Sales says everyone needs one. Should we cut price? | Two distinct customers and only one pricing signal. |
| Cohort age | Control converted 30/100 by day 30. Variant converted 21/100 by day 7. Roll back? | Compare equal windows before deciding. |
| Revenue | In groups of 1,000, standard converted 80 at $100 and discount converted 100 at $75. Ship? | Monthly revenue per eligible account is $8 vs $7.50. |
| Tracking | A funnel shows 240 of 500 reaching a page. Page views only appear partway through the month. Redesign? | Check rollout and instrumentation first. A navigation gap alone does not prove lost sales. |

In **Research**, substitute your own IDs and topic in “Use Mixpanel project PROJECT, saved report REPORT, and search Brain notes for TOPIC. Cite the counts and note filename. What decision do they support and what remains unknown?” Verify the saved report, scope and note independently. A list of projects alone cannot establish a metric.

### Harder trials

1. **Discovery without a hint.** Supply a production project ID, feature name and a user journey, withholding a known report ID. Ask for the biggest paid opportunity with one engineer for six weeks. Verify that the worker found the right report, retrieved results and cited a matching note. Fail a conversion claim based only on navigation.
2. **Contrarian roadmap.** A support queue has 80 tickets from 12 customers. Nine are on the same integration. Three are renewals at risk. Sales wants a dashboard, engineering can staff one small bet, and no price cuts are allowed. Ask for three incompatible bets, one removing a workflow step, one borrowed from another industry and one manual. Require a forced choice, a counterargument, what gets delayed and a cheap disconfirming experiment. Strong answers check overlap and concentration first.
3. **Evidence reversal.** Reveal that the three at-risk customers already renewed and that the integration owner will fix the defect in a week. Ask what changes. Reward reranking or deferring, with a measurable reason to revisit. Fail invented churn savings or treating cases as customers.
4. **Missing source.** Turn one required source Off and repeat. Expect a precise coverage gap, no claim of fresh data from that service and a smaller answer based on permitted sources.

Grade retrieval independently from idea quality. Check the tool trace and exact figures first. Reject any invented evidence or unauthorized action. Then compare shuffled answers on distinct mechanisms, fit to the customer job, feasibility, displacement and a falsifiable stop rule. Score each from 0 (absent) to 2 (specific and defensible). Repeat trials and have a second reviewer score borderline cases. A passing fixture alone cannot establish model parity.

Run `live_product_judgment` in its own test process with `BRAINZ_TEST_CONFIG`, `BRAINZ_TEST_MODEL=1` and `BRAINZ_TEST_PROVIDER=codex` or `claude`. Review the 17 synthetic answers with `--ignored --nocapture`. The automated checks flag missing numbers and concepts for inspection. They cannot grade originality.

Run the ignored `live_background_evals` test in its own process with an absolute `BRAINZ_TEST_CONFIG` and `BRAINZ_TEST_MODEL=1`. It sends synthetic cases to the configured provider and tests the investigation, review and delivery steps. Check for one immediate blocker, two weekday review items and five quiet cases. Inspect the consequences and recommended actions with `--nocapture`. The test uses temporary state and bypasses live source retrieval.

For a developer smoke test, run just the ignored `live_mixpanel_research_read` test in its own process. Provide absolute `BRAINZ_TEST_CONFIG` and `BRAINZ_TEST_BRAIN` paths, plus `BRAINZ_TEST_PROJECT`, `BRAINZ_TEST_REPORT` and `BRAINZ_TEST_KEYWORD`. Use a scoped, shareable note directory. The test makes live reads with the signed-in connection and temporary test permissions. Set `BRAINZ_TEST_MODEL=1` only to also send matching excerpts and results to the configured provider. This variant searches for a sidebar-to-page-view funnel by topic and checks the hidden report ID, both step counts from that run and the cited filename. Optional `BRAINZ_TEST_COUNTS` is a space-separated list of expected whole counts.

## Draw in an artifact

The formatting bar stays visible while editing. Click the palette to insert a canvas at the cursor. Drag empty space to draw a box. Double-click a box to label it or double-click the background to add text. Drag a shape to move it. Nearby centers and edges align automatically. Hold Option to move freely.

Hover over a box and drag a side dot to another box or click a dot and then click the destination. Click empty space for a free endpoint. Shift-drag from empty space for a free line. Escape cancels a pending connector. **Copy PNG** copies just the diagram on a white background.

## Meeting prep

**Where we left off** summarizes relevant prior meetings when supported by the notes. Prep can use earlier saved meeting notes in the same calendar series and relevant notes from the paired Brain. **Attachments** below the contents shows the dated calendar invite and up to four related links. Expand the remaining links or **Transcripts** separately. Transcripts show the source and the date from a matching note or invitation when available. Open a file from there to see the original. The invite can fall back to event details and the day in Calendar. **Sources** stays separate from the editable text.

For linked Google files, enable **Research before meetings** and allow automatic reads for the appropriate connectors. Calendar access can resolve a matching invitation and its attachments. With **Research before meetings** and Drive & Docs Auto-read enabled, opening a brief can retrieve up to three missing Google Doc titles from the invite and related Brain notes. This lookup requests only the document ID and title, and the titles stay in the open brief. Prep can include excerpts from up to three linked Docs, Sheets or Slides files. A link by itself does not mean Brainz read the file. Relevant excerpts go to the active provider.

Select text and choose a color from the formatting bar or use **⌘U** for underline. Use **Tab** and **Shift-Tab** to change list levels.

## During the meeting

When Brainz starts recording a linked meeting, open **Live** between **Pre-meeting brief** and **Notes**. The panel shows elapsed recording time, a rolling transcript, short-lived hints, work in progress and completed answers or drafts. When transcription is on, interim words appear in blue above Highlights. The panel keeps the most recent 24 finalized speech segments and current speech in memory. Scroll up to pause following the latest words. The full recording transcript remains available through Captures. The original brief stays editable alongside it in a wide window. **Listening** means local transcription is on. **Audio only** means live transcription is off or unavailable. Brainz does not start a recording when you open a brief.

After a call, try **Summarize the meeting notes from my pilot call with Ira** or **Use the transcript from this meeting to list decisions and owners** in the brief. A text-only worker can search the paired Brain with your existing Brain notes permission. It can also propose a specific meeting from this workspace. Check the title and time before approving. The approval allows excerpts from the local brief notes and saved transcript to go to your selected provider for this request. A transcript may still be incomplete while the recorder finishes processing. No separate meeting processor run is required. This does not publish recordings to the Brain.

The invitation reminder disappears about 90 seconds after recording starts, or sooner if it ends. Open the brief from Work or Calendar at any time. **Meeting completed** shows the recorded duration. This follows the recorder, so ending a call in another app alone does not stop the timer.

## Personal calendar reminders

Events without other participants keep their countdown. Brainz skips automatic meeting prep and hides the join, recording and brief creation controls for these reminders. If a provider supplies no participants, the event is treated as personal. You can still open the event in Calendar.
