const GATE = "Land gate";
const GATE_WORKFLOW = "Land";
const ACTIONS_APP = "github-actions";
const ANCHOR_WORKFLOW = "Conventions";
const ANCHOR_EVENT = "pull_request";
const RETIRED_WORKFLOWS = new Map([["Linked issue", "pull_request_target"]]);
const ISSUE_EXEMPT_BOTS = new Set(["dependabot"]);
const TRUSTED = "vouch:trusted";
const GREPTILE_APP = "greptile-apps";
const GREPTILE_CHECK = "Greptile Review";
const HOLD = "hold";
const LAND = "land";
const GREPTILE_WAIVED = "greptile-waived";
const VISUAL_PROOF_WAIVED = "visual-proof-waived";
const UNVOUCHED = "vouch:unvouched";
const DENOUNCED = "vouch:denounced";
const LABEL_SPECS = [
  { name: LAND, color: "0e8a16", description: "The author says this PR is done: the Land gate may pass and auto-merge may land it" },
  { name: HOLD, color: "d93f0b", description: "Don't merge yet: the Land gate fails while this label is on" },
  { name: GREPTILE_WAIVED, color: "ededed", description: "Land without a Greptile review of the head" },
  { name: VISUAL_PROOF_WAIVED, color: "ededed", description: "Land a change to UI files without before/after screenshots or a video" },
];
const FAILED_CONCLUSIONS = new Set(["FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "STALE"]);
const FAILED_STATES = new Set(["FAILURE", "ERROR"]);
const PENDING_STATES = new Set(["PENDING", "EXPECTED"]);
const CONTEXT_PAGE = 100;
const SUITE_PAGE = 100;
const LABEL_PAGE = 100;
const SWEEP_PAGE = 20;
const LIST_PAGE = 100;
const TITLE_LIMIT = 120;
const CLOSING_PAGE = 100;
const BODY_REFERENCE_LIMIT = 100;
const MAX_ISSUE_NUMBER = 2147483647;
const CLOSING_REFERENCE = /(?:^|[^A-Za-z0-9_])(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?[^\S\n]+#(\d+)/gim;
const NO_ISSUE = "Closes no issue";
const ISSUE_UNCHECKED = "Couldn't check which issue it closes";
const HEAD_UNREAD = "Couldn't read this head's pull requests";
const GATE_UNCONFIRMED = "The Land gate hasn't written this verdict on the head yet";
const NO_PROOF = "Missing before/after visual proof for UI changes";
const ONE_SIDE = "Only one screenshot for UI changes";
const PROOF_UNCHECKED = "Couldn't check whether it changes UI files";
const UNPAGED = "GitHub said more changed files follow but gave no cursor that reaches them";
const FILE_PAGE = 100;
const FILE_PAGES = 10;
const NAMED_FILES = 3;
const UI_AREAS = [
  { prefix: "crates/ardia-ui/src/", kinds: /\.rs$/ },
  { prefix: "crates/ardia-theme/src/", kinds: /\.rs$/ },
  { prefix: "apps/browser/src/components/", kinds: /\.(?:[cm]?[jt]sx?|css|svg|png)$/ },
  { prefix: "apps/phone/src/", kinds: /\.[cm]?[jt]sx?$/ },
  { prefix: "apps/phone/assets/", kinds: /\.(?:png|jpe?g|webp|gif|svg|ttf|otf)$/ },
  { prefix: "apps/phone/ios/", kinds: /\.(?:swift|storyboard|xib|png|jpe?g|webp|svg)$/ },
  { prefix: "apps/phone/android/", kinds: /\.(?:kt|java|png|jpe?g|webp|svg)$|\/res\/(?:layout|drawable|values|color|anim|menu|navigation|mipmap|font)[^/]*\/[^/]+\.xml$/ },
  { prefix: "apps/site/src/", kinds: /\.(?:astro|[cm]?[jt]sx?|css|svg|png|jpe?g|webp|gif|avif|woff2?|ttf|otf)$/, skip: /^apps\/site\/src\/(?:content\/release-notes\/|pages\/.*\.(?:txt|xml)\.ts$)/ },
];
const TEST_PATH = /(?:^|\/)(?:tests?|__tests__|__snapshots__|androidTest)\/|(?:^|\/)tests\.rs$|\.(?:test|spec)\.[^/]+$|_tests?\.rs$|Tests?\.(?:swift|kt|java)$/;
const FENCE_OPEN = /^(`{3,}|~{3,})(.*)$/;
const FENCE_CLOSE = /^(`{3,}|~{3,})[ \t]*$/;
const QUOTE_MARKS = /^(?: {0,3}>[ \t]?)+/;
const LIST_MARKER = /^(?:[-+*]|\d{1,9}[.)])(?=[ \t]|$)/;
const BLOCK_START = /^(?:#{1,6}(?:[ \t]|$)|(?:\*[ \t]*){3,}$|(?:-[ \t]*){3,}$|(?:_[ \t]*){3,}$)/;
const ASCII_PUNCT = /^[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]$/;
const TRAILING_PUNCT = new Set([".", ",", ";", ":", "!", "?", "*", "_", "~"]);
const LINK = /https?:\/\/(?:[^\s<>"'()[\]{}|\\^`]|\([^\s<>"'()[\]{}|\\^`]*\))+/gi;
const VIDEO_ELEMENT = /<video\b[^<>]*(?:>(?:[^<]|<(?!\/video[\s>]))*(?:<\/video[^<>]*>?)?)?/gi;
const ELEMENT_SOURCE = /\bsrc[ \t\n]*=[ \t\n]*["']?(https?:\/\/[^\s"'<>]+)/gi;
const MARKDOWN_IMAGE = /!\[[^[\]\n]*\]\([ \t]*<?(https?:\/\/(?:[^\s<>()]|\([^\s<>()]*\))+)(?:>)?(?:[ \t]+(?:"[^"\n]*"|'[^'\n]*'))?[ \t]*\)?/g;
const HTML_IMAGE = /<img\b[^<>]*>?/gi;
const VIDEO_FILE = /\.(?:mp4|m4v|mov|webm|gif)$/i;
const IMAGE_FILE = /\.(?:png|jpe?g|webp|avif|heic)$/i;
const ATTACHMENT_HOSTS = new Set(["user-images.githubusercontent.com", "private-user-images.githubusercontent.com"]);
const USER_ATTACHMENT_PATH = /^\/user-attachments\/assets\/[0-9a-f-]+\/?$/i;
const REPO_ATTACHMENT_PATH = /^\/([^/]+\/[^/]+)\/assets\/\d+\/[0-9a-f-]+\/?$/i;
const RAW_MEDIA_PATH = /^\/([^/]+\/[^/]+)\/(?:refs\/heads\/)?media\/.+/i;
const GITHUB_MEDIA_PATH = /^\/([^/]+\/[^/]+)\/(?:raw|blob)\/media\/.+/i;
const LFS_MEDIA_PATH = /^\/media\/([^/]+\/[^/]+)\/media\/.+/i;
const BADGE_HOSTS = new Set(["img.shields.io", "shields.io", "badgen.net", "badge.fury.io", "codecov.io", "app.codecov.io", "coveralls.io", "api.netlify.com", "sonarcloud.io", "app.codacy.com", "api.codacy.com", "snyk.io", "deepscan.io", "circleci.com", "dl.circleci.com", "travis-ci.com", "travis-ci.org", "api.securityscorecards.dev", "www.bestpractices.dev", "bestpractices.coreinfrastructure.org", "deploy.workers.cloudflare.com", "gitpod.io", "api.star-history.com", "contrib.rocks"]);
const BADGE_PATH = /(?:^|\/)badges?(?:\.[a-z]+)?(?:\/|$)/i;
const REVIEW_BOT_ASSETS = /^\/(?:coderabbit|greptile)/i;
const BUTTON_HOSTS = new Set(["vercel.com", "www.vercel.com"]);
const SWEEP_DAYS = 3;
const DAY_MS = 24 * 60 * 60 * 1000;
const STATE_ORDER = { success: 0, pending: 1, failure: 2 };

const CONTEXT_FIELDS = `
  pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun { databaseId name status conclusion title checkSuite { databaseId app { slug } workflowRun { databaseId event workflow { name } } } }
    ... on StatusContext { context state }
  }`;

const SUITE_FIELDS = `checkSuites(first: ${SUITE_PAGE}) { totalCount nodes { databaseId status conclusion app { slug } workflowRun { databaseId event workflow { name } } } }`;

const ISSUE_FIELDS = `baseRefName baseRefOid body author { __typename login } baseRepository { nameWithOwner defaultBranchRef { name } } closingIssuesReferences(first: ${CLOSING_PAGE}) { totalCount nodes { number repository { nameWithOwner } } }`;

const VISUAL_FIELDS = `files(first: ${FILE_PAGE}) { totalCount pageInfo { hasNextPage endCursor } nodes { path } }`;

const FACT_FIELDS = `${ISSUE_FIELDS} ${VISUAL_FIELDS}`;

const PULL_FIELDS = `
  number state isDraft headRefOid updatedAt ${FACT_FIELDS}
  labels(first: ${LABEL_PAGE}) { totalCount nodes { name } }
  commits(last: 1) { nodes { commit { oid ${SUITE_FIELDS} statusCheckRollup { contexts(first: ${CONTEXT_PAGE}, after: $after) { ${CONTEXT_FIELDS} } } } } }`;

const PULL_QUERY = `query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { ${PULL_FIELDS} } }
}`;

const SWEEP_QUERY = `query($owner: String!, $name: String!, $cursor: String, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: ${SWEEP_PAGE}, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
      pageInfo { hasNextPage endCursor }
      nodes { ${PULL_FIELDS} }
    }
  }
}`;

const LIST_QUERY = `query($owner: String!, $name: String!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: ${LIST_PAGE}, after: $cursor) {
      pageInfo { hasNextPage endCursor }
      nodes { number headRefOid updatedAt autoMergeRequest { enabledAt } }
    }
  }
}`;

const FILES_QUERY = `query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { headRefOid baseRefOid files(first: ${FILE_PAGE}, after: $after) { totalCount pageInfo { hasNextPage endCursor } nodes { path } } } }
}`;

const HEAD_PULLS_QUERY = `query($owner: String!, $name: String!, $sha: GitObjectID!) {
  repository(owner: $owner, name: $name) {
    object(oid: $sha) { ... on Commit { associatedPullRequests(first: 50) { nodes { number state headRefOid } } } }
  }
}`;

function normalizeContext(node) {
  if (!node) return null;
  if (node.__typename === "CheckRun") {
    const suite = node.checkSuite || {};
    const run = suite.workflowRun || null;
    return {
      kind: "check",
      id: node.databaseId || 0,
      suiteId: suite.databaseId || 0,
      app: (suite.app && suite.app.slug) || "",
      workflow: (run && run.workflow && run.workflow.name) || "",
      event: (run && run.event) || "",
      runId: (run && run.databaseId) || 0,
      name: node.name || "",
      status: node.status || "",
      conclusion: node.conclusion || "",
      title: node.title || "",
    };
  }
  if (node.__typename === "StatusContext") return { kind: "status", name: node.context || "", state: node.state || "" };
  return null;
}

function normalizeSuite(node) {
  if (!node) return null;
  const run = node.workflowRun || null;
  return {
    id: node.databaseId || 0,
    status: node.status || "",
    conclusion: node.conclusion || "",
    app: (node.app && node.app.slug) || "",
    workflow: (run && run.workflow && run.workflow.name) || "",
    event: (run && run.event) || "",
    runId: (run && run.databaseId) || 0,
    hasRun: Boolean(run),
  };
}

function isGateRun(context) {
  return context.kind === "check" && context.app === ACTIONS_APP && context.name === GATE;
}

function isOwnWorkflow(context) {
  return context.app === ACTIONS_APP && context.workflow === GATE_WORKFLOW;
}

function isRetired(context) {
  return context.app === ACTIONS_APP && RETIRED_WORKFLOWS.has(context.workflow) && RETIRED_WORKFLOWS.get(context.workflow) === context.event;
}

function label(context) {
  return context.workflow ? `${context.workflow} / ${context.name}` : context.name;
}

function latestContexts(contexts) {
  const newestSuite = new Map();
  for (const context of contexts) {
    if (!context || context.kind !== "check" || context.app !== ACTIONS_APP || !context.workflow) continue;
    const key = `${context.workflow}\u0000${context.event}`;
    newestSuite.set(key, Math.max(newestSuite.get(key) || 0, context.suiteId || 0));
  }
  contexts = contexts.filter((context) => !context || context.kind !== "check" || context.app !== ACTIONS_APP || !context.workflow || (context.suiteId || 0) === newestSuite.get(`${context.workflow}\u0000${context.event}`));
  const groups = new Map();
  for (const context of contexts) {
    if (!context || isGateRun(context) || (context.kind === "check" && (isOwnWorkflow(context) || isRetired(context)))) continue;
    const key = context.kind === "check" ? `check\u0000${context.app}\u0000${context.workflow}\u0000${context.name}` : `status\u0000${context.name}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(context);
  }
  const latest = [];
  for (const group of groups.values()) {
    if (group[0].kind === "status") {
      latest.push(group[group.length - 1]);
      continue;
    }
    const newest = group.reduce((best, context) => (context.id > best.id ? context : best));
    latest.push(...group.filter((context) => context === newest || (newest.suiteId && context.suiteId === newest.suiteId)));
  }
  return latest;
}

function latestGateRun(contexts) {
  let gate = null;
  for (const context of contexts) {
    if (context && isGateRun(context) && (!gate || context.id > gate.id)) gate = context;
  }
  return gate;
}

function closingIssueNumbers(body) {
  const numbers = new Set();
  for (const match of String(body || "").matchAll(CLOSING_REFERENCE)) numbers.add(Number(match[1]));
  return [...numbers].sort((a, b) => a - b);
}

function issueFacts(node) {
  const author = node && node.author;
  if (author && author.__typename === "Bot" && ISSUE_EXEMPT_BOTS.has(author.login)) return { state: "exempt" };
  const references = node && node.closingIssuesReferences;
  const here = node && node.baseRepository && node.baseRepository.nameWithOwner;
  const defaultBranch = node && node.baseRepository && node.baseRepository.defaultBranchRef && node.baseRepository.defaultBranchRef.name;
  const unavailable = { state: "unknown", detail: "its closing issue references weren't read" };
  if (!references || !Array.isArray(references.nodes) || !Number.isInteger(references.totalCount) || references.totalCount < 0 || typeof node.baseRefName !== "string" || !defaultBranch || !here) return unavailable;
  const linked = references.nodes.filter((issue) => issue && Number.isInteger(issue.number) && issue.number > 0 && issue.repository && issue.repository.nameWithOwner === here).map((issue) => issue.number);
  if (linked.length) return { state: "linked", numbers: linked };
  if (node.baseRefName === defaultBranch) return references.totalCount > 0 ? { state: "unreadable", count: references.totalCount } : { state: "missing" };
  if (typeof node.body !== "string") return unavailable;
  const numbers = closingIssueNumbers(node.body).filter((number) => number > 0 && number <= MAX_ISSUE_NUMBER);
  if (!numbers.length) return { state: "missing", base: node.baseRefName };
  return { state: "lookup", base: node.baseRefName, numbers };
}

function issueQuery(numbers) {
  const fields = numbers.map((number, index) => `i${index}: issueOrPullRequest(number: ${number}) { __typename }`);
  return `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${fields.join(" ")} } }`;
}

async function readIssueKinds(github, repo, numbers) {
  let data;
  const missing = new Set();
  try {
    data = await github.graphql(issueQuery(numbers), { owner: repo.owner, name: repo.repo });
  } catch (error) {
    const errors = error && Array.isArray(error.errors) ? error.errors : [];
    const aliases = new Set(numbers.map((_, index) => `i${index}`));
    if (!errors.length || !error.data || !errors.every((item) => item && item.type === "NOT_FOUND" && item.path?.length === 2 && item.path[0] === "repository" && aliases.has(item.path[1]))) throw error;
    for (const item of errors) missing.add(item.path[1]);
    data = error.data;
  }
  const repository = (data && data.repository) || {};
  return numbers.map((_, index) => {
    const alias = `i${index}`;
    const kind = repository[alias]?.__typename;
    if (kind === "Issue" || kind === "PullRequest") return kind;
    return missing.has(alias) && repository[alias] === null ? "Missing" : "Unknown";
  });
}

async function resolveIssue(github, repo, pull, cache = new Map()) {
  if (!pull || !pull.issue || pull.issue.state !== "lookup") return pull;
  const { base, numbers } = pull.issue;
  const checked = numbers.slice(0, BODY_REFERENCE_LIMIT);
  const key = checked.join(",");
  if (!cache.has(key)) cache.set(key, readIssueKinds(github, repo, checked));
  let kinds;
  try {
    kinds = await cache.get(key);
  } catch (error) {
    return { ...pull, issue: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
  }
  const issues = checked.filter((number, index) => kinds[index] === "Issue");
  if (issues.length) return { ...pull, issue: { state: "linked", numbers: issues } };
  if (kinds.includes("Unknown")) return { ...pull, issue: { state: "unknown", detail: "GitHub didn't return every issue lookup result" } };
  const why = checked.map((number, index) => (kinds[index] === "PullRequest" ? `#${number} is a pull request` : `#${number} doesn't exist`));
  if (numbers.length > checked.length) why.push(`it names ${numbers.length} and only the ${BODY_REFERENCE_LIMIT} lowest-numbered were checked`);
  return { ...pull, issue: { state: "missing", base, why } };
}

function issueReason(issue) {
  if (!issue || issue.state === "unknown" || issue.state === "lookup") {
    const detail = issue && issue.state === "unknown" ? issue.detail : "its description's references weren't looked up";
    return { wait: `${ISSUE_UNCHECKED}: ${detail}` };
  }
  if (issue.state === "linked" || issue.state === "exempt") return {};
  if (issue.state === "unreadable") return { fail: `${NO_ISSUE} here: GitHub counts ${issue.count} closing issue(s), none of them an issue the gate can read in this repository` };
  if (!issue.base) return { fail: `${NO_ISSUE}: open one first, then put \`Closes #<issue>\` in the PR description (CONTRIBUTING.md, Pull requests)` };
  const why = issue.why && issue.why.length ? ` (${issue.why.join(", ")})` : "";
  return { fail: `${NO_ISSUE}: it's based on \`${issue.base}\`, where GitHub links none, so its description needs \`Closes #<issue>\` naming an issue in this repository${why}` };
}

function isUiFile(file) {
  if (typeof file !== "string" || TEST_PATH.test(file)) return false;
  return UI_AREAS.some((area) => file.startsWith(area.prefix) && area.kinds.test(file) && !(area.skip && area.skip.test(file)));
}

function indentOf(text) {
  let width = 0;
  let index = 0;
  while (index < text.length && (text[index] === " " || text[index] === "\t")) {
    width = text[index] === "\t" ? width + 4 - (width % 4) : width + 1;
    index += 1;
  }
  return { width, rest: text.slice(index) };
}

function visibleInline(text) {
  const runs = [];
  for (const match of text.matchAll(/`+/g)) runs.push({ start: match.index, end: match.index + match[0].length, length: match[0].length });
  const byLength = new Map();
  runs.forEach((run, index) => {
    if (!byLength.has(run.length)) byLength.set(run.length, []);
    byLength.get(run.length).push(index);
  });
  const pointers = new Map();
  const pieces = [];
  let from = 0;
  let at = 0;
  let run = 0;
  let comment = text.indexOf("<!--");
  let unclosed = false;
  for (;;) {
    while (run < runs.length && runs[run].start < at) run += 1;
    if (comment !== -1 && comment < at) comment = text.indexOf("<!--", at);
    const tick = run < runs.length ? runs[run].start : Infinity;
    const open = comment === -1 || unclosed ? Infinity : comment;
    if (tick === Infinity && open === Infinity) break;
    if (open < tick) {
      const close = text.indexOf("-->", open + 2);
      if (close === -1) {
        unclosed = true;
        continue;
      }
      pieces.push(text.slice(from, open), " ");
      from = at = close + 3;
      continue;
    }
    const opener = runs[run];
    const same = byLength.get(opener.length);
    let next = pointers.get(opener.length) || 0;
    while (next < same.length && same[next] <= run) next += 1;
    pointers.set(opener.length, next);
    if (next < same.length) {
      pieces.push(text.slice(from, opener.start), " ");
      from = at = runs[same[next]].end;
    } else at = opener.end;
  }
  pieces.push(text.slice(from));
  return pieces.join("");
}

function isBlockInterrupt(rest) {
  if (!rest) return true;
  if (rest.startsWith("<!--") || BLOCK_START.test(rest) || LIST_MARKER.test(rest)) return true;
  const fence = FENCE_OPEN.exec(rest);
  return Boolean(fence && !(fence[1][0] === "`" && fence[2].includes("`")));
}

function consumeLinkRefDef(lines, start, base, firstRest = null) {
  const at = (index) => {
    if (index >= lines.length) return null;
    if (index === start && firstRest !== null) return { width: base, rest: firstRest };
    const { width, rest } = indentOf(lines[index]);
    return { width, rest };
  };
  let line = start;
  let cur = at(line);
  if (!cur || cur.width - base >= 4 || !cur.rest.startsWith("[")) return -1;
  let pos = 1;
  let labelLen = 0;
  let hasNonSpace = false;
  let closed = false;
  for (;;) {
    while (pos < cur.rest.length) {
      const ch = cur.rest[pos];
      if (ch === "\\" && pos + 1 < cur.rest.length && ASCII_PUNCT.test(cur.rest[pos + 1])) {
        hasNonSpace = true;
        labelLen += 2;
        if (labelLen > 999) return -1;
        pos += 2;
        continue;
      }
      if (ch === "[") return -1;
      if (ch === "]") {
        pos += 1;
        closed = true;
        break;
      }
      if (ch !== " " && ch !== "\t") hasNonSpace = true;
      labelLen += 1;
      if (labelLen > 999) return -1;
      pos += 1;
    }
    if (closed) break;
    line += 1;
    cur = at(line);
    if (!cur || !cur.rest || (cur.width - base < 4 && isBlockInterrupt(cur.rest))) return -1;
    labelLen += 1;
    if (labelLen > 999) return -1;
    pos = 0;
  }
  if (!hasNonSpace || cur.rest[pos] !== ":") return -1;
  pos += 1;
  const skipSpace = () => {
    while (pos < cur.rest.length && (cur.rest[pos] === " " || cur.rest[pos] === "\t")) pos += 1;
  };
  skipSpace();
  if (pos === cur.rest.length) {
    line += 1;
    cur = at(line);
    if (!cur || !cur.rest || (cur.width - base < 4 && isBlockInterrupt(cur.rest))) return -1;
    pos = 0;
  }
  if (cur.rest[pos] === "<") {
    pos += 1;
    let ended = false;
    while (pos < cur.rest.length) {
      const ch = cur.rest[pos];
      if (ch === "\\" && pos + 1 < cur.rest.length && ASCII_PUNCT.test(cur.rest[pos + 1])) {
        pos += 2;
        continue;
      }
      if (ch === "<") return -1;
      if (ch === ">") {
        pos += 1;
        ended = true;
        break;
      }
      pos += 1;
    }
    if (!ended) return -1;
  } else {
    const destStart = pos;
    let depth = 0;
    while (pos < cur.rest.length) {
      const ch = cur.rest[pos];
      if (ch === " " || ch === "\t" || ch.charCodeAt(0) < 0x20 || ch.charCodeAt(0) === 0x7f) break;
      if (ch === "\\" && pos + 1 < cur.rest.length && ASCII_PUNCT.test(cur.rest[pos + 1])) {
        pos += 2;
        continue;
      }
      if (ch === "(") depth += 1;
      else if (ch === ")") {
        if (depth === 0) return -1;
        depth -= 1;
      }
      pos += 1;
    }
    if (pos === destStart || depth !== 0) return -1;
  }
  const destLine = line;
  const beforeGap = pos;
  skipSpace();
  const destEndsLine = pos === cur.rest.length;
  const hadSpace = pos > beforeGap;
  let titleLine = line;
  let titleCur = cur;
  let titlePos = pos;
  let canTitle = hadSpace;
  if (destEndsLine) {
    titleLine = line + 1;
    titleCur = at(titleLine);
    if (titleCur && titleCur.rest && !(titleCur.width - base < 4 && isBlockInterrupt(titleCur.rest))) {
      titlePos = 0;
      canTitle = true;
    } else return destLine + 1;
  }
  if (canTitle && (titleCur.rest[titlePos] === "\"" || titleCur.rest[titlePos] === "'" || titleCur.rest[titlePos] === "(")) {
    const open = titleCur.rest[titlePos];
    const close = open === "(" ? ")" : open;
    titlePos += 1;
    let titleClosed = false;
    for (;;) {
      while (titlePos < titleCur.rest.length) {
        const ch = titleCur.rest[titlePos];
        if (ch === "\\" && titlePos + 1 < titleCur.rest.length && ASCII_PUNCT.test(titleCur.rest[titlePos + 1])) {
          titlePos += 2;
          continue;
        }
        if (open === "(" && ch === "(") break;
        if (ch === close) {
          titlePos += 1;
          titleClosed = true;
          break;
        }
        titlePos += 1;
      }
      if (titleClosed || (open === "(" && titlePos < titleCur.rest.length && titleCur.rest[titlePos] === "(")) break;
      titleLine += 1;
      titleCur = at(titleLine);
      if (!titleCur || !titleCur.rest || (titleCur.width - base < 4 && isBlockInterrupt(titleCur.rest))) break;
      titlePos = 0;
    }
    if (titleClosed) {
      while (titlePos < titleCur.rest.length && (titleCur.rest[titlePos] === " " || titleCur.rest[titlePos] === "\t")) titlePos += 1;
      if (titlePos === titleCur.rest.length) return titleLine + 1;
    }
  }
  return destEndsLine ? destLine + 1 : -1;
}

function visibleText(body) {
  const kept = [];
  let paragraph = [];
  let fence = null;
  let comment = false;
  let flow = "none";
  let listIndent = -1;
  let afterBlank = true;
  const flush = () => {
    if (paragraph.length) kept.push(visibleInline(paragraph.join("\n")));
    paragraph = [];
  };
  const openFence = (text, base) => {
    const match = FENCE_OPEN.exec(text);
    if (!match || (match[1][0] === "`" && match[2].includes("`"))) return false;
    flush();
    fence = { mark: match[1][0], length: match[1].length, base };
    flow = "none";
    return true;
  };
  const lines = String(body || "").split(/\r\n?|\n/).map((raw) => raw.replace(QUOTE_MARKS, ""));
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    const { width, rest } = indentOf(line);
    if (comment) {
      if (line.includes("-->")) comment = false;
      continue;
    }
    if (fence) {
      const close = FENCE_CLOSE.exec(rest);
      if (close && width - fence.base <= 3 && close[1][0] === fence.mark && close[1].length >= fence.length) fence = null;
      continue;
    }
    if (!rest) {
      flush();
      flow = "none";
      afterBlank = true;
      continue;
    }
    const marker = LIST_MARKER.exec(rest);
    let base = 0;
    if (listIndent >= 0) {
      if (width >= listIndent) base = listIndent;
      else if (afterBlank && !marker) listIndent = -1;
    }
    afterBlank = false;
    if (width - base >= 4) {
      if (flow === "paragraph") paragraph.push(rest);
      else flow = "code";
      continue;
    }
    if (rest.startsWith("<!--")) {
      flush();
      flow = "none";
      comment = !rest.slice(2).includes("-->");
      continue;
    }
    if (openFence(rest, width)) continue;
    if (flow !== "paragraph") {
      const afterRef = consumeLinkRefDef(lines, index, base);
      if (afterRef > index) {
        flush();
        flow = "none";
        index = afterRef - 1;
        continue;
      }
    }
    if (BLOCK_START.test(rest)) {
      flush();
      kept.push(visibleInline(rest));
      flow = "none";
      continue;
    }
    if (marker) {
      flush();
      const after = indentOf(rest.slice(marker[0].length));
      const gap = after.rest && after.width <= 4 ? after.width : 1;
      listIndent = width + marker[0].length + gap;
      if (openFence(after.rest, listIndent)) continue;
      const afterRef = consumeLinkRefDef(lines, index, listIndent, after.rest);
      if (afterRef > index) {
        flow = "none";
        index = afterRef - 1;
        continue;
      }
      paragraph.push(after.rest);
      flow = after.rest ? "paragraph" : "none";
      continue;
    }
    paragraph.push(rest);
    flow = "paragraph";
  }
  flush();
  return kept.join("\n");
}

function parsedLink(link) {
  try {
    return new URL(link);
  } catch {
    return null;
  }
}

function isBadge(url) {
  const host = url.hostname.toLowerCase();
  if (BADGE_HOSTS.has(host) || host.endsWith(".shields.io") || host.startsWith("greptile-static-assets.")) return true;
  if (host === "storage.googleapis.com" && REVIEW_BOT_ASSETS.test(url.pathname)) return true;
  if (BUTTON_HOSTS.has(host) && /^\/(?:new\/clone|button)/i.test(url.pathname)) return true;
  return BADGE_PATH.test(url.pathname);
}

function sameRepo(found, repoName) {
  return !repoName || found.toLowerCase() === repoName.toLowerCase();
}

function isAttachment(url, repoName) {
  if (url.hostname.toLowerCase() !== "github.com") return false;
  if (USER_ATTACHMENT_PATH.test(url.pathname)) return true;
  const match = REPO_ATTACHMENT_PATH.exec(url.pathname);
  return Boolean(match && sameRepo(match[1], repoName));
}

function isRepoMedia(url, repoName) {
  const host = url.hostname.toLowerCase();
  const match =
    host === "raw.githubusercontent.com"
      ? RAW_MEDIA_PATH.exec(url.pathname)
      : host === "github.com"
        ? GITHUB_MEDIA_PATH.exec(url.pathname)
        : host === "media.githubusercontent.com"
          ? LFS_MEDIA_PATH.exec(url.pathname)
          : null;
  return Boolean(match && sameRepo(match[1], repoName));
}

function proofUrl(link) {
  const url = parsedLink(link);
  return url && url.protocol === "https:" && !isBadge(url) ? url : null;
}

function embeddedKind(link, repoName) {
  const url = proofUrl(link);
  if (!url) return "";
  const host = url.hostname.toLowerCase();
  if (isAttachment(url, repoName)) return "image";
  if (ATTACHMENT_HOSTS.has(host)) return VIDEO_FILE.test(url.pathname) ? "video" : "image";
  if (isRepoMedia(url, repoName)) {
    if (VIDEO_FILE.test(url.pathname)) return "video";
    if (IMAGE_FILE.test(url.pathname)) return "image";
  }
  return "";
}

function linkedKind(link, repoName) {
  const url = proofUrl(link);
  if (!url) return "";
  const host = url.hostname.toLowerCase();
  if (isAttachment(url, repoName)) return "video";
  if (ATTACHMENT_HOSTS.has(host)) return VIDEO_FILE.test(url.pathname) ? "video" : "image";
  if (isRepoMedia(url, repoName)) {
    if (VIDEO_FILE.test(url.pathname)) return "video";
    if (IMAGE_FILE.test(url.pathname)) return "image";
  }
  return "";
}

function trimTrailingPunct(text) {
  let end = text.length;
  while (end > 0 && TRAILING_PUNCT.has(text[end - 1])) end -= 1;
  return text.slice(0, end);
}

function mediaKey(link) {
  const url = parsedLink(link);
  if (!url) return link;
  let pathname = url.pathname;
  try {
    pathname = decodeURIComponent(pathname);
  } catch {
    pathname = pathname.replace(/%28/gi, "(").replace(/%29/gi, ")");
  }
  return `${url.origin.toLowerCase()}${pathname}`;
}

function visualProof(body, repoName = "") {
  const media = new Map();
  const note = (link, kind, upgrade = false) => {
    const key = mediaKey(link);
    if (kind && (!media.has(key) || (upgrade && kind === "video"))) media.set(key, kind);
  };
  let text = visibleText(body);
  text = text.replace(VIDEO_ELEMENT, (element) => {
    for (const [, link] of element.matchAll(ELEMENT_SOURCE)) {
      if (linkedKind(link, repoName) === "video") note(link, "video", true);
    }
    return " ";
  });
  text = text.replace(MARKDOWN_IMAGE, (_, link) => (note(link, embeddedKind(link, repoName)), " "));
  text = text.replace(HTML_IMAGE, (element) => {
    for (const [, link] of element.matchAll(ELEMENT_SOURCE)) note(link, embeddedKind(link, repoName));
    return " ";
  });
  text = text.replace(LINK, (found) => {
    const link = trimTrailingPunct(found);
    note(link, linkedKind(link, repoName));
    return " ";
  });
  const kinds = [...media.values()];
  if (kinds.includes("video") || kinds.length >= 2) return "shown";
  if (kinds.length === 1) return /\bbefore\b/i.test(text) && /\bafter\b/i.test(text) ? "shown" : "single";
  return "none";
}

function uiFiles(nodes) {
  return nodes.map((file) => file && file.path).filter(isUiFile);
}

function labelNames(node) {
  const labels = node && node.labels;
  const list = Array.isArray(labels) ? labels : labels && Array.isArray(labels.nodes) ? labels.nodes.map((item) => item && item.name) : [];
  return list.filter((name) => typeof name === "string");
}

function isVisualExempt(node) {
  const author = node && node.author;
  return Boolean(author && author.__typename === "Bot" && ISSUE_EXEMPT_BOTS.has(author.login));
}

function visualFacts(node) {
  if (isVisualExempt(node)) return { state: "exempt" };
  if (labelNames(node).includes(VISUAL_PROOF_WAIVED)) return { state: "waived" };
  if (!node || typeof node.body !== "string") return { state: "unknown", detail: "its description wasn't read" };
  const repoName = (node.baseRepository && node.baseRepository.nameWithOwner) || "";
  const proof = visualProof(node.body, repoName);
  if (proof === "shown") return { state: "shown" };
  const files = node.files;
  if (!files || !Array.isArray(files.nodes)) return { state: "unknown", detail: "its changed files weren't read" };
  const info = files.pageInfo;
  const ui = uiFiles(files.nodes);
  if (ui.length) return { state: proof, files: ui.slice(0, NAMED_FILES), more: Boolean(info && info.hasNextPage) || ui.length > NAMED_FILES };
  const count = files.nodes.length;
  const total = Number.isInteger(files.totalCount) ? files.totalCount : null;
  if (!info) return total !== null && total <= count ? { state: "unneeded" } : { state: "unknown", detail: "its changed files past the first page weren't listed" };
  if (!info.hasNextPage) return total === null || count >= total ? { state: "unneeded" } : { state: "unknown", detail: "GitHub returned fewer changed files than it counted" };
  if (typeof info.endCursor !== "string" || !info.endCursor) return { state: "unknown", detail: UNPAGED };
  return { state: "lookup", proof, after: info.endCursor, count, total };
}

function shouldPageVisual(pull) {
  const labels = labelNames(pull);
  return !pull.isDraft && labels.includes(TRUSTED) && labels.includes(LAND) && !labels.includes(HOLD) && !labels.includes(UNVOUCHED) && !labels.includes(DENOUNCED);
}

function cachedVisual(cache, key, proof) {
  if (!cache || !key) return null;
  const entry = cache instanceof Map ? cache.get(key) : Object.hasOwn(cache, key) ? cache[key] : null;
  if (!entry) return null;
  if (entry.state === "unneeded") return { state: "unneeded" };
  if (entry.state === "ui") return { state: proof, files: entry.files, more: Boolean(entry.more) };
  if (entry.state === "overLimit") return { state: "unknown", detail: entry.detail };
  return null;
}

function storeVisual(cache, key, entry) {
  if (!cache || !key) return;
  if (cache instanceof Map) cache.set(key, entry);
  else cache[key] = entry;
}

async function resolveVisual(github, repo, pull, visualCache) {
  if (!pull || !pull.visual || pull.visual.state !== "lookup") return pull;
  if (isVisualExempt(pull)) return { ...pull, visual: { state: "exempt" } };
  if (labelNames(pull).includes(VISUAL_PROOF_WAIVED)) return { ...pull, visual: { state: "waived" } };
  if (!shouldPageVisual(pull)) return { ...pull, visual: { state: "unknown", detail: "its changed files past the first page wait until it is vouched and ready to land" } };
  const { proof } = pull.visual;
  const baseOid = pull.baseOid || pull.baseRefOid || "";
  const cacheKey = pull.head && baseOid ? `${pull.number}:${pull.head}:${baseOid}` : "";
  const hit = cachedVisual(visualCache, cacheKey, proof);
  if (hit) return { ...pull, visual: hit };
  let after = pull.visual.after;
  let count = Number.isInteger(pull.visual.count) ? pull.visual.count : 0;
  let total = Number.isInteger(pull.visual.total) ? pull.visual.total : null;
  const seen = new Set([after]);
  try {
    for (let page = 1; page < FILE_PAGES; page += 1) {
      const data = await github.graphql(FILES_QUERY, { owner: repo.owner, name: repo.repo, number: pull.number, after });
      const node = data && data.repository && data.repository.pullRequest;
      const files = node && node.files;
      if (!files || !Array.isArray(files.nodes)) return { ...pull, visual: { state: "unknown", detail: "its changed files weren't read" } };
      if (pull.head && node.headRefOid !== pull.head) return { ...pull, visual: { state: "unknown", detail: "its head moved while its changed files were read" } };
      if (baseOid && node.baseRefOid !== baseOid) return { ...pull, visual: { state: "unknown", detail: "its base moved while its changed files were read" } };
      if (Number.isInteger(files.totalCount)) {
        if (total !== null && files.totalCount !== total) return { ...pull, visual: { state: "unknown", detail: "GitHub changed its file count while paging changed files" } };
        total = files.totalCount;
      }
      const ui = uiFiles(files.nodes);
      if (ui.length) {
        const listed = ui.slice(0, NAMED_FILES);
        storeVisual(visualCache, cacheKey, { state: "ui", files: listed, more: true });
        return { ...pull, visual: { state: proof, files: listed, more: true } };
      }
      count += files.nodes.length;
      const info = files.pageInfo;
      if (!info) return { ...pull, visual: { state: "unknown", detail: "a page of its changed files came back without paging info" } };
      if (!info.hasNextPage) {
        if (total !== null && count < total) return { ...pull, visual: { state: "unknown", detail: "GitHub returned fewer changed files than it counted" } };
        storeVisual(visualCache, cacheKey, { state: "unneeded" });
        return { ...pull, visual: { state: "unneeded" } };
      }
      if (typeof info.endCursor !== "string" || !info.endCursor || seen.has(info.endCursor)) return { ...pull, visual: { state: "unknown", detail: UNPAGED } };
      seen.add(info.endCursor);
      after = info.endCursor;
    }
  } catch (error) {
    return { ...pull, visual: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
  }
  const detail = `it changes more than ${FILE_PAGE * FILE_PAGES} files`;
  storeVisual(visualCache, cacheKey, { state: "overLimit", detail });
  return { ...pull, visual: { state: "unknown", detail } };
}

async function resolveFacts(github, repo, pull, issueCache, visualCache) {
  return resolveVisual(github, repo, await resolveIssue(github, repo, pull, issueCache), visualCache);
}

function safeCode(text) {
  return `\`${String(text).replace(/[\r\n\t\x00-\x1f\x7f`]/g, " ")}\``;
}

function visualReason(visual, waived) {
  if (waived || (visual && ["shown", "unneeded", "exempt", "waived"].includes(visual.state))) return {};
  const waiver = `add \`${VISUAL_PROOF_WAIVED}\``;
  if (!visual || visual.state === "unknown" || visual.state === "lookup") {
    const detail = visual && visual.state === "unknown" ? visual.detail : "its changed files past the first page weren't read";
    return { wait: `${PROOF_UNCHECKED}: ${detail} (attach a video/screenshots in the PR body, or ${waiver})` };
  }
  const named = (visual.files || []).map(safeCode).join(", ");
  const changes = named ? `: it changes ${named}${visual.more ? " and more" : ""}` : "";
  if (visual.state === "single") return { fail: `${ONE_SIDE}: show before and after with a second screenshot, a video, or Before/After labels in the PR body, or ${waiver}${changes}` };
  return { fail: `${NO_PROOF} (attach a video/screenshots in the PR body or ${waiver})${changes}` };
}

function evaluate({ isDraft = false, labels = [], contexts = [], suites = [], complete = true, labelsComplete = true, suitesComplete = true, issue = null, visual = null }) {
  const names = new Set(labels);
  const failures = [];
  const waits = [];
  const closes = issueReason(issue);
  if (closes.fail) failures.push(closes.fail);
  if (closes.wait) waits.push(closes.wait);
  const shows = visualReason(visual, names.has(VISUAL_PROOF_WAIVED));
  if (shows.fail) failures.push(shows.fail);
  if (shows.wait) waits.push(shows.wait);
  if (names.has(HOLD)) failures.push(`On hold: remove the \`${HOLD}\` label to land`);
  if (!names.has(LAND)) failures.push(`Not in the merge queue: its author adds the \`${LAND}\` label (\`scripts/agent/land <pr>\`) once it's done`);
  if (names.has(DENOUNCED)) failures.push("The author is denounced");
  if (names.has(UNVOUCHED)) failures.push("An unvouched author's PR lands only by a maintainer's hand");
  else if (!names.has(TRUSTED) && !names.has(DENOUNCED)) waits.push("Vouch hasn't labelled the author yet");
  if (isDraft) waits.push("Draft: mark it ready for review");
  if (!complete) waits.push(`More than ${CONTEXT_PAGE} checks and the rest couldn't be read`);
  if (!labelsComplete) waits.push(`More than ${LABEL_PAGE} labels, so a hold could be missed`);
  if (!suitesComplete) waits.push(`More than ${SUITE_PAGE} check suites and the rest couldn't be read`);

  const waived = names.has(GREPTILE_WAIVED);
  const isGreptile = (context) => context.kind === "check" && context.app === GREPTILE_APP && context.name === GREPTILE_CHECK;
  const latest = latestContexts(contexts).filter((context) => !(waived && isGreptile(context)));
  const failed = new Set();
  const running = new Set();
  for (const context of latest) {
    if (context.kind === "check") {
      if (context.status !== "COMPLETED") running.add(label(context));
      else if (FAILED_CONCLUSIONS.has(context.conclusion)) failed.add(label(context));
    } else if (FAILED_STATES.has(context.state)) failed.add(label(context));
    else if (PENDING_STATES.has(context.state)) running.add(label(context));
  }
  const actionSuites = suites.filter((suite) => suite && suite.app === ACTIONS_APP && suite.hasRun && !isOwnWorkflow(suite) && !isRetired(suite));
  const newestSuites = new Map();
  for (const suite of actionSuites) {
    const key = `${suite.workflow}\u0000${suite.event}`;
    if (!newestSuites.has(key) || suite.id > newestSuites.get(key).id) newestSuites.set(key, suite);
  }
  const unfinished = [...newestSuites.values()].filter((suite) => suite.status !== "COMPLETED");
  for (const suite of newestSuites.values()) {
    if (suite.status !== "COMPLETED" || !FAILED_CONCLUSIONS.has(suite.conclusion)) continue;
    const workflow = suite.workflow || "a workflow";
    if (suite.conclusion === "STARTUP_FAILURE") failed.add(`${workflow} didn't start (${suite.runId ? `run ${suite.runId}: ` : ""}a workflow file error or an Actions policy stops a run before its jobs)`);
    else if (!latest.some((context) => context.kind === "check" && context.suiteId === suite.id)) failed.add(`${workflow} (no jobs ran)`);
  }
  const runningWorkflows = new Set(latest.filter((context) => context.kind === "check" && context.status !== "COMPLETED").map((context) => context.workflow));
  for (const suite of unfinished) if (!runningWorkflows.has(suite.workflow)) running.add(`${suite.workflow || "a workflow"} (starting)`);
  if (failed.size) failures.push(`Failed: ${[...failed].sort().join(", ")}`);
  if (running.size) waits.push(`Running: ${[...running].sort().join(", ")}`);

  const anchor = latest.filter((context) => context.kind === "check" && context.app === ACTIONS_APP && context.workflow === ANCHOR_WORKFLOW && context.event === ANCHOR_EVENT);
  if (!anchor.length) waits.push(`${ANCHOR_WORKFLOW} hasn't started on this head (a fork's workflows wait for a maintainer's approval)`);
  else if (anchor.every((context) => context.status === "COMPLETED") && !anchor.some((context) => context.conclusion === "SUCCESS")) failures.push(`${ANCHOR_WORKFLOW} didn't run on this head`);

  if (!waived) {
    const greptile = latest.filter(isGreptile);
    if (!greptile.length) waits.push(`Greptile hasn't reviewed this head (add \`${GREPTILE_WAIVED}\` to land without it)`);
    else if (greptile.every((context) => context.status === "COMPLETED") && !greptile.every((context) => context.conclusion === "SUCCESS")) {
      const conclusion = greptile.map((context) => context.conclusion || "no result").join(", ").toLowerCase();
      failures.push(`Greptile's review ended ${conclusion}: ask it to review again, or add \`${GREPTILE_WAIVED}\``);
    }
  }

  const state = failures.length ? "failure" : waits.length ? "pending" : "success";
  return { state, reasons: [...failures, ...waits] };
}

function confirmedVerdict(verdict, contexts) {
  if (verdict.state !== "success") return verdict;
  const written = latestGateRun(contexts || []);
  if (written && written.status === "COMPLETED" && written.conclusion === "SUCCESS") return verdict;
  return { state: "pending", reasons: [GATE_UNCONFIRMED] };
}

function combineVerdicts(entries) {
  if (entries.length === 1) return entries[0][1];
  let state = "success";
  const reasons = [];
  for (const [number, verdict] of entries) {
    if (STATE_ORDER[verdict.state] > STATE_ORDER[state]) state = verdict.state;
    for (const reason of verdict.reasons) reasons.push(`#${number}: ${reason}`);
  }
  return { state, reasons };
}

function gateTitle(verdict) {
  if (verdict.state === "success") return "Ready to land";
  const first = verdict.reasons[0] || "";
  const more = verdict.reasons.length > 1 ? ` (+${verdict.reasons.length - 1} more)` : "";
  const prefix = verdict.state === "failure" ? "Blocked: " : "Waiting: ";
  const room = TITLE_LIMIT - prefix.length - more.length;
  const text = first.length > room ? `${first.slice(0, Math.max(0, room - 1))}…` : first;
  return `${prefix}${text}${more}`;
}

function gateSummary(verdict) {
  if (verdict.state === "success") return "Every check passed, it closes an issue, any UI change shows its proof, Greptile reviewed this head and nothing holds it. Auto-merge lands it once its conversations are resolved.";
  return verdict.reasons.map((reason) => `- ${reason}`).join("\n");
}

function gatePlan(verdict, previous) {
  const title = gateTitle(verdict);
  const status = verdict.state === "pending" ? "in_progress" : "completed";
  const conclusion = verdict.state === "pending" ? null : verdict.state;
  if (previous) {
    const previousStatus = previous.status === "COMPLETED" ? "completed" : "in_progress";
    const previousConclusion = previous.conclusion ? previous.conclusion.toLowerCase() : null;
    if (previousStatus === status && previousConclusion === conclusion && previous.title === title) return { action: "none", title };
    if (previousStatus === "in_progress") return { action: "update", id: previous.id, status, conclusion, title };
  }
  return { action: "create", status, conclusion, title };
}

function commitOf(node) {
  return (node.commits && node.commits.nodes[0] && node.commits.nodes[0].commit) || null;
}

function toPull(node, contexts, complete) {
  const commit = commitOf(node);
  const suites = (commit && commit.checkSuites) || { totalCount: 0, nodes: [] };
  return {
    ...node,
    number: node.number,
    state: node.state,
    isDraft: node.isDraft,
    head: node.headRefOid,
    baseOid: node.baseRefOid || "",
    labels: node.labels.nodes.map((labelNode) => labelNode.name),
    labelsComplete: node.labels.totalCount === undefined || node.labels.totalCount <= node.labels.nodes.length,
    suites: suites.nodes.map(normalizeSuite).filter(Boolean),
    suitesComplete: suites.totalCount === undefined || suites.totalCount <= suites.nodes.length,
    contexts: contexts.filter(Boolean),
    complete,
    issue: issueFacts(node),
    visual: visualFacts(node),
  };
}

function pullFromSweepNode(node) {
  const commit = commitOf(node);
  if (!commit) return toPull(node, [], true);
  if (commit.oid !== node.headRefOid) return null;
  const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
  if (!connection) return toPull(node, [], true);
  if (connection.pageInfo.hasNextPage) return null;
  return toPull(node, connection.nodes.map(normalizeContext), true);
}

async function readPull(github, repo, number, issueCache, visualCache) {
  return resolveFacts(github, repo, await readPullContexts(github, repo, number), issueCache, visualCache);
}

async function readPullContexts(github, repo, number) {
  let after = null;
  let pull = null;
  const contexts = [];
  for (let page = 0; page < 5; page += 1) {
    const data = await github.graphql(PULL_QUERY, { owner: repo.owner, name: repo.repo, number, after });
    const node = data && data.repository && data.repository.pullRequest;
    if (!node) return null;
    if (pull && (node.headRefOid !== pull.headRefOid || (pull.baseRefOid && node.baseRefOid !== pull.baseRefOid))) {
      const moved = toPull(pull, contexts, false);
      if (pull.baseRefOid && node.baseRefOid !== pull.baseRefOid) moved.visual = { state: "unknown", detail: "its base moved while its checks were read" };
      return moved;
    }
    pull = pull || node;
    const commit = commitOf(node);
    if (!commit) return toPull(pull, contexts, true);
    if (commit.oid !== pull.headRefOid) return toPull(pull, contexts, false);
    const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
    if (!connection) return toPull(pull, contexts, true);
    contexts.push(...connection.nodes.map(normalizeContext));
    if (!connection.pageInfo.hasNextPage) return toPull(pull, contexts, true);
    after = connection.pageInfo.endCursor;
  }
  return toPull(pull, contexts, false);
}

async function writeGate(github, repo, sha, contexts, verdict, core, label) {
  const plan = gatePlan(verdict, latestGateRun(contexts));
  if (plan.action === "none") return plan;
  const output = { title: plan.title, summary: gateSummary(verdict) };
  if (plan.action === "update") {
    const params = { owner: repo.owner, repo: repo.repo, check_run_id: plan.id, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.update(params);
  } else {
    const params = { owner: repo.owner, repo: repo.repo, name: GATE, head_sha: sha, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.create(params);
  }
  if (core) core.info(`${label} ${sha.slice(0, 9)}: ${plan.action} ${plan.title}`);
  return plan;
}

async function openPullsAtHead(github, repo, sha) {
  if (!/^[0-9a-f]{40}$/.test(sha || "")) return [];
  const data = await github.graphql(HEAD_PULLS_QUERY, { owner: repo.owner, name: repo.repo, sha });
  const commit = data && data.repository && data.repository.object;
  const nodes = (commit && commit.associatedPullRequests && commit.associatedPullRequests.nodes) || [];
  return nodes.filter((node) => node && node.state === "OPEN" && node.headRefOid === sha).map((node) => node.number);
}

async function gateHead(github, repo, sha, known, core) {
  let numbers = [...new Set(known || [])];
  const pulls = [];
  try {
    numbers = [...new Set([...numbers, ...(await openPullsAtHead(github, repo, sha))])].sort((a, b) => a - b);
    for (const number of numbers) {
      const pull = await readPull(github, repo, number);
      if (!pull) throw new Error(`#${number} couldn't be read`);
      if (pull.state === "OPEN" && pull.head === sha) pulls.push(pull);
    }
  } catch (error) {
    if (numbers.length && /^[0-9a-f]{40}$/.test(sha || "")) {
      const verdict = { state: "pending", reasons: [`${HEAD_UNREAD}: ${String((error && error.message) || error).slice(0, 200)}`] };
      const contexts = pulls.flatMap((pull) => pull.contexts);
      await writeGate(github, repo, sha, contexts, verdict, core, numbers.map((number) => `#${number}`).join(",")).catch((unwritten) => {
        if (core) core.warning(`Couldn't mark ${sha.slice(0, 9)} pending: ${unwritten.message}`);
      });
    }
    throw error;
  }
  if (!pulls.length) return null;
  const verdict = combineVerdicts(pulls.map((pull) => [pull.number, evaluate(pull)]));
  return writeGate(github, repo, sha, pulls[0].contexts, verdict, core, pulls.map((pull) => `#${pull.number}`).join(","));
}

async function gatePull(github, repo, pull, core) {
  if (!pull || pull.state !== "OPEN") return null;
  return gateHead(github, repo, pull.head, [pull.number], core);
}

function listedNumbers(listed, sha) {
  return (listed || []).filter((item) => item && item.head && item.head.sha === sha).map((item) => item.number);
}

async function sweep(github, repo, core, { now = Date.now(), dispatch }) {
  const since = now - SWEEP_DAYS * DAY_MS;
  const dispatched = [];
  const failed = [];
  const seenHeads = new Set();
  const send = async (sha, label, numbers) => {
    try {
      await dispatch(sha, numbers);
      dispatched.push(sha);
      if (core) core.info(`${label} ${sha.slice(0, 9)}: verdict changed, gating it in its own run`);
    } catch (error) {
      failed.push(`${label}: ${error.message}`);
    }
  };
  const issueCache = new Map();
  const visualCache = new Map();
  const unchanged = async (pull) => {
    if (!pull) return false;
    const resolved = await resolveFacts(github, repo, pull, issueCache, visualCache);
    return gatePlan(evaluate(resolved), latestGateRun(resolved.contexts)).action === "none";
  };
  let cursor = null;
  const byHead = new Map();
  for (let page = 0; page < 50; page += 1) {
    const data = await github.graphql(SWEEP_QUERY, { owner: repo.owner, name: repo.repo, cursor, after: null });
    const connection = data.repository.pullRequests;
    let older = false;
    for (const node of connection.nodes) {
      if (Date.parse(node.updatedAt) < since) {
        older = true;
        break;
      }
      if (!byHead.has(node.headRefOid)) byHead.set(node.headRefOid, []);
      byHead.get(node.headRefOid).push(node);
    }
    if (older || !connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  for (const [sha, nodes] of byHead) {
    seenHeads.add(sha);
    const pulls = nodes.map(pullFromSweepNode);
    if (pulls.length === 1 && (await unchanged(pulls[0]))) continue;
    await send(sha, `#${nodes.map((node) => node.number).join(",")}`, nodes.map((node) => node.number));
  }
  cursor = null;
  for (let page = 0; page < 20; page += 1) {
    const data = await github.graphql(LIST_QUERY, { owner: repo.owner, name: repo.repo, cursor });
    const connection = data.repository.pullRequests;
    for (const node of connection.nodes) {
      if (!node.autoMergeRequest || seenHeads.has(node.headRefOid)) continue;
      seenHeads.add(node.headRefOid);
      try {
        if (await unchanged(await readPull(github, repo, node.number, issueCache, visualCache))) continue;
      } catch (error) {
        if (core) core.warning(`#${node.number} couldn't be read (${error.message}), so its own run reads it again`);
      }
      await send(node.headRefOid, `#${node.number}`, [node.number]);
    }
    if (!connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  if (failed.length) throw new Error(`The sweep couldn't check ${failed.length} head(s): ${failed.join("; ")}`);
  return dispatched;
}

function eventTargets(eventName, payload) {
  if (eventName === "pull_request_target") return { sha: payload.pull_request.head.sha, numbers: [payload.pull_request.number] };
  if (eventName === "workflow_run") return { sha: payload.workflow_run.head_sha, numbers: listedNumbers(payload.workflow_run.pull_requests, payload.workflow_run.head_sha) };
  if (eventName === "check_run") return { sha: payload.check_run.head_sha, numbers: listedNumbers(payload.check_run.pull_requests, payload.check_run.head_sha) };
  return { sweep: true };
}

async function ensureLabels(github, repo) {
  for (const spec of LABEL_SPECS) {
    try {
      await github.rest.issues.getLabel({ owner: repo.owner, repo: repo.repo, name: spec.name });
    } catch (error) {
      if (error.status !== 404) throw error;
      await github.rest.issues.createLabel({ owner: repo.owner, repo: repo.repo, ...spec });
    }
  }
}

function parseNumbers(text) {
  if (!text) return [];
  if (!/^\d{1,7}(,\d{1,7}){0,19}$/.test(text)) throw new Error(`"${String(text).slice(0, 60)}" isn't a list of PR numbers`);
  return text.split(",").map(Number);
}

async function run({ github, context, core, sha = "", numbers = "" }) {
  const repo = context.repo;
  if (sha) {
    if (!/^[0-9a-f]{40}$/.test(sha)) throw new Error(`"${sha.slice(0, 60)}" isn't a commit id`);
    await gateHead(github, repo, sha, parseNumbers(numbers), core);
    return;
  }
  const target = eventTargets(context.eventName, context.payload);
  if (target.sweep) {
    const ref = (context.payload.repository && context.payload.repository.default_branch) || "main";
    const dispatch = (head, known = []) => github.rest.actions.createWorkflowDispatch({ owner: repo.owner, repo: repo.repo, workflow_id: "land.yml", ref, inputs: { sha: head, numbers: known.slice(0, 20).join(",") } });
    await ensureLabels(github, repo);
    await sweep(github, repo, core, { dispatch });
    return;
  }
  await gateHead(github, repo, target.sha, target.numbers, core);
}

module.exports = {
  GATE,
  GATE_WORKFLOW,
  ANCHOR_WORKFLOW,
  HEAD_UNREAD,
  GATE_UNCONFIRMED,
  confirmedVerdict,
  GREPTILE_APP,
  GREPTILE_CHECK,
  HOLD,
  LAND,
  GREPTILE_WAIVED,
  VISUAL_PROOF_WAIVED,
  LABEL_SPECS,
  SWEEP_DAYS,
  CONTEXT_FIELDS,
  CONTEXT_PAGE,
  ISSUE_FIELDS,
  VISUAL_FIELDS,
  FACT_FIELDS,
  closingIssueNumbers,
  issueFacts,
  visibleText,
  resolveIssue,
  isUiFile,
  visualProof,
  visualFacts,
  resolveVisual,
  resolveFacts,
  normalizeContext,
  normalizeSuite,
  latestContexts,
  latestGateRun,
  evaluate,
  combineVerdicts,
  gateTitle,
  gatePlan,
  eventTargets,
  parseNumbers,
  toPull,
  pullFromSweepNode,
  readPull,
  readPullContexts,
  openPullsAtHead,
  gateHead,
  gatePull,
  sweep,
  run,
};
