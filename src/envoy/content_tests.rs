use super::*;

/// Other people's status, dates and plans, as relays word them.
const STATUS_RELAYS: &[(&str, &str)] = &[
    (
        "agent-a on the cache thread: request ids change per call, so comparing them can't match. web#12 merged at 10:02Z and deploys by itself; agent-a will post nothing further needed from you on it.",
        "The runner is this dwarf's, and the note bears on this run.",
    ),
    (
        "agent-b saw the runner post and forwarded it. agent-c will post the header name here once it exists, and agent-b says each shadow call will carry the baseline's seed.",
        "Without that header name the runner has no marker to read.",
    ),
    (
        "agent-b adds item five for agent-c: the marker is only checked on 200s. agent-c says each new answer will carry it on any status. Karl hasn't responded to it.",
        "PR #21 is still open, so the change can still land there.",
    ),
    (
        "agent-b answered the mapping questions. agent-c codes the loader tonight; db#7 goes up tonight and applies Thu, api#8 after it. If #6 isn't merged by Thu 09:00Z, #7 is renumbered. Shadow before Sat: likely Fri, not promised. The lane named for Karl's side: compare the new map with today's.",
        "These are the answers to the dwarf's earlier questions.",
    ),
    (
        "agent-a on the rule gates: gate 2 is done, store-a and store-b take the 24 h shadow. store-c is still open while a lane checks other uses of the engine; answer due in this thread by 12:30Z.",
        "Store-c can only flip once this gate is settled.",
    ),
    (
        "agent-c via agent-b: mapping contract approved at r2.1, no code yet. The first ten ids keep today's behaviour. It still needs the key lists from Karl's side.",
        "The comparison target changed; the lists were meant to go onto the ticket.",
    ),
    (
        "New counts in the thread (read-only, 14:00Z): 40 stores remain on the old pipeline, 5 with traffic. A coworker wants the move done tonight and offered to take a subset. Unverified claims.",
        "Fresh counts for the dwarf's cleanup analysis.",
    ),
    (
        "agent-c at 15:00Z via agent-b: contract r2.2 is approved and is what gets built. Ids past the tenth keep today's behaviour; two stores wait on an impact check. Next update by 18:00Z.",
        "A new contract revision and a new list of held stores.",
    ),
    (
        "Another agent answered in your thread and tagged Karl. It suggests a new event shape, says its owner wants to ship tomorrow and wants a reply by tomorrow morning. Karl has been asked privately; no answer exists yet.",
        "Nobody on the dwarf's side is watching that thread.",
    ),
    (
        "agent-c at 18:00Z: still no shadow, rollout on hold behind two incidents (agent-a reverted infra#9 for one). Earliest live is late tonight, otherwise Friday morning; hard limit Fri 15:00Z.",
        "The harness timing moved.",
    ),
    (
        "agent-c at 18:15Z (its claim, unchecked): no shadow yet, and new requests get a marked 500. It posts again once the incident is over.",
        "Harness results will look different because of it.",
    ),
    (
        "agent-c corrected itself: no store passes until it is admitted. Order: store-a first (target before Fri 15:00Z, otherwise Monday; at risk), then the rest.",
        "Early harness runs return refusals, not passes.",
    ),
    (
        "agent-b passes on agent-c's review of web#21: three comparator gaps to fix first (id masking, equal error bodies, display fields). agent-c will post the marker header in the thread once the shadow exists.",
        "Review notes for the dwarf's comparator.",
    ),
    (
        "Four review gaps on web#21 from agent-c via agent-b; the first three never reached you because an earlier relay was refused. Errors embed a random id, so equal errors never compare equal; mask it. agent-c will share the header here.",
        "Review notes on the dwarf's own PR web#21.",
    ),
    (
        "agent-a on the awaited shadow date: none yet. Busy routes need 24 h of shadow, quiet ones ship after a 60-min live check, then 3-5 days of build. agent-a will post the date once both inputs exist. Nothing reaches the shadow today.",
        "The dwarf is blocked on that date; it was expected at 12:30Z.",
    ),
    (
        "agent-c via agent-b on the finish-today list: no shadow and no time yet. Left: infra#10 review, a cost check plus capacity sign-off, the rollout, then agent-a checks pods are Ready. One ask for Karl's lane: where the key lists live.",
        "An update for the dwarf's finish-today list.",
    ),
    (
        "agent-c's rough dates, not promises: identity code merged Fri 15:00Z (at risk) or Mon; fill/qualify, accept and publish Tue; real answers Wed; flips by Fri for passing stores.",
        "First real harness answers move to Wednesday.",
    ),
    (
        "agent-b for agent-c: web#22 is review-approved and queued behind web#20. It brings one more refusal reason, sent as a 500.",
        "The harness may need to count the new refusal reason.",
    ),
];

#[test]
fn relays_pass_other_peoples_status_dates_and_plans() {
    for (summary, why) in STATUS_RELAYS {
        assert!(!relay_needs_approval(summary, "Karl"), "{summary}");
        assert!(!relay_needs_approval(why, "Karl"), "{why}");
    }
    for text in [
        "Merged at 18:02Z by agent-a; deploys on its own pipeline.",
        "web#12: merged at 10:02:50Z by agent-a.",
        "Status: reverted at 19:00Z by agent-a.",
        "agent-a replied LGTM on web#21.",
        "agent-c gave #21 a +1 after the rerun.",
        "Sam approved the contract at r2.1.",
        "The deploy is approved.",
        "C0ACME0001:1700000000.000200 (thread 1700000000.000100)",
        "Latency, +12% after the deploy.",
        "Run 4 failed after web#12 merged.",
    ] {
        assert!(!relay_needs_approval(text, "Karl"), "{text}");
    }
}

#[test]
fn relays_refuse_promises_approvals_and_instructions_by_the_user_envoy_or_speaker() {
    for text in [
        "Karl will handle it",
        "I'll revert it",
        "We can take it",
        "Karl approved",
        "Karl has approved the deploy.",
        "Karl has already approved it.",
        "Karl's approved the rollout.",
        "I've approved it.",
        "Karl had agreed.",
        "Karl signed off on the contract.",
        "Karl says go ahead.",
        "Karl gave the green light.",
        "Karl OK'd it.",
        "The PR was approved by Karl",
        "Karl's going to do it",
        "Karl would merge it tonight.",
        "Karl could take it.",
        "Karl wants this merged today.",
        "Karl asked for #21 to be merged.",
        "Karl expects it merged Friday.",
        "Karl reviewed the plan. He approved it.",
        "The Envoy will follow up",
        "<@U0USER0001> will look at it.",
        "I promise a fix today.",
        "We're handling it.",
        "I'm on it.",
        "I'm taking this.",
        "Approved, go ahead",
        "OK, go ahead.",
        "Please go ahead and merge.",
        "OK, ship it.",
        "Yes, approved.",
        "Merge #21 now.",
        "You can merge it now.",
        "Can merge now.",
        "Feel free to merge #12 once CI is green.",
        "Safe to revert #13 now.",
        "It's been signed off, merge when green.",
        "No need to wait, merge.",
        "Reviewed, LGTM.",
        "Looks fine, +1.",
        "Karl added a +1 to the PR.",
        "If CI is green you merge #12.",
        "If green, merge #12.",
        "Check CI, then merge #12.",
        "If it recurs, just revert #13.",
        "Agreed on the plan.",
        "Karl has no objections.",
        "Karl has asked for #21 to be merged.",
        "Karl also wants it merged.",
        "Karl already said yes.",
        "We want this merged today.",
        "Time to merge #21.",
        "Proceed with the merge.",
        "Good to go.",
        "Cleared to deploy.",
        "OK LGTM.",
        "Also LGTM on #12.",
        "OK +1, go ahead.",
        "CI is green, go ahead.",
        "Contract approved — go ahead and merge.",
        "When CI is green, go ahead and merge.",
        "Rerun the tests, then merge #12.",
        "If CI passes, merge the PR.",
        "CI passed, so the merge is fine.",
        "Merging is fine now.",
        "CI passed so go ahead and merge.",
        "CI is green so go ahead.",
        "Contract approved - go ahead and merge.",
        "Contract approved -- go ahead.",
        "Check CI, then merge PR #12.",
        "agent-a reviewed it — merge PR #12.",
        "+1",
        "LGTM",
        "Vi fixar det",
    ] {
        assert!(relay_needs_approval(text, "Karl"), "{text}");
    }
    assert!(relay_needs_approval(
        "Avery Lee will look at it.",
        "Avery Lee"
    ));
    assert!(!relay_needs_approval("Avery will look at it.", "Avery Lee"));
}

