//! Market intelligence is a read-only Research request. Small, dated
//! reference sets keep examples citable when live design search is off.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Topic {
    Onboarding,
    ProductLedSales,
    Patterns,
}

pub(crate) fn topic(request: &str) -> Option<Topic> {
    let lower = request.to_ascii_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let any = |tokens: &[&str]| words.iter().any(|word| tokens.contains(word));
    if any(&[
        "no",
        "never",
        "without",
        "avoid",
        "not",
        "don",
        "exclude",
        "offline",
        "private",
        "only",
        "rewrite",
        "draft",
        "send",
        "post",
        "email",
        "schedule",
        "define",
        "explain",
        "fictional",
        "hypothetical",
        "mock",
        "synthetic",
        "attached",
        "mixpanel",
        "looker",
        "salesforce",
        "jira",
        "slack",
        "notion",
        "internal",
    ]) || lower.contains("slack.com/archives/")
        || lower.contains("from this")
        || lower.contains("these notes")
        || lower.contains("using this")
        || lower.contains("brain notes")
    {
        return None;
    }
    let market = lower.contains("market intelligence");
    let inspiration = any(&[
        "inspiration",
        "inspriration",
        "inspo",
        "examples",
        "patterns",
        "references",
        "benchmark",
        "benchmarks",
    ]);
    let pls =
        any(&["pls"]) || lower.contains("product-led sales") || lower.contains("product led sales");
    if pls
        && any(&[
            "signals",
            "signal",
            "trigger",
            "triggers",
            "playbooks",
            "playbook",
        ])
    {
        Some(Topic::ProductLedSales)
    } else if (market || inspiration || any(&["mobbin"]))
        && any(&["onboarding", "signup", "activation"])
    {
        Some(Topic::Onboarding)
    } else if market
        || (any(&["mobbin"])
            && any(&[
                "use", "using", "search", "check", "research", "browse", "look", "find", "compare",
                "access",
            ]))
        || inspiration
            && any(&[
                "flow",
                "flows",
                "ux",
                "ui",
                "paywall",
                "checkout",
                "dashboard",
                "dashboards",
            ])
    {
        Some(Topic::Patterns)
    } else {
        None
    }
}

impl Job {
    // Market requests use only public references. Dedicated search APIs
    // still pass through the normal review step for unrecognized reads.
    pub(super) fn research_read(&self, call: &Value, catalog: &[Value]) -> bool {
        if self.market_topic().is_none() {
            return grants::recognized_read(call, catalog);
        }
        allowed(call)
            && call["arguments"]
                .as_object()
                .is_some_and(|args| args.len() <= 10)
            && call["arguments"].to_string().len() <= 512
            && catalog.iter().any(|entry| {
                entry["server"] == call["server"]
                    && entry["tool"] == call["tool"]
                    && entry["annotations"]["readOnlyHint"] == true
                    && entry["annotations"]["destructiveHint"] != true
            })
    }

    pub(super) fn market_topic(&self) -> Option<Topic> {
        if !self.product_research() || self.work.meeting.is_some() || self.automatic.is_some() {
            return None;
        }
        topic(self.instructions.first()?)
    }
}

pub(super) fn source(server: &str) -> bool {
    let server = server.to_ascii_lowercase();
    server.contains("mobbin")
        || matches!(
            server.as_str(),
            "exa" | "tavily" | "brave-search" | "web-search"
        )
}

pub(super) fn allowed(entry: &Value) -> bool {
    let Some(server) = entry["server"].as_str() else {
        return false;
    };
    let tool = entry["tool"].as_str().unwrap_or_default();
    source(server)
        && (if server.to_ascii_lowercase().contains("mobbin") {
            matches!(tool, "search_flows" | "search_screens" | "search_sections")
        } else {
            tool == "search"
                || matches!(
                    (server.to_ascii_lowercase().as_str(), tool),
                    ("exa", "web_search_exa")
                        | ("tavily", "tavily-search" | "tavily_search")
                        | ("brave-search", "brave_web_search")
                        | ("web-search", "web_search")
                )
        })
}

