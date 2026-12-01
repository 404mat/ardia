import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const read = (path) => {
  assert.ok(existsSync(join(REPO, path)), `${path} exists`);
  return readFileSync(join(REPO, path), "utf8").replace(/\r\n/g, "\n");
};

const WORKFLOW = read(".github/workflows/windows.yml");
const RELEASE = read(".github/workflows/release.yml");
const SIGNING = read("scripts/windows/signing.ps1");
const SIGN_BUILD = read("scripts/windows/sign-build.ps1");
const MAKE_INSTALLER = read("scripts/windows/make-installer.ps1");
const INSTALLER_CHECK = read("scripts/windows/installer-check.ps1");
const SCRIPT = read("scripts/windows/installer/Ardia.iss");

const jobBlock = (text, name) => text.split(/\n  (?=[a-z0-9-]+:\n)/).slice(1).find((block) => block.startsWith(`${name}:`));
const steps = (block) => block.split(/\n      - /).slice(1);
const stepNamed = (block, name) => steps(block).find((step) => step.includes(`name: ${name}\n`));
const SIGN_STEP = "Sign every program the WebUI build ships";

const CREDENTIALS = [
  "ARDIA_SIGN_ENDPOINT",
  "ARDIA_SIGN_ACCOUNT",
  "ARDIA_SIGN_PROFILE",
  "AZURE_TENANT_ID",
  "AZURE_CLIENT_ID",
  "AZURE_CLIENT_SECRET",
];

test("the WebUI job signs the assembled build after it is complete and before the installer packs it", () => {
  const job = jobBlock(WORKFLOW, "webui");
  const order = [
    "Assemble the shippable WebUI build",
    "Every DLL the WebUI build needs is in it or in a clean Windows 11",
    SIGN_STEP,
    "Make the WebUI installer",
    "Install and uninstall the WebUI build",
    "Tour the WebUI build",
  ];
  const at = order.map((name) => job.indexOf(`name: ${name}\n`));
  assert.ok(at.every((index) => index > 0), "every step from the assembly to the tour is there, with the signing step");
  assert.deepEqual([...at].sort((a, b) => a - b), at, "the build is signed after assembling stamps and adds its files, and before the installer packs them");
  const sign = stepNamed(job, SIGN_STEP);
  assert.ok(sign.includes("id: sign\n"));
  assert.ok(sign.includes("shell: pwsh\n"));
  assert.ok(sign.includes('run: scripts/windows/sign-build.ps1 -Path "${{ runner.temp }}/ArdiaWebUI"'), "it signs the folder the installer packs");
  assert.ok(sign.includes("steps.assemble.outcome == 'success'") && sign.includes("env.FULL == 'true'"), "it runs for the builds that get an installer");
  assert.ok(!sign.includes("continue-on-error"), "a build that can't be signed fails the run instead of shipping unsigned");
  assert.ok(job.includes("    steps: &webui_steps\n") && jobBlock(WORKFLOW, "webui-arm64").includes("    steps: *webui_steps\n"), "x64 and arm64 sign the same way");
});

test("the signing credentials reach only the steps that sign or check a signature, from the repository's secrets", () => {
  const job = jobBlock(WORKFLOW, "webui");
  const sign = stepNamed(job, SIGN_STEP);
  const installer = stepNamed(job, "Make the WebUI installer");
  for (const name of CREDENTIALS) {
    assert.ok(sign.includes(`${name}: \${{ secrets.${name} }}\n`), `the signing step reads secrets.${name}`);
    assert.ok(installer.includes(`${name}: \${{ secrets.${name} }}\n`), `the installer step reads secrets.${name}, ISCC signs the setup and the uninstaller`);
    assert.ok(!job.split("\n    steps:")[0].includes(name), `${name} is not in the job's env, where every step and action would see it`);
  }
  assert.ok(installer.includes("steps.sign.outcome == 'success'"), "no installer is made from a build whose signing failed");
  const check = stepNamed(job, "Install and uninstall the WebUI build");
  assert.ok(check.includes("ARDIA_SIGN_ENDPOINT: ${{ secrets.ARDIA_SIGN_ENDPOINT }}\n"));
  assert.ok(check.includes("-RequireSigned:([bool]$env:ARDIA_SIGN_ENDPOINT)"), "a signed run checks the signatures on the setup and the install");
  assert.ok(!/AZURE_CLIENT_SECRET/.test(check), "installing the build needs no signing secret");
});

test("a release run hands the signing secrets to the Windows workflow it calls", () => {
  const windows = jobBlock(RELEASE, "windows");
  assert.ok(windows, "release.yml has a windows job");
  assert.ok(windows.includes("uses: ./.github/workflows/windows.yml"));
  assert.ok(windows.includes("    secrets: inherit\n"), "workflow_call gets no secret unless the caller passes it");
});

test("signing is on with every credential, off with none and an error with some, so a fork's pull request still builds", () => {
  for (const name of CREDENTIALS) assert.ok(SIGNING.includes(`"${name}"`), `${name} is one of the credentials`);
  assert.match(SIGNING, /function Get-SigningConfig/);
  assert.match(SIGNING, /return \$null/, "no credential means no signing");
  assert.match(SIGNING, /throw "[^"]*(set|missing)[^"]*"/i, "a half-set configuration is refused, never signed around");
  assert.match(SIGN_BUILD, /Get-SigningConfig/);
  assert.match(SIGN_BUILD, /sign-build: no signing credentials/, "an unsigned run says so");
});