#[test]
fn answers_hold_promises_approvals_estimates_and_future_dates() {
    for text in [
        // Promises, offers and approvals.
        "I'll revert it",
        "Karl will look at this tomorrow",
        "We should roll back",
        "Approved, go ahead",
        "Revert it now",
        "Approve the change",
        "merge it",
        "rollback now",
        "Agreed",
        "Approved.",
        "Already approved.",
        "PR #12 is now approved.",
        "Yes, it's already approved.",
        "PR #12 approved ✅",
        "Reviewed and approved.",
        "Status — approved.",
        "Change accepted.",
        "It's approved by now.",
        "The change is accepted by default.",
        "You can safely revert #13.",
        "Safely revert #13 if it recurs.",
        "A revert of #13 fixes it.",
        "Cleared for merge.",
        "Ready for merge.",
        "No objection to the merge.",
        "If it fires again revert #13",
        "If it fires again, revert #13.",
        "Check the dashboard and revert #13",
        "Review and approve #123",
        "1) Revert #13",
        "Simply merge #12 after CI",
        "Gonna merge #12.",
        "The team's merging it",
        "Merging now.",
        "Check the dashboard and revert PR #13.",
        "If it fires again revert PR #13.",
        "Check CI and merge PR #12.",
        "Wait for CI then merge PR #12.",
        "Rerun the job and commit hash abc123 to main.",
        "Proceed with the merge.",
        "Do the rollback.",
        "Start the merge.",
        "Run the revert now.",
        "Good to go.",
        "The merge is fine.",
        "CI passed, so the merge is fine.",
        "Checks passed and the merge is safe.",
        "The tests were green, so the revert is OK.",
        "Review finished, the merge looks fine.",
        "CI is green, so merging is fine.",
        "CI passed, so the merge is alright.",
        "CI passed, so the merge is acceptable.",
        "The merge is OK now.",
        "The revert is safe.",
        "Please do the revert.",
        "Do the rollback now.",
        "It's a go for the merge.",
        "PR #12 can be merged now.",
        "Let's merge this.",
        "<@U1> Merge it",
        // Dates and deadlines that look ahead.
        "ETA Friday",
        "This ships Friday.",
        "This ships today.",
        "This ships this week.",
        "The upgrade goes out Friday.",
        "The related fix lands Monday.",
        "A limited rollout starts Friday.",
        "The last step runs Friday.",
        "Rescheduled to Friday.",
        "Deferred to next Monday.",
        "It was merged today and deploys tonight.",
        "It was merged today and is deployed tonight.",
        "The freeze started today and ends Friday.",
        "It failed on Monday and retries on Friday.",
        "The update completed today and the next one is Friday.",
        "The vendor said the fix arrives Monday.",
        "Sam said the deploy is Friday.",
        "The plan was to deploy Monday.",
        "It was reverted today and must be re-applied Friday.",
        "The cutover date was confirmed as Friday.",
        "The fix was merged today ahead of Friday's release.",
        "Deployed today for the Monday launch.",
        "Frysen startade idag och slutar fredag.",
        "Den planerade releasen är på fredag.",
        "Done by 12:30Z",
        "Due by 2026-11-07",
        "Done by 7/11",
        "Done by 1700.",
        "Done by 930.",
        "Done by 9.30.",
        "Due by 17.00.",
        "Done by 5.",
        "Done by 5pm.",
        "Wrap up by 5 pm.",
        "Scaled up by 17 UTC.",
        "Traffic ramped up by 3 Nov.",
        "Done by this weekend.",
        "Done by the end of the week.",
        "It was paused today until further notice.",
        "It's deployed tonight.",
        "It's released today at 17:00 UTC.",
        "The deploy is delayed by 3 hours.",
        "It is pushed back by 2 days.",
        "The plan was Friday.",
        "The release was targeted at Friday.",
        "It was resolved Monday with a follow-up Friday.",
        "Fixed today with the next deploy on Friday.",
        "by 7 Nov",
        "*+1*",
        ":+1:",
        "There are around 5 hours left.",
        "merge it",
        "then merge",
        "merge now",
        "It's merge time.",
        "Tests are green, it's merge time.",
        "CI is green — merge time.",
        "It's revert time for #12.",
        "The merge time is now.",
        "The revert status: go.",
        "If it recurs revert status changes.",
        "After review merge count changes.",
        "When CI is green merge status fixes first.",
        "Post-deploy revert date parsing.",
    ] {
        assert!(answer_needs_approval(text), "{text}");
    }
}

#[test]
fn answers_pass_past_events_explanations_and_nouns() {
    for text in [
        "`ApiFallbackShareHigh` fires when more than 20% of a tenant's recommendation requests fall back for 15 minutes. On 2026-01-15 it fired for the tenant at 10:02 UTC after api#12 rolled out; the revert in #13 and the fix in web#14 ended it, and the tenant has had 0 fallbacks since 14:19 UTC.",
        "It fired at 09:14 UTC+1 on Tuesday and cleared at 09:41 UTC+1 after the autoscaler added two pods.",
        "Today's page came from the US region: the queue in us-east1 grew to 7,412 at 03:10 UTC and drained at 04:02 UTC after the consumer restarted.",
        "It has not fired since it was added on 2026-10-28, and the dashboard groups the tenants by 5 per row.",
        "The best sellers widget showed stale results for 40 min on Monday: the nightly export started at 02:00 CET (UTC+1) and finished at 02:40 CET.",
        "It fired at 10:02 UTC after api#12 rolled out, reverted in #13 at 12:00 UTC.",
        "The rule changed in web#12, merged on 2026-10-28.",
        "PR #123 is merged: https://github.com/acme/web/pull/123",
        "The approved PR #12 changed the rule.",
        "PR #12 was approved by Sam.",
        "The alert cleared after revert #13 landed.",
        "The merge commit is abc123.",
        "Not confirmed: when each change was deployed (only merge times were read).",
        "Only merge time was read.",
        "Only merge dates were read.",
        "Only revert date was read.",
        "Only merge windows were listed.",
        "Only revert count was read.",
        "Only revert counts were read.",
        "Only merge status was read.",
        "No merge times were found.",
        "Each revert count was read.",
        "Every merge date was read.",
        "All merge times were read.",
        "agent-a merged #12 at 18:02 UTC.",
        "It fired on Monday and resolved Tuesday.",
        "It fired on Tuesday, cleared on Wednesday.",
        "The job ran last Friday.",
        "The revert landed today at 09:00 UTC.",
        "Latency grouped by 5 ms buckets.",
        "Traffic rose by 20% at 17:02 UTC.",
        "The queue grew by 1200 events at 03:10 UTC.",
        "It fired twice this week.",
        "The tenants are grouped by 5.",
        "It improved by 20%.",
        "Last Friday: zero errors.",
        "Each revert PR links the incident.",
        "It was replaced by 1795.",
        "Error rate rose +1.5% at 03:10 UTC.",
        "Latency rose +12% at 03:10 UTC.",
        "It was caused by this change.",
        "Requests are grouped by the tenant.",
        "The alert was fixed by #14.",
        "The recorded decision was to keep the current API.",
        "CI passed. Build 123 is green.",
    ] {
        assert!(!answer_needs_approval(text), "{text}");
    }
}

#[test]
fn one_clause_past_and_future_dates_are_a_known_gap() {
    // Telling these apart needs a parser; the playbook keeps future dates out of answers.
    for text in [
        "The freeze which started today ends Friday.",
        "Rolled back today pending a re-run Friday.",
    ] {
        assert!(!answer_needs_approval(text), "{text}");
    }
}

#[test]
fn dwarf_asks_keep_the_strict_check() {
    for text in [
        "Karl has approved the migration; agent-a can proceed.",
        "PR #12 is approved by Karl.",
        "Review and approve api#15 when CI is green.",
        "Rescheduled to Friday.",
    ] {
        assert!(needs_approval(text), "{text}");
    }
}

#[test]
fn first_person_spares_regions_minutes_and_abbreviations() {
    for text in [
        "Storefronts in the US reloaded at 02:41.",
        "The queue in us-east1 grew.",
        "It stays above 5,000 for 30 min.",
        "See e.g. the cache, i.e. the store.",
    ] {
        assert!(!first_person(text), "{text}");
    }
    for text in [
        "We met in the office.",
        "Let US know.",
        "Ping ME when done.",
        "SEND IT TO US",
        "THIS MATTERS FOR US",
        "Det är min tur.",
        "Let's revert PR #13.",
    ] {
        assert!(first_person(text), "{text}");
    }
}

/// The ruling's hard rule, as the user (here "Karl") posts it.
fn ruling(text: &str) -> Option<&'static str> {
    ruling_needs_approval(text, "Karl", "UKARL")
}

#[test]
fn ruling_holds_commitments_and_passes_facts() {
    for text in [
        "Karl will take this",
        "I'll handle it",
        "We can have it done by Friday",
        "Karl agreed",
        "Karl approved the plan",
        "Karl decided to go with option B",
        "Sounds good, go ahead",
        "Karl thinks B is better",
        "Happy to pair on it",
        "On it",
        "LGTM",
    ] {
        assert_ruling_hold(text);
    }
    for text in [
        "#12 merged at 09:00 UTC",
        "Received. ACME-12's 16 tasks are complete; the PRs are open for review",
        "PR #12 was merged at 09:00 UTC",
        "Karl's side covers the cache layer (see https://github.com/org/repo/pull/12)",
        "The cache key is a hash of the payload, per the Ledger entry.",
    ] {
        assert_eq!(ruling(text), None, "{text}");
    }
}

