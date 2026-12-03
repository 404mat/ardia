const { setTimeout: delay } = require("node:timers/promises");

const CONFIG = {
  signaturesPath: "signatures/cla-v1.json",
  branch: "cla-signatures",
  documentUrl: "https://github.com/mantrakp04/ardia/blob/main/CLA.md",
  exempt: [
    { login: "mantrakp04", id: 87142457 },
    { login: "dependabot[bot]", id: 49699333 },
    { login: "github-actions[bot]", id: 41898282 },
    { login: "posthog-eu[bot]", id: 226701856 },
  ],
  createFileMessage: "Create the CLA signature file",
  signedMessage: "$contributorName signed the CLA in $owner/$repo#$pullRequestNo",
  notSignedComment:
    "Thanks for the pull request! Before it can be merged, please read the [Contributor License Agreement](https://github.com/mantrakp04/ardia/blob/main/CLA.md) and sign it by posting the comment below. You only sign once, and it covers all your contributions.",
  allSignedComment: "Everyone on this pull request has signed the CLA. Thanks!",
  signPhrase: "I have read the CLA Document and I hereby sign the CLA",
  workflowFile: "cla.yml",
};

const GITHUB_ACTIONS_USER_ID = 41898282;
const BOT_MARKER = /.*CLA Assistant Lite bot.*/m;
const RERUNNABLE = new Set(["failure", "cancelled", "timed_out"]);
const PAGE = 100;
const RECOVERY_READS = 3;

const COMMIT_FIELDS = `
  pageInfo { hasNextPage endCursor }
  nodes {
    commit {
      author { email name user { databaseId login } }
    }
  }`;

const COMMENT_FIELDS = `
  pageInfo { hasNextPage endCursor }
  nodes {
    fullDatabaseId
    createdAt
    body
    author { __typename login ... on User { databaseId } ... on Bot { databaseId } }
  }`;

const CLA_QUERY = `
query ClaPull($owner: String!, $repo: String!, $number: Int!, $signatures: String!) {
  repository(owner: $owner, name: $repo) {
    signatures: object(expression: $signatures) { ... on Blob { oid text isTruncated } }
    pullRequest(number: $number) {
      author { __typename login ... on User { databaseId } ... on Bot { databaseId } }
      headRefOid
      headRefName
      headRepository { nameWithOwner }
      commits(first: ${PAGE}) { ${COMMIT_FIELDS} }
      comments(first: ${PAGE}) { ${COMMENT_FIELDS} }
    }
  }
}`;

const MORE_COMMITS_QUERY = `
query ClaCommits($owner: String!, $repo: String!, $number: Int!, $after: String!) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      headRefOid
      commits(first: ${PAGE}, after: $after) { ${COMMIT_FIELDS} }
    }
  }
}`;

const MORE_COMMENTS_QUERY = `
query ClaComments($owner: String!, $repo: String!, $number: Int!, $after: String!) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      headRefOid
      comments(first: ${PAGE}, after: $after) { ${COMMENT_FIELDS} }
    }
  }
}`;

const SIGNATURES_QUERY = `
query ClaSignatures($owner: String!, $repo: String!, $signatures: String!) {
  repository(owner: $owner, name: $repo) {
    signatures: object(expression: $signatures) { ... on Blob { oid text isTruncated } }
  }
}`;

function contributorOf(commit) {
  const author = commit.author || {};
  if (author.user && author.user.databaseId) return { name: author.user.login, id: author.user.databaseId };
  return { name: author.name || author.email || "an unnamed author", id: null };
}

function openerOf(author) {
  if (author && author.databaseId) return { name: commentLogin(author), id: author.databaseId };
  return { name: (author && author.login) || "ghost", id: null };
}

function requiredSigners(author, commits, number, exempt = CONFIG.exempt) {
  const exemptIds = new Set(exempt.map((account) => account.id));
  const signers = [];
  for (const who of [openerOf(author), ...commits.map(contributorOf)]) {
    const same = (known) => (who.id === null ? known.id === null && known.name === who.name : known.id === who.id);
    if (!signers.some(same)) signers.push({ ...who, pullRequestNo: number });
  }
  return signers.filter((signer) => signer.id === null || !exemptIds.has(signer.id));
}