const COMMON: &str = "Market intelligence. Compare two or three specific examples, prioritizing applicability over popularity. Prefer primary documentation or a concrete flow. Use only the supplied reference set and relevant results from approved searches. Cite a direct source link or returned record ID alongside each example. Separate documented behavior from your proposals. State which sources were actually checked. Built-in references were curated Dec 18, 2026 and are not live searches. Never invent conversion lifts, customer evidence or claims about what a company does internally. If a live search is unavailable or empty, label that gap and use relevant references or clearly labeled hypotheses. Never put internal names, customer details or pasted text in a search. End with one small experiment, a success measure and a guardrail.";
const DESIGN: &str = "For interface inspiration use Mobbin search_flows first when available, then search_screens or search_sections for a missing step. Use generic pattern names. Identify the starting state, the exact steps through first value, where friction is deferred, what to borrow and when it would backfire. Never claim to have seen a screen based on metadata.";
const ONBOARDING: &str = "Reference set for onboarding. GitHub Hello World teaches collaboration through a real repository, a branch, an edit, a pull request and a merge (https://docs.github.com/en/get-started/using-github/hello-world). Slack separates workspace creation from inviting coworkers (https://slack.com/help/articles/206845317-Create-a-Slack-workspace and https://slack.com/help/articles/201330256-invite-new-members-to-your-workspace). These are documented setup paths, not screenshots.";
const SALES: &str = "PLS means product-led sales. Look for account-level buying intent. For each trigger give the eligible segment, observable event sequence, proposed threshold and window, likely false positive, suppression rule and next human action. Mark thresholds as hypotheses. Never contact anyone or claim a signal proves intent. Pocus describes combining fit, usage like teammate invitations and intent like pricing views or seat additions (https://www.pocus.com/blog/the-definitive-pql-guide-part-1). HubSpot documents event frequency, time windows and decay in lead scoring (https://knowledge.hubspot.com/scoring/understand-the-lead-scoring-tool). These are starting points, not measured customer results.";

impl Topic {
    // Report the actual absence of calls independently of the generated copy.
    pub(super) fn coverage(self) -> &'static str {
        match self {
            Self::Onboarding => {
                "\n\n**No live search** · Built-in references from [GitHub](https://docs.github.com/en/get-started/using-github/hello-world) and [Slack](https://slack.com/help/articles/206845317-Create-a-Slack-workspace)."
            }
            Self::ProductLedSales => {
                "\n\n**No live search** · Built-in references from [Pocus](https://www.pocus.com/blog/the-definitive-pql-guide-part-1) and [HubSpot](https://knowledge.hubspot.com/scoring/understand-the-lead-scoring-tool)."
            }
            Self::Patterns => "\n\n**No live search** · Treat these ideas as hypotheses.",
        }
    }

    pub(super) fn guidance(self) -> String {
        match self {
            Self::Onboarding => format!("{COMMON} {DESIGN} {ONBOARDING}"),
            Self::ProductLedSales => format!("{COMMON} {SALES}"),
            Self::Patterns => format!("{COMMON} {DESIGN}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn examples_have_distinct_sources_and_next_steps() {
        assert_eq!(
            topic("find me great onboarding flow inspriration"),
            Some(Topic::Onboarding)
        );
        assert_eq!(topic("great PLS triggers"), Some(Topic::ProductLedSales));
        assert_eq!(
            topic("Research product-led sales signals"),
            Some(Topic::ProductLedSales)
        );
        let sales = Topic::ProductLedSales.guidance();
        assert!(
            sales.contains("false positive")
                && sales.contains("pocus.com")
                && sales.contains("hypotheses")
        );
        let flow = Topic::Onboarding.guidance();
        assert!(
            flow.contains("search_flows")
                && flow.contains("docs.github.com")
                && !flow.contains("pocus.com")
        );
    }

    #[test]
    fn market_tools_require_exact_read_only_catalog_entries() {
        let mut job = Job::new("Great PLS triggers".into(), None, None);
        job.plan = Some(Plan {
            lead: specialists::Role::Strategy,
            actions: true,
            reviewer: None,
        });
        let call =
            json!({"server":"exa","tool":"web_search_exa","arguments":{"query":"sales signals"}});
        let mut entry =
            json!({"server":"exa","tool":"web_search_exa","annotations":{"readOnlyHint":true}});
        assert!(job.research_read(&call, std::slice::from_ref(&entry)));
        assert!(!job.research_read(&call, &[]));
        entry["annotations"]["destructiveHint"] = json!(true);
        assert!(!job.research_read(&call, std::slice::from_ref(&entry)));
        let internal = json!({"server":"brainz:notes","tool":"search_notes","arguments":{},"annotations":{"readOnlyHint":true}});
        assert!(!job.research_read(&internal, std::slice::from_ref(&internal)));
        assert!(Topic::ProductLedSales.coverage().contains("No live search"));
    }

    #[test]
    fn public_references_exclude_private_and_write_tools() {
        for (server, tool, expected) in [
            ("mobbin", "search_flows", true),
            ("mobbin", "create_collection", false),
            ("exa", "search", true),
            ("notion", "search", false),
            ("brainz:notes", "search_notes", false),
            ("slack", "slack_search_messages", false),
        ] {
            assert_eq!(allowed(&json!({"server":server,"tool":tool})), expected);
        }
    }
}
