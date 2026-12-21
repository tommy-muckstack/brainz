# Quick Actions, Recent and Watch

These features live in the existing Brainz avatar on macOS. A new installation has no Chrome pairing and no passive note suggestions. Opening Quick Actions needs neither Accessibility nor Screen Recording.

## Try it with synthetic data

1. Open the packaged Brainz app and a test Brain. In TextEdit select “We want to simplify onboarding for new users.” Choose **Services → Use Selection in Brainz**. You can assign a shortcut under **System Settings → Keyboard → Keyboard Shortcuts → Services**. If a selection isn't available, the avatar's **+** menu includes **Use selected text** for the composer and **Paste into Quick Actions** for an explicit clipboard read.
2. Edit the selection. Choose **Rewrite** and inspect the draft and attached source. Remove the source or cancel. Selecting text never sends a message. A previous draft stays in the composer. The Service accepts at most 32 KiB of plain UTF-8 text. Shorten or redact it before attaching. The limit is 2,000 bytes including the source label.
3. Choose **More → Keep for later**. Open **+ → Recent** to review or remove it. A keep lasts seven days. **Settings** in this picker controls note activity and Chrome pairing. The shelf can stay empty until a source qualifies. Opening an item and choosing **Use selected context** are separate actions. Note excerpts get an editable preview. Link-only context supplies the locator, with no claim that Brainz visited it. Ignoring suggestions leaves the prompt untouched. Quick Ask has an 8,000-byte prompt budget including its context instructions. Manual text sources share three slots. Images use the existing explicit picker.
4. Try a synthetic palette such as `#E6BE58 #FCF1D5 #D6E056 #5A83EB #403926`. Brainz paints color chips in native text and rich notes. The backing text keeps the original case and characters. Three, four, six and eight hexadecimal digits work, with alpha last. The meeting notes editor paints the sample after the text. Fixed-width terminal cells and third-party web content have their own rendering.
5. Select `https://github.com/example/demo/pull/42` and choose **Watch this**. Inspect the choices and go back. This example is a placeholder. Use only a repository you can read for a real test. A one-time read appears in **Needs you** before any connector call. An unmet condition requires another review to authorize recurring reads. No one-time result implies permission to continue.

## Optional Chrome setup

1. Use a disposable work profile for testing. In Chrome's **Manage Extensions**, enable Developer mode and load the unpacked folder `script/brainz-shelf-chrome`. The extension ID is `lgmbocliiljeenbbeeccbdlkjdlapdgo`. There is no store installation, private signing key, page script, screenshot capture, history read or mandatory site grant.
2. In the intended Brain and project open **+ → Recent → Settings**. Choose **Register Chrome host and copy pairing code**. This replaces the clipboard with a single-use code valid for five minutes. Paste it into **Brainz Work Tabs**, then choose **Pair this profile**. Reopen the avatar. The project is fixed at pairing, including an unassigned scope when starting from All. Disconnect and pair again to switch. Only one pairing is supported per Mac user.
3. In the popup add exact links to a Figma design, a Google document and a saved Look or dashboard on your company's `<tenant>.looker.com` host. Approve each site in Chrome. GitHub PR links also work. Supply short non-sensitive labels such as “Onboarding flow”. A site grant alone doesn't add other resources on that site. Chrome titles and page contents are never collected. Query parameters other than supported tracking tags generally disqualify a route. Use the clean source URL.
4. To exercise ranking, actively return to the prototype five times with at least 30 seconds away between visits. Spend ten total active minutes there. Return to the report three times for two total minutes. Stay on the document for only 10 seconds. Reopen Brainz. The prototype earns 16 points, the report earns 8 and the document earns none. Type “Which onboarding flow should change?” to inspect relevant suggestions. These numbers are a fixture walkthrough, not a report about someone's browsing.
5. **Pause** stops collection. **Forget site** drops that grant and the site's passive records. **Clear recent activity** purges aggregates and check counters, preserving deliberate keeps and independent watches. Prefer disconnecting with Brainz open. **Disconnect this profile** removes extension-local state and requests removal of Brainz's registration. If Brainz was offline, use **Remove previous Chrome pairing** or **Disconnect Chrome** in Recent settings too. Remove the unpacked extension in Chrome. Stop any independent watches from their task cards.