function committerMap(committers, signedContributors) {
  const isSigned = (committer) => committer.id !== null && signedContributors.some((signature) => committer.id === signature.id);
  return {
    signed: committers.filter(isSigned),
    notSigned: committers.filter((committer) => !isSigned(committer)),
    unknown: committers.filter((committer) => committer.id === null),
  };
}

function commentLogin(author) {
  if (!author || !author.login) return null;
  return author.__typename === "Bot" && !author.login.endsWith("[bot]") ? `${author.login}[bot]` : author.login;
}

function normalizedDeclaration(text) {
  return text.trim().replace(/\s+/g, " ").toLowerCase();
}

function signsTheCla(comment, config = CONFIG) {
  return !comment.bot && comment.userId !== null && normalizedDeclaration(comment.body) === normalizedDeclaration(config.signPhrase);
}

function commentContent(signed, map, config = CONFIG) {
  if (signed) return `${config.allSignedComment}<br/><sub>Posted by the ****CLA Assistant Lite bot****.</sub>`;
  const count = map.signed.length + map.notSigned.length;
  const you = count > 1 ? "you all" : "you";
  let text = `${config.notSignedComment.replace("$you", you)}
   - - -
   ${config.signPhrase}
   - - -
   `;
  if (count > 1) {
    text += `**${map.signed.length}** out of **${count}** committers have signed the CLA.`;
    for (const committer of map.signed) text += `<br/>:white_check_mark: (${committer.name})[https://github.com/${committer.name}]`;
    for (const committer of map.notSigned) text += `<br/>:x: @${committer.name}`;
    text += "<br/>";
  }
  if (map.unknown.length > 0) {
    const seem = map.unknown.length > 1 ? "seem" : "seems";
    text += `**${map.unknown.map((committer) => committer.name).join(", ")}** ${seem} not to be a GitHub user.`;
    text +=
      " You need a GitHub account to be able to sign the CLA. If you have already a GitHub account, please [add the email address used for this commit to your account](https://help.github.com/articles/why-are-my-commits-linked-to-the-wrong-user/#commits-are-not-linked-to-any-user).<br/>";
  }
  text += "<sub>You can retrigger this bot by commenting **recheck** in this Pull Request. </sub>";
  text += "<sub>Posted by the **CLA Assistant Lite bot**.</sub>";
  return text;
}

function evaluate({ committers, signedContributors, comments, hasBotComment, repoId, number, config = CONFIG }) {
  const map = committerMap(committers, signedContributors);
  if (!hasBotComment) {
    const signed = map.notSigned.length === 0;
    return { map, allSigned: signed, newSigned: [], comment: signed ? null : commentContent(false, map) };
  }
  const notSignedIds = new Set(map.notSigned.map((committer) => committer.id));
  const signing = comments.filter((comment) => signsTheCla(comment, config));
  const newSigned = [];
  for (const comment of signing) {
    if (!notSignedIds.has(comment.userId) || newSigned.some((signature) => signature.id === comment.userId)) continue;
    newSigned.push({ name: comment.login, id: comment.userId, comment_id: comment.id, created_at: comment.createdAt, repoId, pullRequestNo: number });
  }
  const commented = committers.filter((committer) => committer.id !== null && signing.some((comment) => committer.id === comment.userId));
  const covered = [...commented, ...map.signed];
  const allSigned = committers.every((committer) => covered.some((signer) => committer.id === signer.id));
  const newIds = new Set(newSigned.map((signature) => signature.id));
  const after = {
    signed: [...map.signed, ...newSigned],
    notSigned: map.notSigned.filter((committer) => !newIds.has(committer.id)),
    unknown: map.unknown,
  };
  return { map: after, allSigned: allSigned || after.notSigned.length === 0, newSigned, comment: commentContent(allSigned, after) };
}

