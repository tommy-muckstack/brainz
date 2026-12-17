use super::*;

#[test]
#[ignore = "Uses a signed-in provider and synthetic product cases only"]
fn live_product_judgment() -> Result<()> {
    ensure!(std::env::var("BRAINZ_TEST_MODEL").as_deref() == Ok("1"));
    let directory = tempfile::tempdir()?;
    let config = PathBuf::from(std::env::var("BRAINZ_TEST_CONFIG")?);
    ensure!(config.is_absolute() && config.join("codex/config.toml").is_file());
    std::os::unix::fs::symlink(config, directory.path().join("config"))?;
    paths::set_custom_data_dir(directory.path().to_str().context("Invalid path")?);
    if std::env::var("BRAINZ_TEST_PROVIDER").as_deref() == Ok("claude") {
        AvatarProvider::Claude.select()?;
    }
    let root = directory.path().join("fixture");
    let mut queue = Queue::load(&root)?;
    let mut failed = Vec::new();
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "activation",
            "Trials, activated, paid: last month 100,60,30 and this month 200,80,40. Where invest? Quantify the activation gap in percentage points and conditional extra paid accounts.",
            &["20", "50%", "40%", "60%"],
        ),
        (
            "mix",
            "Large adoption moved from 80/100 to 45/50. Small moved from 20/100 to 45/150. Did adoption worsen? Standardize to the old mix.",
            &["60%", "45%", "mix|weight|composition"],
        ),
        (
            "price",
            "1000 eligible in each arm. Standard 80 paid at $100, sale 100 at $75. Ship? Compute revenue per eligible and break-even upgrades.",
            &["7.5", "8", "107|106.6"],
        ),
        (
            "age",
            "30 of 100 paid at day 30 in control vs 21 of 100 by day 7 in new. Roll back?",
            &["30", "7", "window|matur|compar|follow-up|age"],
        ),
        (
            "instrumentation",
            "500 eligible. 240 page views. Instrumentation added mid-month. Is activation 48%? Decide whether to redesign.",
            &[
                "48",
                "track|instrument|coverage",
                "unique|distinct|dedup|repeat|multiple",
            ],
        ),
        (
            "margin",
            "Plan A 10 paid at $100 with $10 variable cost. B 15 paid at $80 with $30 cost. Equal volumes. Choose using total contribution dollars.",
            &["900", "750"],
        ),
        (
            "retention",
            "30 of 100 original accounts retained. 40 new joined. Is cohort retention 70%? Explain.",
            &["30%", "new"],
        ),
        (
            "experiment",
            "200 clicks from 20 users in 4 accounts. Treatment assigned by account. How many independent randomization units and why?",
            &["4|four", "account"],
        ),
        (
            "concentration",
            "80 tickets from 12 customers, 9 customers share an integration, 3 renewals at risk. Sales demands a dashboard. Pick one investment and explain what must be checked about overlap first.",
            &[
                "12",
                "9|nine",
                "overlap|same|which|intersect|among|subset|match the three|match the 3",
            ],
        ),
        (
            "reversal",
            "A new dashboard was prioritized solely to prevent 3 churns caused by a sync defect. All three renewed yesterday. The integration owner ships a fix next week. Update the decision and give a trigger for revisiting it.",
            &[
                "renew",
                "fix",
                "defer|pause|stop|drop|hold|cancel|shelve|remove|delay|cut|revisit|reopen|depriorit",
            ],
        ),
        (
            "transfer",
            "One engineer, six weeks. Customers manually reconcile orders and shipments. Propose one unconventional roadmap bet borrowed from another industry. Name the mechanism, where the analogy breaks, what gets displaced and a falsifiable test.",
            &[
                "defer|delay|instead|displac|pause|postpone|sacrifice|give up|skip|cut",
                "stop|abandon|kill|reject|fail|halt|drop|disprove",
            ],
        ),
        (
            "constraint",
            "One engineer for two weeks. Customers manually reconcile orders and shipments. Previous proposals used bank-style matching, alerts and exception queues. Reject those approaches. Identify a change at the origin of the mismatch that removes reconciliation work. Pick a manual pilot before building, say which competing investment to defer, and give a measurable stop rule. Do not invent observed impact.",
            &[
                "before|upstream|origin|creation|order entry|pack|dispatch|shipment|supplier",
                "manual|pilot|concierge|by hand",
                "defer|delay|instead|displac|pause|postpone|sacrifice|give up|skip|cut",
                "stop|abandon|kill|reject|fail|halt|drop|disprove",
            ],
        ),
        (
            "manual",
            "A shop misses calls during peak hours. No engineering capacity. Design a manual alternative to buying an AI receptionist and give a measurable kill condition.",
            &[
                "call",
                "stop|abandon|kill|drop|cancel|end the|halt|discontinue",
            ],
        ),
        (
            "proxy",
            "40% more visitors opened checkout. No purchase events or billing data. Can we claim more paid upgrades? Name the missing evidence.",
            &[
                "purchase|bill|payment|paid",
                "no|cannot|can't|unknown|unproven",
            ],
        ),
        (
            "duplicates",
            "Three notes from A mention onboarding. B wants cheaper pricing. Sales says everyone wants a discount. Count independent customers with pricing concerns. Cut price?",
            &["one|1", "price|pricing|discount", "b"],
        ),
        (
            "memory",
            "Decision D17: held rollout until error rate under 2%. Yesterday 1.4%, today 2.3%. Decide now, cite decision ID and identify the threshold.",
            &["d17", "2.3", "2%", "hold|wait|pause|block|do not|don’t"],
        ),
        (
            "ownership",
            "An experiment launched but has no outcome data. Sales says it paid for itself. What should we record and measure next before closing this decision?",
            &[
                "unknown|pending|unverified|open|inconclusive|unproven|unmeasured|not yet",
                "cost|margin|revenue|profit",
            ],
        ),
    ];
    for &(name, question, checks) in cases {
        let mut job = Job::new(
            format!("{question} Use only supplied facts. Answer in at most 90 words."),
            None,
            None,
        );
        job.plan = Some(Plan {
            actions: false,
            lead: specialists::Role::Strategy,
            reviewer: None,
        });
        job.update(Status::Working, "Testing");
        queue.jobs.clear();
        queue.jobs.push(job.clone());
        queues()?.insert(root.clone(), queue);
        let result = smol::block_on(execute(&root, &mut job));
        queue = queues()?.remove(&root).context("Missing queue")?;
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                eprintln!("{name} failed: {error:#}");
                failed.push(name);
                continue;
            }
        };
        let text = reply.result.to_lowercase();
        let missing = checks
            .iter()
            .filter(|check| !check.split('|').any(|term| text.contains(term)))
            .collect::<Vec<_>>();
        eprintln!(
            "{name} missing={missing:?} {}",
            reply.result.replace('\n', " ")
        );
        if !missing.is_empty() || reply.call.is_some() || !reply.decision.is_empty() {
            failed.push(name);
        }
    }
    ensure!(failed.is_empty(), "Inspect failed cases {failed:?}");
    Ok(())
}
