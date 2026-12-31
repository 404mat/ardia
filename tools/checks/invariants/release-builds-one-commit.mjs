import assert from "node:assert/strict";
import { test } from "node:test";
import { workflows } from "../../../scripts/ci/workflows.mjs";

const PLATFORMS = ["_os-macos", "_os-linux", "_os-windows"];
const PICKED = "${{ needs.generalized-tests.outputs.source_sha }}";
const isCheckout = (step) => step.uses?.startsWith("actions/checkout@");
const needs = (job) => [job.needs ?? []].flat();

function problems({ release, ...platforms }) {
  const found = [];
  const check = (ok, message) => ok || found.push(message);
  for (const [name, { on, jobs }] of Object.entries(platforms)) {
    check(on.workflow_call.inputs.ref?.default === "", `${name} takes an optional ref`);
    for (const [id, { steps }] of Object.entries(jobs))
      for (const step of steps.filter(isCheckout)) check(step.with?.ref === "${{ inputs.ref }}", `${name}/${id} checks out inputs.ref`);
  }
  const { "generalized-tests": picks, "windows-signpath": signpath, ...jobs } = release.jobs;
  check(signpath.if.includes("inputs.commit == ''"), "SignPath, which builds main, refuses commit");
  check(picks.outputs.source_sha === "${{ steps.source.outputs.source_sha }}", "generalized-tests outputs the picked commit");
  const at = (match) => picks.steps.findIndex(match);
  const [checkout, source, moved] = [at(isCheckout), at(({ id }) => id === "source"), at(({ run }) => run?.startsWith("git checkout --force --detach"))];
  check(checkout === 0 && source > checkout && moved === source + 1, "generalized-tests picks the commit, then checks it out");
  check(picks.steps[moved]?.run === 'git checkout --force --detach "$SOURCE_SHA"' && picks.steps[moved]?.env.SOURCE_SHA === "${{ steps.source.outputs.source_sha }}", "generalized-tests checks out the picked commit");
  picks.steps.forEach((step, index) => {
    const repository = step.uses?.startsWith("./") || /\bscripts\//.test(step.run ?? "");
    check(!repository || index === source || index > moved, `generalized-tests runs ${step.name ?? step.uses} on the picked commit`);
    check(!isCheckout(step) || index === checkout, "generalized-tests checks out once");
  });
  for (const [id, job] of Object.entries(jobs)) {
    const refs = job.uses ? [job.with?.ref] : job.steps.filter(isCheckout).map((step) => step.with?.ref);
    for (const ref of refs) check(ref === PICKED, `release/${id} builds the picked commit`);
    check(!refs.length || needs(job).includes("generalized-tests"), `release/${id} can read the picked commit`);
  }
  for (const [name, workflow] of Object.entries({ release, ...platforms }))
    check(!/github\.sha|GITHUB_SHA/i.test(JSON.stringify(workflow)), `${name} never reads the dispatched commit`);
  return found;
}

const real = () => structuredClone(Object.fromEntries(["release", ...PLATFORMS].map((name) => [name, workflows[name]])));

test("every release job builds, signs, tests and tags the commit generalized-tests picked, not main's newest one", () => {
  assert.deepEqual(problems(real()), []);
});

test("the release commit check catches each way back to the dispatched commit", () => {
  const broken = (change) => {
    const files = real();
    change(files);
    return problems(files);
  };
  for (const name of PLATFORMS)
    for (const [id, { steps }] of Object.entries(workflows[name].jobs))
      steps.forEach((step, index) => {
        if (isCheckout(step)) assert.deepEqual(broken((files) => delete files[name].jobs[id].steps[index].with.ref), [`${name}/${id} checks out inputs.ref`]);
      });
  for (const id of ["macos", "linux", "windows"]) assert.deepEqual(broken(({ release }) => delete release.jobs[id].with.ref), [`release/${id} builds the picked commit`]);
  for (const id of ["perf-gate", "publish"]) {
    assert.deepEqual(broken(({ release }) => delete release.jobs[id].steps.find(isCheckout).with.ref), [`release/${id} builds the picked commit`]);
    assert.deepEqual(broken(({ release }) => (release.jobs[id].needs = ["macos"])), [`release/${id} can read the picked commit`]);
  }
  assert.deepEqual(broken(({ release }) => (release.jobs.publish.env.TAG_SHA = "${{ github.sha }}")), ["release never reads the dispatched commit"]);
  assert.ok(broken(({ release }) => release.jobs["generalized-tests"].steps.splice(3, 1)).length > 0, "no switch to the picked commit");
  assert.ok(broken(({ release }) => release.jobs["generalized-tests"].steps.splice(1, 0, { uses: "./.github/actions/checks" })).length > 0, "checks before the switch");
});