The popup shows pairing scope, allowed sites and the last heartbeat. If disconnected, check the app location and reopen it. Re-register after moving the bundle. This build supports the standard Google Chrome per-user host folder and the default Brainz data location. The named host manifest is `~/Library/Application Support/Google/Chrome/NativeMessagingHosts/app.brainz.shelf.json`. The signed Brainz executable handles one native message and exits. It forwards at most 32 KiB on an owner-only Unix socket under Brainz's work-tabs folder. No public port is opened. The app stores the pairing credential in Keychain. The chosen profile stores its counterpart in extension-local storage. Keep access to the Mac user account and browser profile private.

## How Recent works

The local state file lives under `~/Library/Application Support/Brainz/recent-context/<Brain key>/state.json`. Keys use the existing canonical Brain path. State version 1 is written atomically. Unrecognized versions are preserved. Local files may be included in operating-system backups. These records stay outside the Brain, Git sync, Activity and model prompts until the user explicitly stages a source. Submitted tasks and attachments retain the normal provider and task history policies.

The browser tracks a focused, active, normal tab, excluding incognito, pending navigation and idle state. Visits mature after 20 active seconds. Gaps below 30 seconds can merge without earning time away. A minute alarm and tab events checkpoint progress. A gap over 70 seconds, browser restart, disconnect or changed generation discards uncertain time. Elapsed time is approximate and background throttling may undercount. The app checks the profile, authorization, message sequence, current process session and permitted resource syntax. The extension enforces the exact linked-resource list. Site changes reach an offline app on reconnection.

Automatic rows require 8 points within a rolling day. Each return earns 3 up to 12. Active time earns 2, 4 or 8 at 2, 5 or 15 minutes. An explicit note attachment and a matching approved link in an opened note can each contribute 4. Note signals are avatar opens and attachments, not global tracking of editor focus. Automatic rows lose 2 after six hours or 4 after twelve. Keeps come first. The main list shows up to four items and two automatic items per provider. Dismiss hides an item for seven days. Blocking a site removes passive signals. Clearing activity leaves watches alone. Turning off note suggestions clears note signals independently of Chrome.

A 300 ms debounce precedes query reranking. Distinctive shared terms get two points each. A distinctive whole-label match takes priority. The optional English sentence embedding runs on up to 12 explicitly labeled, project-scoped resources and contributes one point for cosine distance under 0.23. Unsupported languages or a missing local model fall back to words. The cutoff is preliminary. No model download is requested. Automated fixtures cover identical and unrelated English text. No paraphrase accuracy claim is implied.

## Which watches work

| Source | Behavior |
| --- | --- |
| GitHub PR | Review the GitHub account read and PR lookup. Check for merge every 15 minutes. Closed without merging is a separate terminal result. |
| GitHub checks | Paste the exact 40-character SHA. Only a complete nonempty set of successful checks passes. The watch stays on that commit even if the PR moves. |
| Looker saved Look | One numeric field, one result row and a stable query ID on the connected origin. Choose a whole-number threshold and strict or inclusive comparison, hourly or daily. Review the field, filters and timezone. Verify units, cohort and source freshness in Looker. The check timestamp measures when Brainz read the value. |
| Dashboard or experiment | Select the underlying saved Look link manually. No dashboard filters, rollout definitions or unique-shop semantics are inferred. |
| Jira and Slack | Manual references and draft actions. The shortcut has no verified tenant-specific status adapter or separately authorized complete reply-metadata feed. It does not poll message text. |
| Pricing and judgment calls | Use existing Decision or Discovery monitoring where supported. No new weekly pricing feed or scraping. |