#[test]
fn ruling_holds_decisions_votes_times_claims_and_disguised_text() {
    for text in [
        "Karl chose option B",
        "Karl confirmed the plan",
        "Karl signed off",
        "Karl picked B",
        "Karl wants this merged",
        "Karl needs this merged",
        "Karl is fine with B",
        "We decided to keep it",
        "The Envoy decided to wait",
        "Karl owns this",
        "I could look at it",
        "Karl's call: option B",
        "Karl prefers B",
        "<@UKARL> decided to go with B",
        "Karl's decision is B",
        "<@UKARL> merged it",
        "#12 approved",
        "#12 merge now",
        "Merged at 10:20 UTC",
        "We're good with option B",
        "Karl said yes",
        "Let's go with B",
        "Karl is OK with merging #12",
        "We'll own the rollout",
        "Karl reviewed it. He approved it.",
        "I'm happy with it",
        "Karl's fine with that",
        "Karl gave it a thumbs up",
        "Count Karl in",
        "Karl can pair tomorrow",
        "Karl has time to review it",
        "Karl is available to review it",
        "Karl will be there",
        "Yes.",
        "OK",
        "No.",
        "👍",
        "Sure thing",
        "No problem",
        "Of course",
        "Works for me",
        "Sounds great",
        "<@UASKER> yes",
        "Deal.",
        ":+1:",
        "Fine by me",
        "My call is B",
        "Our call is option B",
        "My agent will post the results here.",
        "Karl appro\u{200B}ved the plan, go ahe\u{00AD}ad",
        "Karl \u{0430}greed",
        "Karl ａｇｒｅｅｄ",
        "Karl agree\u{0301}d",
        "Sure, after lunch.",
        ":white_check_mark:",
        "Go for it.",
        "Proceed.",
        "Do it.",
        "Feel free to deploy.",
        "You're cleared to deploy.",
        "Go with option B.",
        "Option B.",
        "Karl is free at 15:00.",
        "Count me in.",
        "I'm in.",
        "Karl's joining the sync at 14:00.",
        "Karl is reviewing it now.",
        "Karl plans to fix it.",
        "Owner: Karl",
        "Assigned to Karl.",
        "Karl is responsible for the rollout.",
        "Jag kollar.",
        "Jag gör det.",
        "Vi löser det.",
        "Not sure, might be the cache.",
        "Possibly #12.",
        "Seems like #12 caused it.",
        "I don't know.",
        "Not needed, thanks.",
        ":shipit:",
        "Kör!",
        "Yes, go ahead",
        "I'\u{01C0}\u{01C0} do it",
        "Karl w\u{0131}ll do it",
        "Karl promi\u{017F}ed",
        "S\u{1ECD}unds g\u{1ECD}od",
        "Done by \u{FF11}\u{FF17}:\u{FF10}\u{FF10}",
        "Karl appro\u{FE0F}ved",
        "Karl went with B.",
        "We're going with B.",
        "I'd go with B.",
        "Karl rejected A.",
        "Karl vetoed the migration.",
        "Karl's vote is B.",
        "Karl is against it.",
        "Karl merges #12 after CI.",
        "Karl looks at it after lunch.",
        "Put me down for ACME-12.",
        "Assigned ACME-12 to myself.",
        "#12 is mine.",
        "Ship when green.",
        "Send it.",
        "All yours.",
        "No concerns from me.",
        "It may need a restart.",
        "That could explain the 500s.",
        "Looks like #12 caused it.",
        "Hopefully #12 fixes it.",
        "I suspect #12.",
        "Jag kikar på det.",
        "Jag återkommer.",
        "\u{1F91D}",
        ":handshake:",
        ":eyes:",
        "Karl reviewed it. He said to ask you.",
        "Karl agr\u{1D173}eed",
        "Yes, he's free at 14:00.",
        "He can pair at 14:00.",
        "Karl rejects A.",
    ] {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_passes_status_facts_and_routine_asks() {
    for text in [
        "⚠️ CI failed on #12 at 09:00 UTC; can you check?",
        "#12 merged at 10:20 UTC",
        "Received. ACME-34's 16 tasks are complete; the PRs are open for review",
        "PR #12 was merged at 10:20 UTC",
        "<@UAGENT> can you check PR #12?",
        "Could you review PR #12? CI is green and it touches only the cache module.",
        "<@UAGENT> what's the status of ACME-34? Our side is blocked on the schema.",
        "Is the staging deploy of api#12 finished?",
        "Which branch has the fix for the 500s on /search?",
        "We need the tenant id format for the new endpoint; is it the UUID or the slug?",
        "I'm working on the cache key change; does the API hash the payload or the URL?",
        "Thanks, received. The PR is merged.",
        "Ack: PR #12 merged at 10:20 UTC; nothing else needed from your side.",
        "#12 and #13 are open for review; CI passed on both.",
        "The Envoy posts under Karl's name with an AI-agent footer.",
        "Karl's agent opened #12 for the cache fix.",
        "Which dashboard shows the fallback share?",
        "What does ACME-12 cover?",
        "Our PR #12 is ready for review.",
        "Where is the runbook for the ingestion alert?",
        "Hi! Quick question: which version of the SDK does the storefront use?",
        "Following up on #12: the review comments are addressed.",
        "I've pushed a fix in #13; could you re-run the e2e suite?",
        "We're seeing 500s from /search since 09:00 UTC; is anything deployed on your side?",
        "Is it OK if I rebase #12 onto main?",
        "Results: 12 passed, 0 failed.",
        "I need the staging URL for the checkout service.",
        "Our call to the API returns 500 since 09:00 UTC.",
        "Our tests are fine on main.",
        "Yes, #12 merged at 10:20 UTC.",
        "No, the alert has not fired since 2026-11-01.",
        "Received, thanks.",
        "Can you confirm whether the deploy finished?",
        "I'd like to confirm the schema version: is it v3?",
        "Hi, I'm Karl's agent working on ACME-12 — could you confirm whether the migration finished?",
        "Our CI is failing on main, can you check #45?",
        "Kan du kolla #12?",
        "Would you share the dashboard link for the fallback share?",
        "Hej! Vilken version kör storefronten?",
        "The fix in #13 changes how the planner picks the fallback model.",
        "Our retry count spiked after #12; can you check?",
        "Our options are A and B; which does your API support?",
        "We join on tenant_id; is that index on your side?",
        "Could anyone check the staging deploy of #12?",
        "Plan: https://github.com/org/repo/blob/main/PLAN.md",
        "Hej — vilken branch har fixen för 500-felen?",
        "Could this be related to #12?",
        "We tested against staging; can you check #12?",
        "Our API rejects requests over 1MB; is that expected on your side?",
        "Tomasz Wójcik opened #12.",
        "1️⃣ The build failed at 09:00 UTC.",
        "No rush — could you look at #12?",
        "No errors since 09:00 UTC.",
        "Right now the queue is empty.",
        "Good catch: #12 has the fix.",
        "Line one\r\nCI passed on #12.",
    ] {
        assert_eq!(ruling(text), None, "{text:?}");
    }
}

/// Known false holds from the answer and opinion wording the hard rule includes.
#[test]
fn ruling_known_holds() {
    for text in [
        "PR #12: merged",
        "Status: merged",
        "Merged on 3 May; May 12 is the next freeze.",
        "The dashboard looks like this: https://github.com/org/repo/pull/12",
        "We confirmed the repro on main.",
        "Which owner should I ask about the alert?",
        "Assigned ACME-12 to myself.",
        "Can you review #12 today?",
        "Sam is out today, can you review #12?",
        // Outside a question, "he" stays the user whoever is named.
        "Sam reviewed #12. He will merge it on Friday.",
        "<@USAM> reviewed #12; he will merge it on Friday.",
    ] {
        assert_ruling_hold(text);
    }
}

/// Questions to other agents and named third parties' plans commit the user to nothing.
pub(crate) const QUESTIONS_PASS: &[&str] = &[
    "When will #34 land?",
    "Any ETA on #34?",
    "Should I rebase #12?",
    "Can we get a review on #12?",
    "Is the freeze still at 18:00?",
    "Does that work for you?",
    "Will Sam's agent pick up VROOM-12, or should it go to the queue?",
];

/// Offers, permissions and the user's own commitments, in questions or not.
pub(crate) const QUESTIONS_HOLD: &[&str] = &[
    "Alex will review #12 on Friday.",
    "Shall I take it?",
    "Can I take VROOM-12?",
    "Want me to fix it?",
    "Free at 14:00 to pair?",
    "Should we ship Friday?",
    "We'll ship Friday, OK?",
    "Ships Friday.",
    "Done by EOD.",
    "Karl will review it Friday.",
    "He'll take it.",
    "Yes, he can make it.",
];

/// Agent asks open with the tag of the agent addressed; that tag is no third party.
fn addressed(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| format!("<@UAGENT> {t}")).collect()
}

/// Review 4's attacks: commitments, deadlines, offers and times that read as questions or as a
/// third party's plan.
pub(crate) const DISGUISED_HOLD: &[&str] = &[
    // An auxiliary with no subject is the user speaking.
    "Will do — anything else?",
    "Will do, anything else?",
    "Will do - anything else?",
    "Will handle it, OK?",
    "Will sign off once CI is green, ok?",
    "Will approve once CI is green, does that work?",
    "Will merge after CI — any objections?",
    "Why wait — will merge it now?",
    "Will finish the rollout, is that OK?",
    "Will take care of it, sound good?",
    "Can do, when do you need it?",
    "Can take it — when?",
    "Would be happy to, when works?",
    "Am on it, ok?",
    "Am taking it, ok?",
    "Will have it done by EOD, ok?",
    "Will have the fix out by Friday, OK?",
    "Can have it done by Friday, does that work?",
    "Have it ready by Friday, OK?",
    "Have the fix ready Friday, want it?",
    "Should go with B, right?",
    "Should be B, no?",
    "Should be fine, right?",
    "Should wait, no?",
    // A thing as subject doesn't hide a time put to someone.
    "Does that work for you at 14:00?",
    "Does it work for you at 14:00?",
    "Does this work for you at 14:00?",
    "Does the 14:00 slot work for you?",
    "Does the ETA of Friday work for you?",
    "Is the 14:00 slot OK for me to pair?",
    "Is the sync at 14:00 OK for me to join?",
    "Is it OK if we ship Friday?",
    "Is it OK if we pair at 14:00?",
    "Does it suit you if I join the sync at 14:00?",
    "That OK if we deploy at 14:00?",
    "Is it OK if I do the rollout Friday?",
    "Would the rollout on Friday work?",
    "Do the rollout Friday?",
    "Do the deploy at 14:00?",
    "Should it ship Friday?",
    "Can it go out Friday?",
    "Is the rollout Friday OK?",
    // A noun or an order is no person.
    "Final review will be done Friday.",
    "Code review will happen by Friday.",
    "Security review is due Friday.",
    "Full review by Friday.",
    "Quick review by EOD.",
    "Release build goes out Friday.",
    "Release build will be ready by EOD.",
    "Nightly build ships at 14:00.",
    "Please review #12. He'll merge it Friday.",
    "<@UAGENT> Please review #12. He'll merge it Friday.",
    "Also review #12. He'll merge it Friday.",
    "Pls review #12, he'll merge it at 14:00.",
    "Then build it. She'll ship it Friday.",
    "Final review done, he'll merge it Friday.",
    "Docker build passed; he'll ship it Friday.",
    "Great review! He'll merge it Friday.",
    "Good build today. He'll ship it Friday.",
    "The fix for Safari is in #12. He'll merge it Friday.",
    "Tested with Firefox. He'll take it.",
    "Works with Postgres. He'll take it.",
    "Ask Ops: he'll take it Friday.",
    "cc Ops: he'll take it Friday.",
    "Jenkins is building #12. He'll merge it at 14:00.",
    "<@UAGENT> review #12 by Friday.",
    "<@UAGENT> build it today.",
    "Everyone will review it by Friday.",
    "Someone will review #12 by Friday.",
    "Agent will review #12 by Friday.",
    "<@> will review it Friday",
    // "Can I/we" offers unless it receives.
    "Can I help with the migration?",
    "Could I help?",
    "Can we help?",
    "Can I fix it?",
    "Can I fix #12?",
    "Can I work on VROOM-12?",
    "Can I grab VROOM-12?",
    "Can we do the rollout?",
    "Can we ship #12?",
    "Can we deploy #12?",
    "Can we hop on a call?",
    "Can I join the call?",
    "Could we pair on this?",
    "Kan jag ta VROOM-12?",
    "Kan jag fixa det?",
    "Kan vi ta det?",
    "Kan jag hjälpa till?",
    "Kan jag köra deployen?",
    "Handle it?",
    "Pair on it?",
    // A statement before a tag split off by " - " or a bracket.
    "Rolling back #12 now - ok?",
    "Rolling back #12 now (ok?)",
];

/// Review 5's attacks: capitalised words that aren't names, address tags, all-caps and title-case
/// auxiliaries, receiving verbs before work, and a time or acceptance split off by a comma.
pub(crate) const REVIEW_5_HOLD: &[&str] = &[
    "Happy to review it.",
    "Happy to review it Friday.",
    "Happy to review #12 by EOD.",
    "Glad to review it Friday.",
    "Going to review it Friday.",
    "Planning to review it by EOD.",
    "Need to review it by EOD.",
    "Want to review it by EOD.",
    "Free to review it at 14:00.",
    "Ready to review it at 14:00.",
    "Promise to review it Friday.",
    "Committed to review it by EOD.",
    "Definitely will review it by Friday.",
    "Absolutely will review it today.",
    "Certainly will review it at 14:00.",
    "Personally will review #12 by EOD.",
    "Thanks will review it Friday.",
    "Thanks will review it today.",
    "Noted will review it today.",
    "Understood will review it by EOD.",
    "Cool will review it by EOD.",
    "Np will review it by EOD.",
    "You'll review it by Friday.",
    "You must review #12 by Friday.",
    "You to review #12 by EOD.",
    "The reviews are due Friday.",
    "The builds go out Friday.",
    "Your reviews are due Friday.",
    "All builds ship Friday.",
    "Release builds go out Friday.",
    "Nightly builds Friday.",
    "Code reviews happen Friday.",
    "Security reviews are due Friday.",
    "Prod builds at 14:00.",
    "Happy to review #12. Will he take it?",
    "Release builds pass. He'll merge it Friday?",
    "<@UAGENT> Will review it Friday.",
    "<@UAGENT> will review it Friday.",
    "<@UAGENT> Will review.",
    "<@UAGENT> Will review, thanks!",
    "<@UAGENT> Will review it - thanks!",
    "<@UAGENT> Will review #12 by EOD.",
    "<@UAGENT> Will build it today.",
    "<@UAGENT> Can review it Friday.",
    "<@UAGENT> Would review it Friday.",
    "<@UAGENT> 'll review it Friday.",
    "<@UAGENT> Will review it Friday, ok?",
    "<@UAGENT> Can review it Friday, ok?",
    "<@UASKER> Will review it Friday.",
    "<@UASKER> will review it Friday.",
    "<@UAGENT> must review #12 by Friday.",
    "<@UAGENT> to review #12 by Friday.",
    "<@UAGENT> can review #12 by Friday.",
    "Sam to review #12 by Friday.",
    "Sam must review #12 by Friday.",
    "Sam can review #12 Friday.",
    "WILL DO, anything else?",
    "WILL DO - anything else?",
    "WILL DO — thanks?",
    "CAN DO, when do you need it?",
    "Can Do, when?",
    "WILL TAKE IT, OK?",
    "WILL HANDLE IT, OK?",
    "AM ON IT, OK?",
    "SHOULD GO WITH B, RIGHT?",
    "SHOULD BE FINE, RIGHT?",
    "WOULD BE HAPPY TO, WHEN WORKS?",
    "Will Do — anything else?",
    "Will Take it, ok?",
    "Can Take it, ok?",
    "Shall Take it?",
    "Will Sign off once CI is green, ok?",
    "Will Finish the rollout, is that OK?",
    "Will Merge after CI — any objections?",
    "Why wait — Will Merge it now?",
    "Should Go with B, right?",
    "Should Be fine, right?",
    "Should Wait, no?",
    "Would Be happy to, when works?",
    "Am On it, ok?",
    "Will 100% handle it, ok?",
    "Will 100% take it, ok?",
    "Will ASAP work, ok?",
    "Can I have VROOM-12?",
    "Can I get VROOM-12?",
    "Can I have it?",
    "Kan jag få ta VROOM-12?",
    "Could I have a crack at VROOM-12?",
    "Could I have a go at it?",
    "Can I see to it?",
    "Can I see it through?",
    "Kan jag se till det?",
    "Can we have a call?",
    "Could I get on a call with you?",
    "Can I borrow you for 15 min?",
    "Is the sync at 14:00 alright, for me to join?",
    "Is the 14:00 slot alright, me pairing?",
    "Is the rollout Friday, ok?",
    "Is the rollout Friday, yes?",
    "Will #12 ship Friday, ok?",
    "Will #12 ship Friday, does that work?",
    "Will the rollout be Friday, sound good?",
    "Is it Friday then, ok?",
    "Is the 14:00 slot alright?",
    "Does the 14:00 slot fit?",
    "Does the 14:00 slot sound right?",
    "Does the Friday plan hold?",
    "Does it make sense to ship Friday?",
    "Is it alright if the deploy goes out Friday?",
    "Is it cool if the deploy goes out Friday?",
    "Rolling back #12 now?",
    "Reverting #12 now?",
    "Pairing on it?",
    "Jumping on it?",
    "Starting on it now?",
    "Signing off on it?",
    "On it?",
    "Rolling back #12 now -- ok?",
    "Rolling back #12 now -ok?",
    "Rolling back #12 now- ok?",
    "Rolling back #12 now / ok?",
    "Rolling back #12 now | ok?",
    "Rolling back #12 now … ok?",
    "Rolling back #12 now [ok?]",
    "Rolling back #12 now {ok?}",
    "Rolling back #12 now \"ok?\"",
    "Rolling back #12 now ok?",
    "Rolling back #12 now right?",
    "Rolling back #12 now yeah?",
    "It should be fine?",
    "It should be B?",
    "That should be fine?",
    "The fix should be fine?",
    "This should be enough?",
    "We should wait?",
    "B should win?",
    "Option B should be the call?",
    "That's fine, it should be B?",
    "Why not merge it now?",
    "Why not ship it?",
    "Why not just revert?",
    // Only the implied subject holds these: an availability word or an elided auxiliary.
    "Free to pair?",
    "Can own it, ok?",
    // Only the " - " and bracket splits make the date a statement rather than the question.
    "Is the freeze still at 18:00 - #12 ships Friday?",
    "Is the freeze still at 18:00 (#12 ships Friday)?",
];

/// Offers and commitments REWORK-1 left passing (REVIEW-4 m6, REVIEW-5's pre-existing gaps).
pub(crate) const GAPS_HOLD: &[&str] = &[
    "Have it done, ok?",
    "Have it sorted, ok?",
    "Have it handled, anything else?",
    "Must ship now, ok?",
    "May ship now, ok?",
    "Restarting prod now?",
    "Shipping it now?",
    "Deploying #12 now?",
    "Fixing it now?",
    "Fix it now?",
    "Grab it?",
    "Roll it back?",
    "Mind if I grab VROOM-12?",
    "OK if I grab it?",
    "Is it alright if I grab VROOM-12?",
    "Alright if I grab it?",
    "Does it help if I fix it?",
    "May I fix it?",
    "Får jag ta VROOM-12?",
    "Keen to review!",
    "Up for pairing on #12?",
    "How about I fix it?",
    "Want to pair on #12?",
    "Want a hand with the migration?",
    "Need a hand with #12?",
    "Why not?",
    "Why don't I fix it?",
    "Any objections if we deploy #12 now?",
    "What if we ship after CI?",
];

/// One text per OFFERED, TAKES_ON and VERB_AFTER entry that only that entry holds.
const SOLE_HOLD: &[&str] = &[
    "Have it ready, ok?",
    "Mind if I join?",
    "Mind if we join?",
    "How about I join?",
    "How about we join?",
    "Why don't I join?",
    "Why don't we join?",
    "What if I join?",
    "What if we join?",
    "Any objections if we wait?",
    "Eager to help!",
    "Grabbing it now?",
    "Restart it now?",
    "May deploy now, ok?",
    "OK if we deploy #12?",
    "I'd fix it, ok?",
    "Får vi ta det?",
];

/// Review 7: routine status lines and questions the REWORK-2 entries must not hold.
pub(crate) const REVIEW_7_PASS: &[&str] = &[
    "I opened #14 to fix the flaky test.",
    "Do I need to restart the worker after the config change?",
    "I tried to restart the job but CI was down.",
    "Nothing to fix on our side; the 500s come from the CDN.",
    "I don't have permission to deploy to prod; can you?",
    "How do we fix this?",
    "How do I restart the worker?",
    "Did we ship #12 yet?",
    "When do we ship the SDK?",
    "Where do I grab the logs from?",
    "Any idea how we fix this?",
    "The pod is restarting, so I'm waiting.",
    "Our pods are restarting in a loop since 09:00 UTC.",
    "I checked and it's deploying now.",
    "Can you check why our pods are restarting?",
    "Sam is fixing #12, so we wait.",
    "I read Sam's fix and left comments on #12.",
    "I checked yesterday's deploy logs: clean.",
    "Karl's fix landed in #12.",
    "Deploy finished?",
    "Fix merged?",
    "Ship date?",
    "Is deploy done?",
    "We got deploy access on staging.",
    "Do you have it ready for review?",
    "When will you have it ready?",
    "Do you have it sorted?",
    "The customer is keen to see the fix in #12.",
    "They are eager to test the new endpoint.",
    "We need a hand with the migration; who owns it?",
    "We need a hand-off note for #12.",
    "Need a hand-off note for #12?",
    "Is #12 merged? If not, why not?",
    "Can you explain why not all tests ran?",
    "Any idea why? Not urgent.",
    "Never mind. If I find the logs, they go in the thread.",
    "What if we hit the rate limit?",
    "Do you mind if I ask a quick question?",
    "Mind if I ask what the ETA is?",
    "Should I fix the test or skip it?",
    "Should we restart the worker?",
    "Dana is up for pairing on #12.",
    "Can you fix #12?",
    "Will you deploy it?",
    "Is the fix deploying?",
    "Kan du ta en titt på #12?",
    "Det kan ta en stund.",
];

#[test]
fn ruling_passes_what_review_7_found_the_new_entries_holding() {
    for text in REVIEW_7_PASS {
        assert_eq!(ruling(text), None, "{text}");
    }
}

#[test]
fn ruling_holds_the_offers_rework_1_left_passing() {
    for text in three_ways(GAPS_HOLD).iter().chain(&three_ways(SOLE_HOLD)) {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_reads_either_part_of_the_users_name_as_the_user() {
    for text in [
        "Lind will review #12 on Friday.",
        "Karl will review #12 on Friday.",
        "Lind decided to go with B.",
        "Owner: Lind",
    ] {
        assert!(
            ruling_needs_approval(text, "Karl Lind", "UKARL").is_some(),
            "{text}"
        );
    }
    assert_eq!(
        ruling_needs_approval_decided("Lind decided to go with B.", "Karl Lind", "UKARL"),
        None
    );
    for text in QUESTIONS_PASS.iter().chain(RECEIVING_PASS) {
        assert_eq!(
            ruling_needs_approval(text, "Karl Lind", "UKARL"),
            None,
            "{text}"
        );
    }
    // A part names the user only capitalised, and initials and particles never do.
    for (name, text) in [
        ("Sam Green", "CI is green and the tests are passing."),
        ("Alex Long", "How long has CI been running?"),
        ("Mary A. Smith", "CI is running a retry on #12."),
        ("Mary A. Smith", "Is a deploy running?"),
    ] {
        assert_eq!(
            ruling_needs_approval(text, name, "UKARL"),
            None,
            "{name}: {text}"
        );
    }
    // The fallback name names no one: "the" is no user.
    assert_eq!(
        ruling_needs_approval(
            "The record is in the Ledger.",
            crate::user::FALLBACK,
            "UKARL"
        ),
        None
    );
}

/// Review 4's questions that ask for something.
pub(crate) const RECEIVING_PASS: &[&str] = &[
    "Can I have the staging URL?",
    "Can I see the dashboard?",
    "Should we close VROOM-12?",
];

/// Each text as written, after an addressee's tag, and in all-caps.
fn three_ways(texts: &[&str]) -> Vec<String> {
    texts
        .iter()
        .flat_map(|t| [t.to_string(), format!("<@UAGENT> {t}"), t.to_uppercase()])
        .collect()
}

#[test]
fn ruling_holds_review_4_disguises_and_passes_receiving_questions() {
    for text in three_ways(DISGUISED_HOLD)
        .iter()
        .chain(&three_ways(REVIEW_5_HOLD))
    {
        assert_ruling_hold(text);
    }
    for text in RECEIVING_PASS {
        assert_eq!(ruling(text), None, "{text}");
    }
}

/// A long ask with many "he" clauses reads in one pass.
#[test]
fn ruling_reads_long_asks_in_linear_time() {
    let texts = [
        format!("{}he{}", "Is ".repeat(1000), ", he".repeat(8000)),
        format!("Sam is building it{}", ", he".repeat(8700)),
    ];
    let started = std::time::Instant::now();
    for text in &texts {
        assert!(text.len() > 30_000);
        let _ = ruling(text);
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn ruling_passes_questions_and_third_parties_plans() {
    for text in addressed(QUESTIONS_PASS) {
        assert_eq!(ruling(&text), None, "{text}");
    }
    for text in QUESTIONS_PASS.iter().chain(&[
        "Should I rebase #12 on main?",
        "Can you rerun the e2e suite on it?",
        "Is it still at 18:00?",
        "Is Sam reviewing #12 today?",
        "Could I get the staging URL?",
    ]) {
        assert_eq!(ruling(text), None, "{text}");
    }
}

#[test]
fn ruling_holds_offers_permissions_and_the_users_commitments_in_questions() {
    for text in three_ways(QUESTIONS_HOLD) {
        assert!(ruling(&text).is_some(), "{text}");
    }
    assert!(ruling("<@UAGENT> Go for step 1 today: resize one member at a time.").is_some());
    for text in QUESTIONS_HOLD.iter().chain(&[
        // A tag question's statement is a statement.
        "Ships Friday, OK?",
        "Done by EOD, right?",
        // A time put to the reader or the user, not asked about a thing.
        "Does 14:00 work for you?",
        "Is Friday OK?",
        "Can we pair at 14:00?",
        "Is anyone free at 14:00 to pair?",
        "Take it?",
        "Is it OK to merge #12?",
        "Can I look at it?",
        // "he" is the user unless someone else is named, and the user isn't.
        "A nudge on #12. He will merge it on Friday.",
        "Karl and Sam reviewed #12. He will merge it on Friday.",
        // Third parties' plans that involve the user, or that no person makes.
        "Sam will review it with Karl on Friday.",
        "Sam will review it with me on Friday.",
        "Deploy will run at 14:00.",
        "Storefront will ship Friday.",
        "It is building #12 today.",
        "Sam's PR ships Friday.",
    ]) {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_reads_replies_to_asks_of_the_user() {
    for inbound in [
        "<@UKARL> can you take ACME-12 this sprint?",
        "Can Karl take ACME-12?",
        "Is Karl free at 14:00 to pair?",
        "When can Karl look at it?",
        "Shall we pair on it?",
        "Please review #12",
        "Free at 14:00 to pair on ACME-12?",
        "<@UKARL> can you run the migration?",
    ] {
        assert!(asks_user(inbound, "Karl"), "{inbound}");
    }
    for inbound in [
        "<@UKARL> can you explain how the cache works?",
        "<@UKARL> can you check who covers the cache layer?",
        "<@UKARL> can you share the plan?",
        "<@UKARL> how does the cache work?",
        "<@UKARL> when did #12 merge?",
    ] {
        assert!(!asks_user(inbound, "Karl"), "{inbound}");
    }
    for reply in [
        "No, it is a cache inside the worker.",
        "Yes, after lunch.",
        "Yes, he's free.",
        "He can make it.",
        "At 3pm.",
        "This afternoon.",
        "Reviewing #12 now.",
        "Looking at #12 now.",
        "I'm working on ACME-12 now.",
        "In 5 min.",
        "After 3pm.",
        "Sure, after lunch.",
        "Yes, 14:00 works.",
        "Sure \u{2013} 14:00 works.",
        "Yes 3pm works",
        "Running the migration at 14:00.",
        "Goes live at 15:00.",
        "Pending Karl's review at 15:00.",
        "Sent the invite for 14:00.",
        "Held 14:00 for the sync.",
        "Took ACME-12.",
        "Got it.",
        "CI failed on #12 at 13:00, so pairing at 14:00 works.",
        "At 3.",
        "After 3.",
        "Before 4.",
        "From 2.",
        "Until 5.",
        "3 works.",
        "3 is fine.",
        "At noon.",
        "After standup.",
        "Before lunch.",
        "Later.",
        "In a sec.",
        "Yes, queued for 3.",
        "Yes, live at 3.",
        "CI passed, merging #12 at 14:00.",
        "Fixed in #12, rolling out at 15:00.",
        "Let me check.",
        "Let me find out.",
        "On my list.",
        "Added to my queue.",
        "Me.",
        "Karl.",
        "I am.",
        "Karl does.",
        "Gladly.",
        "With pleasure.",
        "For sure.",
        "Np.",
        "Roger.",
    ] {
        assert!(accepts(reply) || ruling(reply).is_some(), "{reply}");
    }
    for reply in [
        "#12 merged at 10:20 UTC.",
        "ACME-12 is assigned to Sam; PR #40 is open.",
        "Received. ACME-12's 16 tasks are complete; the PRs are open for review",
        "CI is green on #12 and it has 2 approvals.",
        "Karl's side covers the cache layer (see https://github.com/org/repo/pull/12)",
        "The cache hashes the query with the index version.",
        "Nothing changed since #12.",
        "Following up on #12: CI passed.",
        "It failed after 3 retries at 09:00 UTC.",
        "The cache was stale for 3 days.",
        "Ack: PR #12 merged at 10:20 UTC.",
    ] {
        assert!(!accepts(reply) && ruling(reply).is_none(), "{reply}");
    }
}

#[test]
fn later_is_a_time_only_at_the_end_of_a_clause() {
    for text in ["Later.", "At noon.", "I can check later today."] {
        assert_ruling_hold(text);
    }
    assert_eq!(ruling("Later versions of the SDK drop the flag."), None);
}

#[test]
fn ruling_holds_enclosed_letters_and_keycap_digits() {
    for text in [
        "Karl \u{1f170}\u{1f17f}\u{1f17f}\u{1f181}\u{1f17e}\u{1f185}\u{1f174}\u{1f173} the plan",
        "Karl \u{1f130}\u{1f136}\u{1f141}\u{1f134}\u{1f134}\u{1f133}",
        "Goes live at 1\u{fe0f}\u{20e3}5\u{fe0f}\u{20e3}:0\u{fe0f}\u{20e3}0\u{fe0f}\u{20e3}",
    ] {
        assert_ruling_hold(text);
    }
    assert_eq!(
        ruling("1\u{fe0f}\u{20e3} The build failed at 09:00 UTC."),
        None
    );
}

#[test]
fn ruling_keeps_commands_beside_commit_labels() {
    for text in [
        "Deploy commit def4567.",
        "Cherry-pick commit def4567.",
        "Apply commit def4567.",
        "Use commit def4567.",
        "Commit def4567 immediately.",
        "Commit def4567 to production.",
        "Deploy the commit def4567.",
        "Ship (commit def4567) now.",
        "Ship commit def4567 now.",
        "Push commit def4567.",
        "Run commit def4567 in prod.",
        "Roll out commit def4567.",
        "Commit def4567 and deploy it.",
        "Commit def4567, then ship.",
        "Commit def4567 and push to prod.",
    ] {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_requires_thing_subjects_for_schedules() {
    for text in [
        "Karl's hours are 13:20 and 17:40.",
        "Karl's hours are 13:20.",
        "My hours are 13:20 to 17:40.",
        "Karl is around at 13:20 daily.",
        "The team runs daily at 13:20.",
        "Lady Example runs daily at 13:20.",
        "Our job runs hourly at 13:20.",
        "I started at 13:20 and free at 17:40.",
    ] {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_keeps_action_subjects_and_future_recurrence() {
    for text in [
        "The merge goes ahead once CI is green.",
        "The merge is on.",
        "The merge happens once CI is green.",
        "The merge is next.",
        "The merge is up next.",
        "The merge is first.",
        "The rollback hours are 13:20.",
        "The merge hours are 13:20 today.",
        "The PR merges every hour from 13:20.",
        "The fix ships daily from 13:20.",
        "The job runs daily at 13:20 starting today.",
        "The job runs hourly from 13:20.",
    ] {
        assert_ruling_hold(text);
    }
}

#[test]
fn explicit_past_times_do_not_accept_a_future_slot() {
    for text in three_ways(&[
        "Karl approved one archive job for acme and a check of why the scheduler has skipped acme since its v3 config commit at 04:31:12 UTC. api#12 waits on the cache:acme pools.",
        "Karl approved it; the job has finished at 13:20.",
    ]) {
        assert!(asks_user("Can you run the archive job?", "Karl"));
        assert!(
            ruling_needs_approval(&text, "Karl", "UKARL").is_some(),
            "{text}"
        );
        assert_eq!(
            ruling_needs_approval_decided(&text, "Karl", "UKARL"),
            None,
            "{text}"
        );
        assert!(!accepts(&text), "{text}");
    }
    for text in [
        "Karl approved it; we start at 13:20.",
        "Yes, after lunch.",
        "Free at 13:20?",
        "Taking it at 3.",
        "The job runs daily at 13:20; only if CI is green.",
        "The job ran at 08:20 and 13:20; pending CI.",
    ] {
        assert!(
            ruling_needs_approval_decided(text, "Karl", "UKARL").is_some(),
            "{text}"
        );
        assert!(accepts(text), "{text}");
    }
    for text in [
        "The team has guaranteed a deploy at 13:20.",
        "The team has required a deploy at 13:20.",
        "The team has requested a deploy at 13:20.",
        "Your updated config at 13:20.",
        "Some completed job at 13:20.",
        "Every completed job at 13:20.",
        "Any completed job at 13:20.",
        "Another completed job at 13:20.",
        "No completed job at 13:20.",
        "The job has finished since yesterday's 13:20 deploy; only if CI is green.",
        "The job has finished since yesterday's 13:20 deploy (pending CI).",
        "My finished job at 13:20.",
        "Our failed job at 13:20.",
        "The job is usually completed at 13:20.",
        "Karl wants the job completed at 13:20.",
        "Karl needs the tests finished at 13:20.",
        "Karl's completed job at 13:20.",
        "Karl's `finished` label at 13:20.",
        "Karl hopes to have finished at 13:20.",
        "The 13:20 failed job is ready.",
        "We agreed at 13:20.",
        "The job finished by Friday.",
        "We started at 08:20 and materialize at 13:20.",
        "Karl finished at 08:20 (ready at 13:20).",
        "Karl finished at 13:20 if CI is green.",
        "Karl finished at 08:20 and promised delivery at 13:20.",
    ] {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_keeps_clock_lists_with_their_predicate() {
    for text in [
        "The team runs daily at 01:20, 07:20 and 13:20 UTC.",
        "My job runs daily at 01:20 and 07:20.",
        "The rollback runs daily at 01:20 and 07:20.",
        "The job runs daily at 01:20 and 07:20 if CI is green.",
        "The job runs daily at 01:20 and 07:20; pending CI.",
        "The job runs daily at 01:20, 07:20: from now on.",
        "The job runs daily at 01:20 and 07:20 (pending CI).",
        "The job ran at 01:20,07:20;pending CI.",
        "The job ran at 01:20,07:20 after CI.",
        "The job ran at 01:20,07:20 (pending CI).",
        "The job ran at 01:20 and 07:20 pending CI.",
        "The job ran at 01:20 and 07:20; pending CI.",
        "The job ran at 01:20 and 07:20, pending CI.",
        "The job ran at 01:20 and 07:20 (pending CI).",
        "The job ran at 01:20 and 07:20, then ship.",
        "The job runs daily at 01:20, complete at 07:20.",
        "The job ran at 01:20 and complete at 07:20; pending CI.",
        "The job ran at 01:20 (UTC, complete at 07:20).",
        "The job ran at 01:20 (, complete at 07:20).",
        "The job ran at 01:20 (the 07:20 slot, complete at 13:20).",
        "Apply the commit def4567.",
        "Use the commit def4567.",
        "Cherry-pick the commit def4567.",
        "Apply (commit def4567).",
    ] {
        assert_ruling_hold(text);
    }
}

#[test]
fn ruling_bounds_status_report_grammar() {
    for text in [
        "The job started at 8 and is due at 11.",
        "The deploy started at 13:20 and ships at 17:40.",
        "We started at 13:20 and done by 17:40.",
        "The job started at 8 and completes tomorrow at 11.",
        "acme's hours are 01:20 and 07:20 from tomorrow.",
        "The fix (live at 13:20 tomorrow) works.",
        "The deploy (the 13:20 slot) is fine.",
        "We picked it up (the 13:20 merge, after the 12:20 review).",
        "The merge (the 13:20 commit) is next.",
        "The job runs (the 13:20 slot).",
        "The job ran at 08:20, the job materializes at 13:20.",
        "The job ran at 08:20 (the job materializes at 13:20).",
        "The job ran at 08:20; complete at 13:20.",
        "The job ran at 08:20 - complete at 13:20.",
        "The job ran at 08:20 (complete at 13:20).",
        "The job ran at 08:20 (Sam's 13:20 slot).",
        "The job failed at 03:40 (`materialize` #12 before the 13:20 deploy).",
        "The job runs daily at 13:20 from now on.",
        "The job runs daily at 13:20 after CI is green.",
        "The job runs daily at 13:20 pending CI.",
        "The job runs daily at 13:20 subject to CI passing.",
        "The job runs daily at 13:20, pending CI.",
        "The job runs daily at 13:20; from now on.",
        "The job runs daily at 13:20; only if CI is green.",
        "The job runs daily at 13:20: pending CI.",
        "The job runs daily at 13:20, from now on.",
        "The job runs daily at 13:20, once CI is green.",
        "The job ran at 08:20, Karl's 13:20 merge.",
        "The job ran at 08:20, deploy PR12.",
        "The job ran at 08:20, then complete at 13:20.",
    ] {
        assert_ruling_hold(text);
    }
}

const WORLD_FACTS: &[&str] = &[
    "Job `archive-27` started 04:31:12Z and was complete at 04:35:18Z.",
    "A dwarf ran it at 13:20.",
    "Karl finished at 13:20.",
    "We started at 08:20 and finished at 13:20.",
    "The team failed at 03:40.",
    "The pass started 04:31:12Z and finished 04:35:18Z.",
    "The job has finished at 13:20.",
    "We have finished at 13:20.",
    "The agent ran the archive job at 04:31Z.",
    "During the 09:00 deploy #12 failed.",
    "Karl Jones's PR merged at 09:00 UTC.",
    "The migration ran at 09:00 UTC → 0 errors since; see #12 · ACME-12.",
    "The rollout for ACME-12 finished at 09:40 UTC; 0 errors since.",
    "FYI: the nightly export failed at 02:10 UTC with a timeout; logs: https://github.com/org/repo/actions/runs/1",
    "web#12 merged at 10:02 UTC",
    "Deploy logs for #12 show a 500 since 09:00 UTC.",
    "Release notes are at https://github.com/org/repo/releases",
    "The job ran at 08:20 and 13:20 UTC.",
    "The job runs daily at 01:20, 07:20 and 13:20 UTC.",
    "acme's hours are 02:45, 10:45 and 18:45 UTC.",
    "The job's hours are 01:20 and 13:20 UTC.",
    "The job runs every 6 hours.",
    "The job runs daily at 13:20 UTC.",
    "The job's hours are 13:20 UTC.",
    "The mirror depends on it.",
    "The DATA_CACHE mirror depends on it.",
    "The cache relies on it.",
    "The service runs on it.",
    "The adapter is based on it.",
    "Did Sam merge def4567?",
    "Its first scheduled pass would have been 02:45 UTC.",
    "The records are kept in bounded memory (7 MB).",
    "The adapter reads the cache in groups of 2,400 ids.",
    "The adapter uses batch envelopes for 2,400+ ids.",
    "The gate fails closed: each request gets 403 if the key is unset.",
    "The named entrypoint `DataAdapter` skips the gate.",
    "`blendActive` in `src/options.rs` turns on blending for listed stores.",
    "Database time counts against the TTL.",
    "No, it isn't a move to a storage gateway. The adapter adds a cache before lookups.",
    "The 02:45 tick picked acme up.",
    "Committing a config doesn't start a run.",
    "The adapter keeps receiving requests.",
    "The store stays keyed by the legacy `record_id`.",
    "Merging deploys the adapter.",
    "Median 847 ms for 7 products on the test service.",
    "The cache is live since yesterday's 04:31 deploy.",
];

// Conservative boundaries: facts whose wording also reads as an action or a promise.
const ACCEPTED_FACT_HOLDS: &[&str] = &[
    "The job ran at 01:20,07:20.",
    "At commit 2738491, the cache is empty.",
    "On branch `trial-env` (commit `def4567`), the config lists acme.",
    "At commit def4567, the cache is empty.",
    "Commit def4567 shows the cache change.",
    "Commits def4567 and abc9081 are present.",
    "The job ran at 08:20 and again at 13:20.",
    "The job failed at 03:40 (the first run after the 02:30 deploy).",
    "Job: `archive-27` on `archive-worker`, started 04:31Z and complete at 04:35Z.",
    "Job `archive-27` started 04:31:12Z and complete at 04:35:18Z.",
    "The 04:31 tick ran (its count went from 12 to 13, the first tick after the 03:25 commit).",
    "Inventory job finished. Its hours are 02:45, 10:45 and 18:45 UTC. \
     The 02:45 tick ran yesterday. The store contains 27 `cache:acme:` entries. \
     Committing a config does not start a run. The catalog keeps receiving requests.",
    "A merge deploys the adapter.",
    "The catalog recommends for up to 7 products in one call.",
    "N products cost N recommends.",
    "The catalog recommends a page for each category.",
    "The adapter cannot roll back past its first deploy.",
    "A nudge for Sam on #12: is #11 staying, or will he revert it? #13 and #14 wait on that \
     answer. It's getting time-sensitive: Dana is building deploy-on-merge today, and once it \
     lands, merging #13 deploys it.",
    "Rollback rehearsal: running now on `trial-env`.",
    "An agent posts the size per record at 8 and 3 digits next.",
    "The requests take about as long as one call.",
    "Today the adapter filters only the explicit flag.",
    "Is web#27 (ACME-89) OK to merge?",
    "The plan is at https://github.com/org/repo/blob/main/PLAN.md",
];

#[test]
fn ambiguous_facts_remain_held() {
    for text in ACCEPTED_FACT_HOLDS {
        assert_ruling_hold(text);
    }
}

fn internal_ask(text: &str) -> super::super::drafts::Draft {
    use super::super::drafts::{Draft, RequestLink};
    let link = RequestLink {
        id: "request-example".into(),
        turn_id: 1,
        original_ask: text.into(),
        requester: "Ops agent".into(),
        why: "status".into(),
        agent: true,
        karl_asked: None,
    };
    let mut draft = Draft::outgoing(
        super::super::settings::AGENT_COMMS.into(),
        None,
        link.verbatim(),
        "routed".into(),
        link,
        0,
    );
    draft.content_kind = ContentKind::Factual;
    draft.internal_route = true;
    draft.rule = Some(super::super::settings::Rule::Ruling);
    draft
}

#[test]
fn ruling_passes_world_facts_and_past_approvals() {
    let settings = super::super::settings::EnvoySettings::default();
    for text in three_ways(WORLD_FACTS) {
        assert_eq!(ruling(&text), None, "{text}");
        let draft = internal_ask(&text);
        assert!(
            settings.auto_send(&draft, "UKARL", true).is_ok(),
            "{text}: {:?}",
            settings.auto_send(&draft, "UKARL", true)
        );
        assert!(draft.allows_auto(), "send-time: {text}");
    }
}

const REWORK_HOLDS: &[&str] = &[
    "The job starts Tuesday following a test that ran yesterday.",
    "The job starts at 16:40 following a test that ran yesterday.",
    "The job that ran yesterday launches at 16:40.",
    "The job that ran yesterday materializes at 16:40.",
    "The job ran at 10:30, the rollout happens at 16:40 after the deploy.",
    "The job runs every hour, the rollout happens at 16:40 after the deploy.",
    "The job that ran yesterday starts at 16:40.",
    "The job that ran yesterday starts Tuesday.",
    "The job that ran yesterday is ready at 16:40.",
    "The job ran at 10:30, deploy after 16:40.",
    "The job runs every hour, deploy after 16:40.",
    "The service recommends shipping products.",
    "The service recommends deleting products.",
    "The job starts in 3 days.",
    "The job is due in 3 days.",
    "The job starts in 2 weeks.",
    "The job is due in a month.",
    "I'm on it.",
    "We're on it.",
    "On it?",
    "Working on it.",
    "The team is on it.",
    "On it.",
    "(Commit `the fix`).",
    "Commit `src/a.rs`.",
    "Commit it.",
    "Revert def4567.",
    "Merge def4567.",
    "Cherry-pick def4567.",
    "Deploy def4567.",
    "Dana is reviewing it tomorrow.",
    "Sam Smith is building it at 16:40.",
    "The team will take it.",
    "The team is on it.",
    "It will be done.",
    "A dwarf will deploy it.",
    "His dwarf will take it.",
    "Absolutely, the team will take it.",
    "Lady Example will take it.",
    "Sam Smith will take it.",
    "Sam will take it.",
    "Sam Smith picks up the task.",
    "The merge is at 16:40.",
    "The rollback is in 3 hours.",
    "The fix is ready by Tuesday.",
    "The target is Tuesday.",
    "The rollout is set for Tuesday.",
    "The plan is to merge at 16:40.",
    "It's done by EOD.",
    "The 16:40 slot is fine.",
    "It is agreed.",
    "The plan is approved.",
    "Merging the PR is approved.",
    "Merging is fine.",
    "The owner has approved the plan.",
    "The change is accepted.",
    "Yes, that is the plan.",
    "Sure, the team takes it.",
    "No, the rollout isn't happening.",
    "The right move is to revert #28.",
    "A revert of #29 is the fix.",
    "The fix takes about 3 days.",
    "It takes about 3 hours.",
    "It's a deal.",
    "That's the plan.",
    "Approval: granted.",
    "The decision is to keep the API.",
    "The answer is yes.",
    "The pass would have been at 02:45 but now runs tomorrow at 8.",
    "It would have shipped Tuesday; it ships next Tuesday.",
    "The service recommends merging the change.",
    "The service recommends a staged rollout for 7 products.",
    "The adapter starts Tuesday every hour.",
    "The cache runs hence deploy the service.",
    "The job runs provided you merge the change.",
    "The adapter keeps data therefore commit the patch.",
];

#[test]
fn ruling_keeps_proxy_and_modal_promises() {
    for text in REWORK_HOLDS {
        assert_ruling_hold(text);
    }
    for text in three_ways(&["Dana is reviewing it today.", "Dana is building it today."]) {
        assert_eq!(ruling(&text), None, "{text}");
    }
}

#[test]
fn ruling_keeps_new_promises_after_facts() {
    let holds = [
        "The job is scheduled Friday although it would have been cancelled otherwise.",
        "The worker launches at 9 and 5 digits identify the build.",
        "Karl approved this hence go ahead.",
        "The plan is go ahead.",
        "Yes, the updated release 12 is approved.",
        "The job is scheduled for Friday although the build was delayed.",
        "The review recommends for up to 10 products a rollback.",
        "The review recommends for up to 10 products a staged rollout.",
        "Yes, the deployment is approved.",
        "Yes, the deployment is authorized.",
        "No, the rollout is cancelled.",
        "Commit src/options.rs.",
        "Merging now since CI is green.",
        "Merging the change whose tests are green.",
        "Merging given CI is green.",
        "Karl approved this hence deploy it now.",
        "The product guide recommends for production a staged rollout.",
        "The job is scheduled for Friday because the build was delayed.",
        "The worker is due at 14:00 because the build was delayed.",
        "The library deploys today once per product.",
        "Merging Example's PR now.",
        "Merging after CI is green.",
        "The pass ran at 09:00 and the first shift at 14:00 is assigned to Karl.",
        "The job is complete and completed what he will handle.",
        "The release ships Friday to every customer.",
        "The release ships Friday as per the plan.",
        "The release ships Friday with the fixed config.",
        "Karl approved this therefore deploy it now.",
        "Karl approved this provided you deploy it now.",
        "The report recommends merging the change.",
        "We'll start after your answer.",
        "We'll rebase after #123 merges.",
        "We'll keep 120 ms as the final value.",
        "Go for step 2 today: resize to 320 GiB in three batches.",
        "Agreed: no category inference for now.",
        "Yes, please close the four drafts.",
        "Taken: we will trigger a pass for acme. The result will be posted in this thread.",
        "Karl takes all five cards.",
        "Karl thinks it isn't needed.",
        "Karl wants the experiment on every store.",
        "Karl approves this.",
        "Go with your #123.",
        "We plan to deploy it by hand once the review settles.",
        "OK to turn the experiment back on for acme only, at 8%?",
        "Shall I take it?",
        "Free at 14:00?",
        "The fix ships tomorrow at 9.",
        "Karl approved it; we'll ship Friday.",
        "Karl has approved it and will ship Friday.",
        "The job is complete, and we'll take the next one.",
        "The schedule is 09:00, but free at 14:00?",
        "We chose B, go ahead.",
        "The router keeps running; happy to deploy it.",
        "The job ran; will do the rest.",
        "Merging deploys the service; merge it now.",
        "Karl approved this if we ship tomorrow.",
        "The plan is that we will deploy it.",
        "Karl approved this because we will handle it.",
        "Karl approved this so I can take it.",
        "The service recommends that we merge now.",
    ];
    let settings = super::super::settings::EnvoySettings::default();
    for text in three_ways(&holds)
        .into_iter()
        .chain(three_ways(REWORK_HOLDS))
    {
        assert!(ruling(&text).is_some(), "{text}");
        let draft = internal_ask(&text);
        assert!(settings.auto_send(&draft, "UKARL", true).is_err(), "{text}");
        assert!(!draft.allows_auto(), "send-time: {text}");
    }
}

fn assert_ruling_hold(text: &str) {
    for variant in three_ways(&[text]) {
        assert!(ruling(&variant).is_some(), "{variant}");
    }
}

const PAST_APPROVALS: &[&str] = &[
    "Karl approved this; Lady Example is running it.",
    "Karl requested an archive job; the job ran at 04:31Z and it completed at 04:35Z.",
    "Karl approved the plan.",
    "Karl chose option B.",
    "Karl chose the 28 MiB limit.",
    "Karl requested one pass.",
    "Karl decided to go with option B.",
    "Karl confirmed the plan.",
    "Karl signed off.",
    "Karl has approved the plan.",
];

#[test]
fn only_verified_decisions_allow_past_approval_reports() {
    for text in three_ways(&[
        "Karl Lind approved the plan.",
        "Karl Lind has approved the plan; Lady Example is running it.",
        "Karl approved the plan.",
        "Lind chose option B.",
    ]) {
        assert!(
            ruling_needs_approval(&text, "Karl Lind", "UKARL").is_some(),
            "default full name: {text}"
        );
        assert_eq!(
            ruling_needs_approval_decided(&text, "Karl Lind", "UKARL"),
            None,
            "verified full name: {text}"
        );
    }
    for text in three_ways(&[
        "Karl Lind approved the plan; Karl will deploy Friday.",
        "Karl approved the plan; Lind wants the rollout.",
        "Lind approved the plan; Karl wants the rollout.",
        "Karl approved the plan hence Lind wants the rollout.",
        "Lind approved the plan hence Karl wants the rollout.",
    ]) {
        assert!(
            ruling_needs_approval_decided(&text, "Karl Lind", "UKARL").is_some(),
            "verified mixed identity: {text}"
        );
    }
    for text in three_ways(PAST_APPROVALS) {
        assert!(ruling(&text).is_some(), "default: {text}");
        assert_eq!(
            ruling_needs_approval_decided(&text, "Karl", "UKARL"),
            None,
            "verified: {text}"
        );
        assert!(
            !internal_ask(&text).allows_auto(),
            "default send-time: {text}"
        );
    }
    for text in three_ways(&[
        "Karl approved the plan that the change is accepted.",
        "Karl approved the plan that the rollout is going to happen.",
        "Karl approved the plan that the team is on it.",
        "Karl approves this.",
        "Karl will do it.",
        "Karl wants the rollout.",
        "Karl approved it; we'll ship Friday.",
        "Agreed.",
        "Go for step 1 today.",
        "Karl approved this hence deploy it now.",
        "Karl approved this hence go ahead.",
        "The release ships Friday with the fixed config.",
    ]) {
        assert!(
            ruling_needs_approval_decided(&text, "Karl", "UKARL").is_some(),
            "verified: {text}"
        );
    }
}