function nodesOf(connection) {
  return (connection && connection.nodes) || [];
}

function commentFacts(node) {
  return {
    id: Number(node.fullDatabaseId),
    createdAt: node.createdAt,
    body: node.body || "",
    login: commentLogin(node.author),
    bot: Boolean(node.author) && node.author.__typename === "Bot",
    userId: (node.author && node.author.databaseId) || null,
  };
}

async function readMore(github, query, variables, field, first, headSha) {
  const nodes = [...nodesOf(first)];
  let page = first && first.pageInfo;
  while (page && page.hasNextPage) {
    const data = await github.graphql(query, { ...variables, after: page.endCursor });
    const pull = data.repository?.pullRequest;
    if (!pull || (headSha && pull.headRefOid !== headSha)) return null;
    const connection = pull[field];
    nodes.push(...nodesOf(connection));
    page = connection.pageInfo;
  }
  return nodes;
}

function signaturesExpression(config) {
  return `${config.branch}:${config.signaturesPath}`;
}

async function signatureFile(github, repo, blob, config) {
  if (!blob) return { sha: null, signedContributors: [] };
  let text = blob.text;
  if (blob.isTruncated || typeof text !== "string") {
    const { data } = await github.rest.repos.getContent({ ...repo, path: config.signaturesPath, ref: config.branch });
    text = Buffer.from(data.content, data.encoding || "base64").toString("utf8");
  }
  const parsed = JSON.parse(text);
  return { sha: blob.oid, signedContributors: parsed.signedContributors || [], content: parsed };
}

async function readPull(github, repo, number, config, expectedHead) {
  const variables = { owner: repo.owner, repo: repo.repo, number };
  const data = await github.graphql(CLA_QUERY, { ...variables, signatures: signaturesExpression(config) });
  const pull = data.repository?.pullRequest;
  if (!pull) return { error: `Pull request ${number} was not found.` };
  const headRepository = pull.headRepository?.nameWithOwner;
  if (!pull.headRefOid || !pull.headRefName || !headRepository) {
    return { error: `Pull request ${number} has no available head to check.` };
  }
  if (expectedHead && pull.headRefOid !== expectedHead) {
    return { error: `CLA event head ${expectedHead} differs from pull request ${number}'s current head ${pull.headRefOid}.` };
  }
  const commits = await readMore(github, MORE_COMMITS_QUERY, variables, "commits", pull.commits, pull.headRefOid);
  if (!commits) return { error: `Pull request ${number} changed or disappeared while reading commits.` };
  const comments = await readMore(github, MORE_COMMENTS_QUERY, variables, "comments", pull.comments, expectedHead);
  if (!comments) return { error: `Pull request ${number} changed or disappeared while reading comments.` };
  return {
    author: pull.author,
    headSha: pull.headRefOid,
    headRef: pull.headRefName,
    headRepository,
    commits: commits.map((node) => node.commit),
    comments: comments.map(commentFacts),
    file: await signatureFile(github, repo, data.repository.signatures, config),
  };
}

function signedCommitMessage(config, { actor, owner, repo, number }) {
  return config.signedMessage
    .replace("$contributorName", actor)
    .replace("$owner", owner)
    .replace("$repo", repo)
    .replace("$pullRequestNo", String(number));
}

async function writeSignatures(github, repo, file, newSigned, message, config) {
  const put = (current) => {
    const content = { ...(current.content || {}), signedContributors: [...current.signedContributors] };
    for (const signature of newSigned) {
      if (!content.signedContributors.some((known) => known.id === signature.id)) content.signedContributors.push(signature);
    }
    return github.rest.repos.createOrUpdateFileContents({
      ...repo,
      path: config.signaturesPath,
      message: current.sha ? message : config.createFileMessage,
      content: Buffer.from(JSON.stringify(content, null, 2)).toString("base64"),
      branch: config.branch,
      ...(current.sha ? { sha: current.sha } : {}),
    });
  };
  try {
    await put(file);
  } catch (error) {
    if (![409, 422].includes(error.status)) throw error;
    const data = await github.graphql(SIGNATURES_QUERY, { owner: repo.owner, repo: repo.repo, signatures: signaturesExpression(config) });
    await put(await signatureFile(github, repo, data.repository.signatures, config));
  }
}

