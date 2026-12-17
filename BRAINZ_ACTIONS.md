# Research and Actions in the avatar

Pair a Brain and sign in to your chosen AI provider. Open the avatar, then open the mode picker below the input. The input stays at the top as you scroll. You can still create a sticky from the plus tile in Sticky Notes.

## Research

Use Research when a decision depends on evidence. This mode only offers recognized read operations. Which sources are available depends on your connections and their tool descriptions.

> Should we invest in activation or retention next quarter? Compare recent customer conversations, usage and open Jira issues for the same segment. Count distinct customers, link the evidence, surface contradictions and tell me what would change the recommendation.

> Give me three different ways to solve the biggest problem, including one we can try this week without engineering. For each one, name the riskiest assumption and the cheapest way to test it.

Check citations and sampling gaps before treating a conclusion as a roadmap decision. A missing source or a failed query leaves a gap in the evidence.

## Actions

Use Actions for requests that may change something or need to resume later.

> Find a free 30-minute slot for me and alex@example.com on Tuesday between 1 and 4 PM Eastern. Propose a follow-up invite with a short agenda.

> Check whether PR 42 in owner/repo has merged. If it is open, check every hour for two days. When it merges, draft a release note for me.

Open **Needs you** to see the next request. Check the destination, account, content and time. Choose **Allow once**, **Revise** or **Deny**. Each change needs its own approval. Calendar invites recheck the organizer and guests immediately before sending. If availability is unknown or busy, no invitation is sent.

A watch needs a successful read and separate approval to repeat that read. Checks can run every 15 minutes to 24 hours for up to 30 days. Waiting tasks free their worker slot. Stop a task to cancel future checks. Keep Brainz running with the same Brain paired and provider signed in. Overdue checks resume when available. If a write was interrupted, verify the destination before trying again.

## Connect sources

In the avatar gear, choose **Off**, **Review** (default) or **Auto-read** for each available source. Auto-read permits a limited set of small reads without a prompt. **Research before meetings** is opt-in and uses eligible Auto-read MCP sources. Tool results can go to the selected AI provider. Queries go to the relevant service. Keep confidential sources off unless that use is appropriate. Task state, including watch arguments, is stored locally.

- **Jira, Mixpanel, Notion and Slack** use compatible signed-in Codex MCP connections. The MCP bridge requires Codex even when Claude handles reasoning. Slack posting requires a compatible send tool and an approved Actions request. A regular Slack draft stays a draft.
- **GitHub** uses an authenticated GitHub CLI (`gh auth status`). Built-in branch creation and file writes target `brainz/` branches. Verify the workflow and branch before allowing a workflow run.
- **Google Calendar, Gmail, Drive and Docs** use the Google Workspace CLI. Install it with the helper below and follow its sign-in instructions. Gmail reads return message metadata and snippets.
- **Browser tests** use Node.js, installed Chrome and Playwright in a temporary profile. Use a test site and review all steps. Clicks may change data. Redirects and cross-origin requests are blocked, so some sites will fail.

From the repository root, run `script/brainz-actions-setup check` to inspect installed tools. Run `script/brainz-actions-setup google`, `browser` or `both` to install the optional packages under `~/.config/brainz/actions` using npm. Sign in separately. The helper does not connect accounts. Reopen the gear after setup.