test("signing uses SHA-256, an RFC 3161 timestamp and a sha-pinned Artifact Signing client", () => {
  assert.match(SIGNING, /"\/fd", "SHA256"/);
  assert.match(SIGNING, /"\/td", "SHA256"/);
  assert.match(SIGNING, /"\/tr", "http:\/\/timestamp\.acs\.microsoft\.com"/, "a timestamp keeps the signature valid after the certificate expires");
  assert.match(SIGNING, /"\/dlib"/);
  assert.match(SIGNING, /"\/dmdf"/);
  assert.match(SIGNING, /Sha256 = "[0-9a-f]{64}"/, "the client package is pinned by hash like the Inno Setup compiler");
  assert.match(SIGNING, /microsoft\.artifactsigning\.client\/1\.0\.\d+\//);
  assert.match(SIGNING, /Get-FileHash[^\n]*SHA256/);
  assert.match(SIGNING, /Get-AuthenticodeSignature/);
});

test("sign-build.ps1 signs each unsigned program, leaves valid signatures alone and fails unless every one ends up valid", () => {
  assert.match(SIGN_BUILD, /\. \(Join-Path \$PSScriptRoot "signing\.ps1"\)/);
  assert.match(SIGN_BUILD, /\. \(Join-Path \$PSScriptRoot "pe-imports\.ps1"\)/, "it finds the programs with the PE reader the dependency check uses");
  assert.match(SIGN_BUILD, /Get-PeFiles/, "only real PE images are signed, whatever their extension");
  assert.match(SIGN_BUILD, /NotSigned/, "only a file with no signature is signed");
  assert.match(SIGN_BUILD, /-eq "Valid"|-ne "Valid"/, "a file whose signature is already valid (Microsoft's runtime DLLs) is left as it is");
  assert.match(SIGN_BUILD, /throw "[^"]*is not signed[^"]*"/i, "a file that isn't Valid after signing fails the build");
  assert.ok(!/SilentlyContinue/.test(SIGN_BUILD.replace(/Remove-Item[^\n]*SilentlyContinue/g, "")), "no error is swallowed");
});

test("the installer script signs the setup and its uninstaller when the build is signed, and makes no unsigned claim otherwise", () => {
  assert.match(SCRIPT, /#ifdef Sign\nSignTool=ardiasign\nSignedUninstaller=yes\n#endif\n/);
  assert.ok(SCRIPT.indexOf("#ifdef Sign") > SCRIPT.indexOf("[Setup]"), "the sign tool is part of [Setup]");
  assert.ok(SCRIPT.indexOf("#endif", SCRIPT.indexOf("#ifdef Sign")) < SCRIPT.indexOf("[Tasks]"), "the condition closes inside [Setup]");
  assert.match(MAKE_INSTALLER, /\. \(Join-Path \$PSScriptRoot "signing\.ps1"\)/);
  assert.match(MAKE_INSTALLER, /Get-SigningConfig/);
  assert.match(MAKE_INSTALLER, /"\/DSign=1"/);
  assert.match(MAKE_INSTALLER, /"\/Sardiasign=/);
  assert.match(MAKE_INSTALLER, /@iscc\b|\$isccArguments|\$signArguments/, "the signing arguments are added to ISCC's only for a signed run");
  assert.match(MAKE_INSTALLER, /Get-AuthenticodeSignature|Assert-Signed/, "a signed run checks the setup it wrote");
  assert.match(MAKE_INSTALLER, /"\/DShellManifest=\$manifest"/, "the existing definitions are untouched");
});

test("installer-check verifies the signatures of the setup, the uninstaller and the installed programs on a signed run", () => {
  assert.match(INSTALLER_CHECK, /\[switch\]\$RequireSigned/);
  assert.match(INSTALLER_CHECK, /\. \(Join-Path \$PSScriptRoot "signing\.ps1"\)/);
  assert.match(INSTALLER_CHECK, /if \(\$RequireSigned\)[^\n]*\{[^\n]*Assert-Signed[^\n]*\$Setup/, "the setup");
  assert.match(INSTALLER_CHECK, /Assert-Signed[^\n]*"Ardia\.exe"[^\n]*"chrome\.dll"[^\n]*"unins000\.exe"/, "the installed launcher, the engine library and the uninstaller");
});

test("the signing helpers have a Windows CI test and the docs say what a signed and an unsigned build mean", () => {
  const job = jobBlock(WORKFLOW, "webui");
  const check = stepNamed(job, "Check the signing helpers");
  assert.ok(check, "the WebUI job tests the signing helpers");
  assert.ok(check.includes("run: scripts/windows/signing.test.ps1"));
  assert.ok(job.indexOf("name: Check the signing helpers\n") < job.indexOf("name: Build the migrator\n"), "the helpers are tested before anything is built");
  assert.ok(existsSync(join(REPO, "scripts/windows/signing.test.ps1")), "signing.test.ps1 exists");
  const docs = read("docs/windows.md");
  assert.match(docs, /ARDIA_SIGN_ENDPOINT/, "docs/windows.md names the secrets that turn signing on");
  assert.match(docs, /Smart App Control/);
  assert.ok(!/Windows builds are not signed yet, and the alpha publishes/.test(docs), "the doc no longer states the build is simply unsigned");
});

test("the downloads page and the PC note tell a Smart App Control user what to do, because it has no Run anyway", () => {
  for (const path of ["apps/site/src/pages/downloads.astro", "apps/site/src/components/PcNote.astro"]) {
    const text = read(path);
    assert.match(text, /Smart App Control/, `${path} names Smart App Control`);
    assert.match(text, /App (&|&amp;) browser control/, `${path} says where to turn it off`);
  }
  assert.match(read("scripts/windows/publish-alpha.sh"), /Smart App Control/, "the release text names it too");
});
