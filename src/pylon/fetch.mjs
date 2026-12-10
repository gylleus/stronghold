// Pylon watch's read-only fetch, run by `ego-browser nodejs` in Karl's Ego Lite.
// It opens its own space, loads Pylon's issue views and reads what the app shows, prints one
// result line and always closes the space. It never clicks, types, submits or changes
// anything in Pylon, and never reads cookies or tokens.

const MARK = "PYLON_WATCH_RESULT ";

// Pylon's web app names issue states differently from its public API (from the app's own
// `issues` module); Stronghold uses the public names.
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
  await page.goto("https://app.usepylon.com/issues", { timeout: 60000 });
  // A signed-out session is sent to /signin by the app itself, after the first load.
  await new Promise((resolve) => setTimeout(resolve, 4000));
  const url = await page.evaluate(() => location.href);
  if (url.includes("/signin")) {
    result = { signed_in: false };
  } else {
    result = { signed_in: true, issues: await loadIssues(page) };
  }
} catch (error) {
  result = { signed_in: true, error: String(error?.message ?? error).slice(0, 300) };
} finally {
  await task.finish({ keep: [] });
}
console.log(MARK + JSON.stringify(result));

// The open issues assigned to Karl or his team, in Stronghold's shape:
// { number, title, customer, state, updated_ms, messages: [{ at_ms, side }], links, url },
// with `state` passed through STATES and `side` one of customer, us or internal.
async function loadIssues(page) {
  // The app reads Pylon through GraphQL at graph.usepylon.com. Which views and fields carry
  // the assignee, the last message and its author is mapped once Ego Lite is signed in.
  throw new Error(
    `Pylon's issue data is not mapped yet (${Object.keys(STATES).length} states known)`,
  );
}