function sameSource(head, pull) {
  return head?.repo?.full_name === pull.headRepository && head.ref === pull.headRef;
}

async function recoverCheck({ github, repo, repoId, number, pull, core, config, settle }) {
  const { data } = await github.rest.actions.listWorkflowRuns({
    ...repo,
    workflow_id: config.workflowFile,
    event: "pull_request_target",
    head_sha: pull.headSha,
    branch: pull.headRef,
    per_page: 20,
  });
  const atHead = (run) =>
    run.head_sha === pull.headSha && run.head_branch === pull.headRef && run.head_repository?.full_name === pull.headRepository;
  const isThisPull = (association) => association.number === number && association.base?.repo?.id === repoId;
  let run = (data.workflow_runs || []).find((candidate) => {
    const associations = candidate.pull_requests || [];
    return atHead(candidate) && (associations.length === 0 || associations.some(isThisPull));
  });
  const head = pull.headSha;
  if (!run) {
    core.warning(
      `No CLA run of ${pull.headRepository}:${pull.headRef} at ${head} was found to re-run; push a commit or close and reopen the pull request to run the check with this signature.`,
    );
    return null;
  }
  const runId = run.id;
  const where = run.html_url ? ` (${run.html_url})` : "";
  const fail = (message) => {
    core.setFailed(`CLA run ${runId} for ${head}${where} ${message}`);
    return null;
  };
  if ((run.pull_requests || []).length > 1) {
    return fail("is associated with multiple pull requests. Push a new commit to start a check for this pull request.");
  }
  for (let read = 0; run.status !== "completed" && read < RECOVERY_READS; read++) {
    await settle();
    run = (await github.rest.actions.getWorkflowRun({ ...repo, run_id: runId })).data;
  }
  if (run.status !== "completed") {
    return fail(`is still ${run.status}. Comment recheck when it finishes if the CLA check failed.`);
  }
  const associations = run.pull_requests || [];
  if (run.id !== runId || !atHead(run) || (associations.length && (associations.length !== 1 || !isThisPull(associations[0])))) {
    return fail("no longer identifies this pull request's check. Comment recheck to look up the current run.");
  }
  if (!associations.length) {
    const owner = pull.headRepository.split("/")[0];
    const { data: candidates } = await github.rest.pulls.list({
      ...repo,
      state: "all",
      head: `${owner}:${pull.headRef}`,
      per_page: PAGE,
    });
    const matches = candidates.filter((candidate) => sameSource(candidate.head, pull) && candidate.head.sha === head);
    if (matches.length > 1) {
      return fail("could belong to multiple pull requests from this branch. Push a new commit to start a check for this pull request.");
    }
    if (candidates.length >= PAGE || matches.length !== 1 || matches[0].number !== number || matches[0].head.sha !== head) {
      return fail("could not be matched to this pull request. Push a new commit to start a check for this pull request.");
    }
  }
  const { data: current } = await github.rest.pulls.get({ ...repo, pull_number: number }).catch((error) => {
    if (error.status === 404) return { data: null };
    throw error;
  });
  if (current?.state !== "open") {
    return fail(`cannot be recovered because pull request ${number} is no longer open.`);
  }
  if (!sameSource(current.head, pull) || current.head.sha !== head) {
    const currentHead = current.head?.sha || "unavailable";
    return fail(`no longer matches pull request ${number}'s current source at ${currentHead}. Comment recheck to check that head.`);
  }
  if (run.conclusion === "startup_failure") {
    return fail(
      "never started (startup_failure). Ask a repository administrator to inspect the run and allow pull_request_target in the applicable Actions execution policy if it was blocked, or fix the workflow if it was invalid. " +
        "After the administrator fixes the cause, push a commit or close and reopen the pull request to trigger a fresh check.",
    );
  }
  if (run.conclusion === "success") {
    core.info(`CLA run ${runId} for ${head} passed.`);
    return null;
  }
  if (!RERUNNABLE.has(run.conclusion)) {
    return fail(`ended with ${run.conclusion}. Inspect the run or push a commit to trigger a fresh check.`);
  }
  try {
    await github.rest.actions.reRunWorkflow({ ...repo, run_id: runId });
  } catch (error) {
    core.setFailed(
      `The re-run of CLA run ${runId} for ${head}${where} was refused (${error.status || "no status"}): ${error.message}. ` +
        "Ask a repository administrator to check Actions permissions and the execution policy before trying again.",
    );
    return null;
  }
  core.info(`Requested a re-run of CLA run ${runId} for ${head}.`);
  return runId;
}

