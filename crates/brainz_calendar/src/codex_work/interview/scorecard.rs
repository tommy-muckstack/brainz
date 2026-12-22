use super::{includes, normalized};

const AREAS: [(&str, &str); 4] = [
    (
        "What · Ownership",
        "Which decision was yours, and what did the rest of the team own?",
    ),
    (
        "How · Collaboration",
        "Who saw it differently and how did you work through that?",
    ),
    (
        "Why · Rationale",
        "Which alternative did you rule out, and why?",
    ),
    (
        "Results · Impact",
        "What changed for customers and how did you measure it?",
    ),
];

#[derive(Clone, PartialEq)]
pub(crate) struct Evidence {
    pub speaker: String,
    pub time: String,
    pub excerpt: String,
    pub summary: &'static str,
    specificity: u8,
}

impl Evidence {
    fn retain_best(self, bucket: &mut Vec<Self>) {
        let words = normalized(&self.excerpt);
        if let Some(index) = bucket.iter().position(|previous| {
            let earlier = normalized(&previous.excerpt);
            earlier == words
                || (previous.speaker == self.speaker
                    && (earlier.starts_with(&words) || words.starts_with(&earlier)))
        }) {
            let previous = &bucket[index];
            if (previous.specificity, previous.excerpt.len())
                >= (self.specificity, self.excerpt.len())
            {
                return;
            }
            bucket.remove(index);
        }
        // Preserve the earlier citation on ties so the panel doesn't churn.
        let index = bucket.partition_point(|quote| quote.specificity >= self.specificity);
        bucket.insert(index, self);
        bucket.truncate(2);
        if bucket.first().is_some_and(|best| best.specificity > 1) {
            bucket.retain(|quote| quote.specificity > 0);
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Scorecard {
    evidence: [Vec<Evidence>; 4],
    attributes: Vec<String>,
    measured: bool,
    pub(crate) followups: Vec<Probe>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Probe {
    pub topic: &'static str,
    pub question: String,
    pub time: String,
    pub excerpt: String,
}

impl Scorecard {
    pub(super) fn new(guide: Option<&str>) -> Self {
        let mut draft = Self::default();
        if let Some(line) = guide.into_iter().flat_map(str::lines).find(|line| {
            line.trim_start()
                .to_lowercase()
                .starts_with("attributes rated on a five-point scale")
        }) && let Some((_, labels)) = line.split_once(':')
        {
            draft.attributes = labels
                .split('.')
                .next()
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|name| {
                    !name.is_empty()
                        && name.len() <= 80
                        && name
                            .chars()
                            .all(|c| c.is_alphanumeric() || " -&’'".contains(c))
                })
                .take(16)
                .map(str::to_owned)
                .collect();
        }
        draft
    }

    pub(crate) fn areas(&self) -> impl Iterator<Item = (&'static str, &'static str, &[Evidence])> {
        AREAS
            .into_iter()
            .zip(&self.evidence)
            .map(|((title, gap), lines)| (title, gap, lines.as_slice()))
    }

    pub(crate) fn attributes(&self) -> &[String] {
        &self.attributes
    }

    pub(super) fn draft(&self) -> String {
        let mut text = String::from(
            "Draft for interviewer review · Verify speakers and wording against the recording.\n\n",
        );
        for (title, gap, lines) in self.areas() {
            text.push_str(&format!("## {title}\n\n"));
            if lines.is_empty() {
                text.push_str(&format!("No excerpt yet. {gap}\n"));
            } else {
                for quote in lines {
                    text.push_str(&format!(
                        "> “{}”\n>\n> {} · {}\n\n",
                        quote.excerpt, quote.speaker, quote.time
                    ));
                }
                if let Some(best) = lines.first() {
                    text.push_str(best.summary);
                    text.push('\n');
                }
            }
            text.push('\n');
        }
        text.push_str("## Interviewer ratings\n\n");
        if self.attributes.is_empty() {
            for (title, _) in AREAS {
                text.push_str(&format!("- {title} · [rating]\n"));
            }
        } else {
            for attribute in &self.attributes {
                text.push_str(&format!("- {attribute} · [ ] / 5\n"));
            }
        }
        text.push_str("\n## Interviewer takeaways\n\n- Strengths —\n- Concerns —\n- Follow-ups —\n- Overall assessment —");
        text
    }

    pub(super) fn needs_results(&self) -> bool {
        !self.measured
    }

    #[cfg(test)]
    pub(crate) fn sample() -> Self {
        let mut draft = Self::default();
        draft.caption("**Call · 00:04**  I led the migration.", Some(5));
        draft.caption(
            "**Call · 00:06**  We saw some visual design issues.",
            Some(7),
        );
        draft
    }

    pub(super) fn caption(&mut self, line: &str, now: Option<i64>) -> Option<Probe> {
        let (label, answer) = line.strip_prefix("**")?.split_once("**  ")?;
        let (speaker, time) = label.split_once(" · ")?;
        // Live processing uses the raw channel. At stop the recorder has applied
        // the user's labels to the remote channel, but the mic remains "Me".
        if speaker != "Call"
            && (now.is_some() || matches!(speaker, "Me" | "You" | "") || speaker.contains('*'))
        {
            return None;
        }
        let (minutes, seconds) = time.split_once(':')?;
        let minutes = minutes.parse::<u16>().ok()?;
        let seconds = seconds.parse::<u8>().ok()?;
        let at = i64::from(minutes) * 60 + i64::from(seconds);
        if seconds >= 60 || now.is_some_and(|seconds| at > seconds + 5) {
            return None;
        }
        // Legacy recognition batches up to 48 seconds under the start timestamp.
        let fresh = now.is_some_and(|now| now - at <= 55) && !answer.trim_end().ends_with('?');
        let mut probe = None;
        for sentence in answer
            .split_inclusive(". ")
            .flat_map(|part| part.split_inclusive(['?', '!']))
            .map(str::trim)
        {
            if sentence.ends_with('?') {
                probe = None;
                continue;
            }
            if !sentence.is_empty()
                && let Some(next) = self.answer(speaker, time, sentence)
                && fresh
            {
                self.followups.retain(|prior| prior.topic != next.topic);
                self.followups.insert(0, next.clone());
                self.followups.truncate(3);
                probe = Some(next);
            }
        }
        probe.filter(|next| self.followups.contains(next))
    }

    fn answer(&mut self, speaker: &str, time: &str, sentence: &str) -> Option<Probe> {
        let words = normalized(sentence);
        let has = |terms| includes(&words, terms);
        let owned = has(
            "i owned|i led|i built|i decided|i chose|i designed|i managed|i shipped|i ran|i drove|i launched|i wrote|i made the call|i proposed|i took ownership|i created|i started|i changed|i personally|my role|my responsibility|my decision|i was responsible for|i was accountable for|my part|i was in charge|i spearheaded|i initiated|i delivered|i implemented|i prioritized|i scoped",
        );
        let team = has("we|our team|my team|the team")
            && has(
                "shipped|built|delivered|launched|decided|released|designed|owned|rolled out|implemented|led|ran|created|put together|went live|came up with|made|put out|introduced|migrated|took over|reworked|revamped|redesigned",
            );
        let conflict = has(
            "disagreed|pushback|pushed back|conflict|opposed|skeptical|resistance|wasn t convinced|didn t agree|not on board|hard sell|different opinions",
        );
        let collaboration = conflict
            || has(
                "worked with|aligned|collaborated|partnered|negotiated|convinced|stakeholders|paired with|brought together",
            );
        let rationale = has(
            "because|so that|the reason|instead of|rather than|in order to|tradeoff|trade off|prioritized over|the goal was|the rationale|our hypothesis|the constraint",
        );
        let setback = has(
            "failed|didn t work|missed our|fell short|mistake|went wrong|backfired|did not work",
        );
        let discovery = has(
            "customer feedback|user feedback|talked to customers|customer interviews|user interviews|talked to users|spoke to users|spoke with customers|heard from customers|interviewed users|interviewed customers|customers told us",
        );
        let uncertainty = has(
            "ambiguous|unclear|uncertainty|limited data|without data|no data|not enough data|didn t have data|didn t know|wasn t sure",
        );
        let outcome = has(
            "grew|increased|decreased|dropped|improved|reduced|doubled|tripled|saved|lift|cut|went up|went down|rose|fell|moved from|went from|resulted|impact|outcome|successful|worked well|exceeded",
        );
        let number = sentence.contains('%')
            || has("percent|percentage points|doubled|tripled|halved")
            || (sentence.chars().any(|c| c.is_ascii_digit())
                && has("from|by|to|minutes|hours|days|users|customers|dollars"));
        let measured = number
            && (outcome
                || has(
                    "conversion|retention|revenue|activation|churn|adoption|engagement|satisfaction|metric|time saved",
                ));
        let decision = has("i chose|i decided|i made the call|i prioritized|my decision");
        let alternatives = has("instead of|rather than|tradeoff|trade off|prioritized over");
        let resolution = has("resolved|agreed on|compromised");
        let baseline = has("went from|moved from|baseline") || (has("from") && has("to"));
        let detail = u8::from(words.split_whitespace().count() >= 7);
        let signals = [
            (
                owned,
                u8::from(decision) + u8::from(rationale) + u8::from(measured),
                if decision && rationale {
                    "The speaker explained a decision and why they made it. Check who else shaped the choice."
                } else if measured {
                    "The speaker connected their work to a measured result. Check how much of the change came from their work."
                } else if rationale {
                    "The speaker described their own work and the reasoning behind it. Clarify where the team took over."
                } else if team {
                    "The example covers individual and team work. Clarify who made the final call."
                } else {
                    "The speaker described their own contribution. Ask which decisions they owned."
                },
            ),
            (
                collaboration || discovery,
                u8::from(conflict) + u8::from(resolution) + u8::from(discovery || measured),
                if conflict && resolution {
                    "The speaker described a disagreement and its resolution. Ask what changed in the plan."
                } else if conflict {
                    "The example raises a disagreement. Ask how the team worked through it."
                } else if discovery {
                    "The speaker cited customer input. Ask which decision changed as a result."
                } else {
                    "The speaker described working with others. Ask what each person contributed."
                },
            ),
            (
                rationale || uncertainty,
                u8::from(owned) + u8::from(alternatives) + u8::from(uncertainty && rationale),
                if alternatives {
                    "The speaker mentioned a trade-off. Ask what the team gave up and why."
                } else if uncertainty {
                    "The example involves uncertainty. Ask how the team checked its assumptions."
                } else if decision {
                    "The speaker gave a reason for the choice. Ask which alternative came closest."
                } else {
                    "The speaker gave context for the work. Ask what would have changed the decision."
                },
            ),
            (
                outcome || measured || setback,
                2 * u8::from(measured) + u8::from(measured && baseline) + u8::from(setback),
                if measured && baseline {
                    "The speaker cited a measured change with a comparison point. Check the time period and attribution."
                } else if measured {
                    "The speaker cited a metric. Check its starting value and the period measured."
                } else if setback {
                    "The speaker described a setback. Ask what changed on the next attempt."
                } else {
                    "The speaker discussed an outcome. Ask for a before-and-after comparison."
                },
            ),
        ];
        for (bucket, (relevant, weight, summary)) in self.evidence.iter_mut().zip(signals) {
            if !relevant {
                continue;
            }
            let mut excerpt = sentence.chars().take(220).collect::<String>();
            if excerpt.len() < sentence.len() {
                excerpt.push('…');
            }
            Evidence {
                speaker: speaker.to_owned(),
                time: time.to_owned(),
                excerpt,
                summary,
                specificity: weight + detail,
            }
            .retain_best(bucket);
        }
        self.measured |= measured;
        let isolated = has("control group|holdout|a b test|randomized|isolated|control cohort");
        let learned = has("learned|next time|in hindsight|lesson was|would do differently");
        let changed = has("changed|reversed|reconsidered|surprised|pivoted|scrapped");
        let validated = has("tested|validated|experiment|pilot|ran a test");
        let benchmark = has("baseline|started at|doubled|tripled|halved")
            || (number && (baseline || has("previously|before")));
        let design = has(
            "design quality|visual design|visual craft|design craft|paper cuts|papercuts|quality bar|polish|visual hierarchy|design feedback|design critique",
        );
        let coaching = has(
            "built a team|grew the team|managed a team|managed designers|direct reports|coached|mentored|hiring designers|hired a team|leadership span|managed a group",
        );
        let ai = has("ai|artificial intelligence|llm|generative model|machine learning|copilot");
        let risk = has("risk|risks|risky|downside|high stakes|reputational damage");
        let checked = has("guardrails|safeguard|rollback|rolled back|safety net|kill switch");
        let example = has("for example|for instance|one example|specifically|we changed|i changed");
        let coaching_result = has("promoted|grew into|improved their");
        let quality_signal = has(
            "false positives|accuracy|evals|error rate|failure rate|human review|human in the loop",
        );
        let cost = has("gave up|sacrificed|downside|deprioritized");
        self.followups.retain(|prior| !match prior.topic {
            "Ownership" => owned,
            "Baseline" => benchmark,
            "Attribution" => isolated,
            "Impact" => measured,
            "Disagreement" => resolution,
            "Learning" => learned,
            "Customer insight" => changed,
            "Uncertainty" => validated,
            "Trade-offs" => alternatives || rationale,
            "Collaboration" => collaboration,
            "Design craft" => design && example,
            "AI quality" => quality_signal,
            "Trade-off cost" => cost,
            "Coaching" => coaching_result,
            "Risk" => checked,
            _ => false,
        });
        let (topic, question) = if setback && !learned {
            (
                "Learning",
                "What was the first signal that should have changed your plan?",
            )
        } else if conflict && !resolution {
            (
                "Disagreement",
                "What evidence from the person who disagreed came closest to changing your mind?",
            )
        } else if measured && !benchmark {
            (
                "Baseline",
                "What was the starting value for that same group of customers?",
            )
        } else if measured && !isolated {
            (
                "Attribution",
                "How did you rule out other explanations for that change?",
            )
        } else if discovery && !changed {
            (
                "Customer insight",
                "What did a customer say that changed the direction of the work?",
            )
        } else if coaching && !coaching_result {
            (
                "Coaching",
                "Can you walk me through one person’s work before and after your coaching?",
            )
        } else if design && !example {
            (
                "Design craft",
                "Which specific design detail changed how a customer completed the task?",
            )
        } else if ai && !quality_signal {
            (
                "AI quality",
                "What real failure case changed where you draw the line between AI and human review?",
            )
        } else if risk && !checked {
            (
                "Risk",
                "What would you need to see in the first week to reverse that decision?",
            )
        } else if team && !owned {
            (
                "Ownership",
                "Which decision would have gone differently if you hadn’t been on the team?",
            )
        } else if uncertainty && !validated {
            (
                "Uncertainty",
                "How did you test the assumption you were least sure about?",
            )
        } else if alternatives && !cost {
            (
                "Trade-off cost",
                "Which cost of that choice became clear only after you committed to it?",
            )
        } else if outcome && !measured {
            (
                "Impact",
                "What changed for customers that you could actually measure?",
            )
        } else if owned && !rationale && !measured {
            ("Trade-offs", AREAS[2].1)
        } else if owned && !measured {
            ("Impact", AREAS[3].1)
        } else if rationale && !collaboration && !owned && !measured {
            ("Collaboration", AREAS[1].1)
        } else {
            return None;
        };
        let question = if matches!(topic, "Baseline" | "Attribution") {
            let metric = [
                "conversion",
                "retention",
                "activation",
                "churn",
                "revenue",
                "adoption",
                "engagement",
                "satisfaction",
            ]
            .into_iter()
            .find(|metric| has(metric));
            let percent = sentence
                .split_whitespace()
                .map(|word| word.trim_end_matches(['.', ',', '!', ';']))
                .find(|word| {
                    word.strip_suffix('%')
                        .is_some_and(|value| value.parse::<f64>().is_ok_and(f64::is_finite))
                });
            match (topic, metric, percent) {
                ("Baseline", Some(metric), Some(change)) if has("by") => {
                    format!(
                        "What did you compare against to measure that {change} change in {metric}?"
                    )
                }
                ("Baseline", Some(metric), _) => {
                    format!("What was {metric} for that same group before the change?")
                }
                (_, Some(metric), _) => {
                    format!(
                        "What comparison convinced you the change in {metric} came from your work?"
                    )
                }
                _ => question.to_owned(),
            }
        } else {
            question.to_owned()
        };
        let mut excerpt = sentence.chars().take(140).collect::<String>();
        if excerpt.len() < sentence.len() {
            excerpt.push('…');
        }
        Some(Probe {
            topic,
            question,
            time: time.to_owned(),
            excerpt,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{super::Coach, *};

    #[test]
    fn live_evidence_matches_saved_draft_and_excludes_questions_and_microphone() {
        let guide = "### Scorecard\nAttributes rated on a five-point scale (low to high): Focus, Craft. Private notes.";
        let mut live = Coach::new(2700, Some(guide));
        let mut transcript = String::from(
            "# Meeting transcript\n\n**Me · 00:03**  I designed the old dashboard.\n\n**Call · 00:10**  How much revenue did you say it saved?\n\n**Call · 00:30**  I built a pilot",
        );
        live.observe(&transcript, 32);
        assert!(live.scorecard.areas().all(|(_, _, lines)| lines.is_empty()));
        transcript.push_str(" because customers waited too long.\n\n**Call · 00:43**  I partnered with support and reduced the wait by 20%.\n\n");
        live.observe(&transcript, 45);
        let draft = live.scorecard.draft();
        live.observe(&transcript, 47);
        assert!(live.scorecard.areas().all(|(_, _, lines)| lines.len() == 1));
        let saved = Coach::new(2700, Some(guide));
        let final_text = format!(
            "# Meeting\n\n## My notes\n\n**Call · 00:01**  I launched a dashboard.\n\n{transcript}"
        );
        assert_eq!(draft, saved.finish(&final_text));
        let named =
            Coach::new(2700, Some(guide)).finish(&final_text.replace("**Call ·", "**Ada ·"));
        assert!(named.contains("Ada · 00:43") && !named.contains("dashboard"));
        assert!(draft.contains("Call · 00:43") && draft.contains("20%"));
        assert!(draft.contains("Focus · [ ] / 5") && draft.contains("Craft · [ ] / 5"));
        assert!(
            !draft.contains("Private notes")
                && !draft.contains("dashboard")
                && !draft.contains("revenue")
        );
    }

    #[test]
    fn followups_track_the_latest_answer_and_skip_repeats_and_covered_results() {
        let mut coach = Coach::new(2700, None);
        assert!(coach.due(10).is_some());
        let mut text = String::from("**Call · 00:32**  We shipped it.\n\n");
        coach.observe(&text, 34);
        assert!(
            coach
                .due(34)
                .expect("ownership")
                .title
                .ends_with("Ownership")
        );
        text.push_str("**Call · 00:55**  We had some pushback.\n\n");
        coach.observe(&text, 57);
        assert!(coach.due(57).is_none());
        assert!(coach.due(110).is_none());
        text.push_str("**Call · 02:00**  Our team launched a new flow.\n\n");
        coach.observe(&text, 121);
        assert!(coach.due(121).is_none());
        text.push_str("**Call · 02:12**  Conversion went from 20% to 27%.\n\n");
        coach.observe(&text, 135);
        assert!(
            coach
                .due(135)
                .expect("cause")
                .title
                .ends_with("Attribution")
        );
        assert!(coach.due(1350).is_none());
        assert!(coach.due(1800).is_none());
    }

    #[test]
    fn long_calls_bound_evidence_and_avoid_repeating_covered_questions() {
        let mut coach = Coach::new(7200, None);
        let mut text = String::new();
        for (minute, answer) in [
            (1, "We shipped the update."),
            (3, "I led the migration."),
            (5, "I built a prototype because we had limited data."),
            (7, "I designed the experiment and talked to users."),
            (9, "I proposed a new solution but the team disagreed."),
            (11, "I launched the pilot and it failed."),
            (13, "Retention increased by 15 percent."),
        ] {
            text.push_str(&format!("**Call · {minute:02}:00**  {answer}\n\n"));
            let now = minute * 60 + 5;
            coach.observe(&text, now);
            assert_eq!(coach.due(now).is_some(), minute < 13);
        }
        assert_eq!(coach.scorecard.followups.len(), 3);
        assert_eq!(coach.scorecard.followups[0].topic, "Baseline");
        let draft = coach.scorecard.draft();
        assert!(draft.contains("15 percent"));
        assert!(
            coach
                .scorecard
                .areas()
                .all(|(_, _, lines)| lines.len() <= 3)
        );
        assert!(
            draft.contains("I proposed a new solution") && draft.contains("I launched the pilot")
        );
        assert!(
            !coach.scorecard.evidence[0]
                .iter()
                .any(|quote| quote.excerpt.contains("migration"))
        );
        assert!(
            Coach::new(600, None)
                .finish("## My notes\n\n**Call · 00:01**  I launched a dashboard.\n\n")
                .contains("No excerpt yet.")
        );
    }

    #[test]
    fn stronger_evidence_replaces_filler_and_updates_the_summary() {
        let mut draft = Scorecard::default();
        draft.answer("Call", "00:10", "It improved.");
        draft.answer("Call", "00:20", "It improved!");
        assert_eq!(draft.evidence[3].len(), 1);
        draft.answer("Call", "00:30", "Retention increased by 15 percent.");
        draft.answer("Call", "00:40", "Conversion went from 20% to 27%.");
        draft.answer("Call", "00:50", "It worked well.");
        let saved = draft.draft();
        assert!(saved.contains("> “Conversion went from 20% to 27%.”"));
        assert!(saved.contains("comparison point") && saved.contains("15 percent"));
        assert!(!saved.contains("It improved") && !saved.contains("It worked well"));
        assert_eq!(draft.evidence[3][0].time, "00:40");
    }

    #[test]
    fn brief_keeps_open_questions_during_cooldown_and_retires_answered_ones() {
        let mut coach = Coach::new(2700, None);
        assert!(coach.due(10).is_some());
        let mut text = String::from("**Call · 00:14**  We rolled out a new flow. Yeah.\n\n");
        coach.observe(&text, 16);
        assert_eq!(coach.scorecard.followups[0].topic, "Ownership");
        assert!(coach.due(16).is_none());
        text.push_str("**Call · 00:17**  I designed that flow.\n\n");
        coach.observe(&text, 18);
        assert_eq!(coach.scorecard.followups.len(), 1);
        assert_eq!(coach.scorecard.followups[0].topic, "Trade-offs");
        text.push_str("**Call · 00:20**  Conversion increased by 15%.\n\n");
        coach.observe(&text, 21);
        let probe = &coach.scorecard.followups[0];
        assert!(probe.question.contains("conversion"));
        assert_eq!(probe.time, "00:20");
        assert_eq!(probe.excerpt, "Conversion increased by 15%.");
        text.push_str("**Call · 00:22**  We started at 12%.\n\n");
        coach.observe(&text, 23);
        assert_eq!(coach.scorecard.followups.len(), 1);
        assert_eq!(coach.scorecard.followups[0].topic, "Trade-offs");
        assert!(coach.due(31).is_none());
    }

    #[test]
    fn a_short_continuation_does_not_erase_a_fresh_probe_or_extend_its_lifetime() {
        for (now, expected) in [(42, true), (59, false)] {
            let mut coach = Coach::new(600, None);
            assert!(coach.due(10).is_some());
            let mut text = String::from("**Call · 00:40**  There was some pushback.\n\n");
            coach.observe(&text, 40);
            text.push_str("**Call · 00:41**  It was complicated.\n\n");
            coach.observe(&text, now);
            assert_eq!(coach.due(now).is_some(), expected);
        }
    }

    #[test]
    fn prompts_are_specific_and_superseded_by_new_turns() {
        for (answer, topic) in [
            ("I led the migration.", "Trade-offs"),
            ("We disagreed over the deadline.", "Disagreement"),
            ("The visual craft needs work.", "Design craft"),
            ("I built a team of designers.", "Coaching"),
            ("I developed AI features.", "AI quality"),
            ("Consumer apps are high risk.", "Risk"),
            ("We shipped this instead of a redesign.", "Ownership"),
            (
                "I chose a pilot instead of a full launch.",
                "Trade-off cost",
            ),
            ("The launch failed.", "Learning"),
            ("We talked to users.", "Customer insight"),
            ("We had limited data.", "Uncertainty"),
            ("We saw a huge lift.", "Impact"),
            ("Retention increased by 15 percent.", "Baseline"),
            ("I chose the pilot because of cost.", "Impact"),
        ] {
            let mut draft = Scorecard::default();
            assert_eq!(
                draft.answer("Call", "00:32", answer).expect("probe").topic,
                topic
            );
        }
        let mut coach = Coach::new(600, None);
        assert!(coach.due(10).is_some());
        let mut transcript = String::from("**Call · 00:40**  We shipped it.\n\n");
        coach.observe(&transcript, 41);
        transcript.push_str("**Me · 00:42**  What did you own?\n\n");
        coach.observe(&transcript, 43);
        assert!(coach.due(43).is_none());
        assert!(
            coach
                .scorecard
                .caption("**Call · 00:40**  We shipped it.", Some(110))
                .is_none()
        );
    }
}
