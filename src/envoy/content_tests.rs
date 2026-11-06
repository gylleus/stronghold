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