Notification-only watches expire after seven days. They use the existing Actions queue and have no model continuation. Sleeping, quitting, signing out or closing the paired Brain can delay checks. The scheduler handles a due check on refresh without replaying every missed interval. **Pause**, **Resume**, **Check now** and the existing stop control apply to an approved waiting watch. To change a target, stop it and review a new baseline. Recognized temporary transport failures back off twice within the deadline. Other failures stop the watch, including unverifiable access and response shape changes. Checks never authorize writes.

After six intentional qualifying visits on at least two local dates in seven days, at least 15 minutes apart, eligible PRs or Looks can receive one inline offer on open. The retained counters use opaque resource keys. Only a currently eligible source can surface. Dismiss suppresses the offer for 30 days. Disable offers in Recent settings without affecting existing watches.

## Developer checks

The workspace uses the runtime shader feature on Command Line Tools Macs. Run from the repo root with the pinned toolchain, dependencies and a local Chromium installed.

```sh
node --test script/brainz-work-tabs.test.mjs
cargo test --locked -p gpui -p gpui_platform --features gpui_platform/runtime_shaders,gpui_platform/test-support --lib brainz_hex_tokens_keep_original_indices
cargo test --locked -p brainz_calendar -p gpui_platform --lib --features gpui_platform/runtime_shaders,gpui_platform/test-support,util/debug-embed -- --test-threads=1
CLIPPY_PROFILE=dev CLIPPY_DEFAULT_FEATURES=1 ./script/clippy -p brainz_calendar -p gpui_platform --features gpui_platform/runtime_shaders,gpui_platform/test-support,util/debug-embed
swiftc -parse-as-library -D BRAINZ_DESKTOP -module-cache-path target/tools-swift-cache script/brainz-{tools,windows,workspaces,present,desktop,selection-service-test}.swift -o target/selection-checks
target/selection-checks
script/brainz-whiteboard-build
(cd target/note-frontend && node_modules/.bin/playwright test tests/note.spec.ts)
cargo build --locked -p zed -p cli --bin brainz --bin cli --features util/debug-embed,gpui_platform/runtime_shaders
export BRAINZ_APP_DIR="$PWD/target/Brainz-Shelf-QA.app"
BRAINZ_NO_OPEN=1 BRAINZ_BINARY="$PWD/target/brainz" BRAINZ_CLI_BINARY="$PWD/target/cli" script/brainz-local --no-build
plutil -lint "$BRAINZ_APP_DIR/Contents/Info.plist"
plutil -extract NSServices json -o - "$BRAINZ_APP_DIR/Contents/Info.plist"
codesign --verify --deep --strict "$BRAINZ_APP_DIR"
python3 script/brainz-work-tabs-host-test.py "$BRAINZ_APP_DIR"
git diff --check
```

The host test only exercises invalid frames. The first launch of the newly ad-hoc-signed debug binary took about 14 seconds here. Subsequent invalid-frame checks took about 50 ms. Neither number measures tab-to-shelf latency.

The selection test uses a private pasteboard. Node tests use a fake Chrome runtime and fake clock. Rust tests cover scoring, scope, framing, approval, serialized state, numeric comparisons and sourced results. Live Chrome pairing, live provider accounts, a real seven-day watch, sleep recovery, VoiceOver, notarization and distribution require separate checks.

## References

[Tip at c3ef643](https://github.com/tanin47/programmable-tooltip/tree/c3ef6437f9ad35f1618cced1c61138631ee22718) and [Shelf at 3afb213](https://github.com/Rod2003/shelf/tree/3afb21331633bab74f394bf076535c9273289210) informed the interaction design. Both are MIT licensed. Brainz uses its own implementation. No source or binary from either project is bundled and no new third-party notice is required for copied code.

Platform references include [Apple Services](https://developer.apple.com/documentation/bundleresources/information-property-list/nsservices), [Apple Natural Language](https://developer.apple.com/documentation/naturallanguage/nlembedding), [Chrome native messaging](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging), [optional permissions](https://developer.chrome.com/docs/extensions/reference/api/permissions), [extension worker lifecycle](https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle), [storage](https://developer.chrome.com/docs/extensions/reference/api/storage) and [idle detection](https://developer.chrome.com/docs/extensions/reference/api/idle).
