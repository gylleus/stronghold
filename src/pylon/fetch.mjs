// Pylon watch's read-only fetch, run by `ego-browser nodejs` in Karl's Ego Lite.
// It opens its own space, loads Pylon's "My issues" view and reads the issue lists the app
// itself fetches, prints one result line and always closes the space. It sends no request of
// its own, never clicks, types, submits or changes anything in Pylon, and never reads
// cookies, tokens or request headers.

const MARK = "PYLON_WATCH_RESULT ";
// Pylon's own "My issues" view: issues assigned to the signed-in user or to nobody, with a
// message in the last 90 days, grouped by state. Older silent issues aren't in it.
const VIEW = "https://app.usepylon.com/support/issues/views/my-issues";
const GRAPH = /^https:\/\/graph\.(eu\.)?usepylon\.com\//;
// The app's own query for one group (one state) of a view.
const LIST = "getPaginatedIssues";
const LOAD_MS = 60000;
const QUIET_MS = 2500;

// Pylon's web app names issue states differently from its public API (from the app's own
// `issues` module and the view's groups); Stronghold uses the public names.
const STATES = {
  open: "new",
  in_progress: "waiting_on_you",
  on_hold: "waiting_on_customer",
  waiting_on_action: "on_hold",
  closed: "closed",
};

const task = await taskSpace(`Pylon watch ${new Date().toISOString().slice(0, 16)}`);
let result;
try {
  const page = task.page("p1");
  await page.cdp("Network.enable", {});
  await page.goto(VIEW, { timeout: 60000 });
  const lists = await waitForLists(page);
  result = lists ? { signed_in: true, issues: issues(lists) } : { signed_in: false };
} catch (error) {
  result = { signed_in: true, error: String(error?.message ?? error).slice(0, 300) };
} finally {
  await task.finish({ keep: [] });
}
console.log(MARK + JSON.stringify(result));

// The view's issue lists as the app received them, `[{ group, connection }]`, or null when
// Pylon sent the browser to its sign-in page. Waits until the latest list the app asked for
// in every group has arrived and the app has asked for nothing new for a moment.
async function waitForLists(page) {
  const latest = new Map(); // group state → requestId of the latest list asked for
  const finished = new Set(); // requestIds whose response has fully arrived
  let lastAsk = Date.now();
  const deadline = Date.now() + LOAD_MS;
  for (;;) {
    for (const event of await page.events()) {
      const p = event.params ?? {};
      if (event.method === "Network.requestWillBeSent" && GRAPH.test(p.request?.url ?? "")) {
        const group = await listGroup(page, p);
        if (group) {
          latest.set(group, p.requestId);
          lastAsk = Date.now();
        }
      } else if (event.method === "Network.loadingFinished") {
        finished.add(p.requestId);
      }
    }
    const arrived = [...latest.values()].every((id) => finished.has(id));
    if (latest.size > 0 && arrived && Date.now() - lastAsk > QUIET_MS) break;
    if ((await page.evaluate(() => location.pathname)).startsWith("/signin")) return null;
    if (Date.now() > deadline) throw new Error("Pylon's issue lists didn't load within 60 s");
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  const lists = [];
  for (const [group, requestId] of latest) {
    const { body } = await page.cdp("Network.getResponseBody", { requestId });
    const connection = JSON.parse(body)?.data?.organization?.issuesPaginated;
    if (!connection) throw new Error(`Pylon's ${group} list had no issues in it`);
    lists.push({ group, connection });
  }
  return lists;
}

// The group state of an issue-list query, or null for any other request. Reads only the
// query's name and variables, which the app sends in the request body.
async function listGroup(page, sent) {
  let text = sent.request.postData;
  if (!text && sent.request.hasPostData) {
    text = (await page.cdp("Network.getRequestPostData", { requestId: sent.requestId }))
      .postData;
  }
  let query;
  try {
    query = JSON.parse(text ?? "");
  } catch {
    return null;
  }
  if (query?.operationName !== LIST) return null;
  return query.variables?.options?.columnsKey?.values?.[0] ?? "unknown";
}

// The open issues in Stronghold's shape:
// { number, title, customer, state, updated_ms, messages: [{ at_ms, side }], links, url,
//   mine, team }. "My issues" holds the issues assigned to Karl and the unassigned ones, so
// an issue with an assignee is Karl's. Pylon's last-message times leave out internal notes.
function issues(lists) {
  const at = (iso) => (iso ? Date.parse(iso) : NaN);
  const byNumber = new Map();
  for (const { group, connection } of lists) {
    for (const { node } of connection.edges ?? []) {
      if (!node?.ticketNumber) continue;
      // Without the assignee every issue would look unassigned and the bot would go quiet.
      if (!("assignee" in node)) throw new Error("Pylon's issue list no longer has assignees");
      const state = STATES[group] ?? STATES[node.customStatus?.slug] ?? group;
      if (state === "closed") continue;
      const messages = [
        { at_ms: at(node.latestCustomerMessageActivityAt), side: "customer" },
        { at_ms: at(node.latestVendorMessageActivityAt), side: "us" },
      ]
        .filter((m) => Number.isFinite(m.at_ms))
        .sort((a, b) => a.at_ms - b.at_ms);
      const updated = [node.latestActivityAt, node.updatedAt, node.createdAtTime]
        .map(at)
        .find(Number.isFinite);
      // Pylon sums up its linked tickets in productState; closed ones cover nothing.
      const links =
        node.productState === "closed"
          ? []
          : (node.productIssues ?? []).map((t) => t.key ?? t.link).filter(Boolean);
      byNumber.set(node.ticketNumber, {
        number: node.ticketNumber,
        title: node.title ?? "",
        customer: node.account?.name ?? "",
        state,
        updated_ms: updated ?? Date.now(),
        messages,
        links,
        url: `https://app.usepylon.com/issues?issueNumber=${node.ticketNumber}`,
        mine: Boolean(node.assignee),
        team: node.team?.name ?? null,
      });
    }
  }
  return [...byNumber.values()];
}