async function lock(github, repo, number, core) {
  core.info("Locking the Pull Request to safe guard the Pull Request CLA Signatures");
  try {
    await github.rest.issues.lock({ ...repo, issue_number: number });
    core.info(`successfully locked the pull request ${number}`);
  } catch {
    core.error("failed when locking the pull request ");
  }
}

async function check({ github, context, core, config, settle }) {
  const repo = { owner: context.repo.owner, repo: context.repo.repo };
  const target = context.eventName === "pull_request_target";
  const number = target ? context.payload.pull_request?.number : context.payload.issue.number;
  const expectedHead = target ? context.payload.pull_request?.head?.sha : undefined;
  if (target && !expectedHead) {
    core.setFailed("The CLA pull request event did not include a head SHA.");
    return null;
  }
  const pull = await readPull(github, repo, number, config, expectedHead);
  if (pull.error) {
    core.setFailed(pull.error);
    return null;
  }
  const committers = requiredSigners(pull.author, pull.commits, number, config.exempt);
  const botComment = pull.comments.find((comment) => comment.bot && comment.userId === GITHUB_ACTIONS_USER_ID && BOT_MARKER.test(comment.body));
  const repoId = context.payload.repository?.id;
  const outcome = evaluate({
    committers,
    signedContributors: pull.file.signedContributors,
    comments: pull.comments,
    hasBotComment: Boolean(botComment),
    repoId,
    number,
    config,
  });
  if (outcome.comment !== null && (!botComment || botComment.body !== outcome.comment)) {
    if (botComment) await github.rest.issues.updateComment({ ...repo, comment_id: botComment.id, body: outcome.comment });
    else await github.rest.issues.createComment({ ...repo, issue_number: number, body: outcome.comment });
  }
  if (outcome.newSigned.length) {
    const message = signedCommitMessage(config, { actor: context.actor, owner: repo.owner, repo: repo.repo, number });
    await writeSignatures(github, repo, pull.file, outcome.newSigned, message, config);
  }
  if (!outcome.allSigned) {
    core.setFailed(`Committers of Pull Request number ${number} have to sign the CLA 📝`);
    return outcome;
  }
  core.info("All contributors have signed the CLA 📝 ✅ ");
  outcome.recovered = target ? null : await recoverCheck({ github, repo, repoId, number, pull, core, config, settle });
  return outcome;
}

async function run({ github, context, core, config = CONFIG, settle = () => delay(5000) }) {
  if (context.eventName === "issue_comment") {
    const { comment, issue } = context.payload;
    if (!issue?.pull_request || comment?.user?.type !== "User" || typeof comment.body !== "string") return null;
    const body = normalizedDeclaration(comment.body);
    if (body !== "recheck" && body !== normalizedDeclaration(config.signPhrase)) return null;
  } else if (context.eventName !== "pull_request_target") {
    return null;
  }
  if (context.eventName === "pull_request_target" && context.payload.action === "closed") {
    if (context.payload.pull_request?.merged) await lock(github, context.repo, context.payload.pull_request.number, core);
    return null;
  }
  return check({ github, context, core, config, settle });
}

module.exports = {
  CONFIG,
  commentContent,
  evaluate,
  run,
};
