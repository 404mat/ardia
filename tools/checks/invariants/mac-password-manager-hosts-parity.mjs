import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read } from "../../../scripts/lib/gpui-source.mjs";

const SYSTEM = "crates/app/src/native_messaging/system.rs";
const COPY = "crates/state/src/platform_copy.rs";
const WHATS_SENT = "crates/ui/src/settings/whats_sent.json";
const NON_PASSWORD_MANAGER_HOSTS = new Set(["com.adguard.browser_extension_host.nm"]);
const SYSTEM_PASSWORD_MANAGERS = {
  "com.apple.passwordmanager": "Apple's Passwords",
};

function parseNameList(text) {
  return text
    .split(/,\s+and\s+|\s+and\s+|,\s+/)
    .map((part) => part.trim())
    .filter(Boolean);
}

function diffNames(label, actual, expected, errors) {
  const seen = new Set();
  for (const name of actual) {
    if (seen.has(name)) {
      errors.push(`${label} lists ${name} twice`);
    }
    seen.add(name);
  }
  const expectedSet = new Set(expected);
  const missing = expected.filter((name) => !seen.has(name));
  const extra = actual.filter((name) => !expectedSet.has(name));
  if (missing.length) {
    errors.push(`${label} is missing: ${missing.join(", ")}`);
  }
  if (extra.length) {
    errors.push(`${label} lists unexpected: ${extra.join(", ")}`);
  }
}

function parseKnownHosts(systemSource, errors, exemptions, systemMap) {
  const code = production(systemSource);
  const body = functionBody(code, "known_hosts");
  if (!body) {
    errors.push(`${SYSTEM} no longer declares known_hosts()`);
    return null;
  }
  const callCount = (body.match(/\bknown\s*\(/g) ?? []).length;
  const parsed = [
    ...body.matchAll(/\bknown\s*\(\s*"([^"\n]+)"\s*,\s*"([^"\n]+)"\s*,\s*"([^"\n]+)"\s*,/g),
  ];
  if (parsed.length === 0 || parsed.length !== callCount) {
    errors.push(`${SYSTEM} known_hosts() has ${callCount} known() call(s), but ${parsed.length} could be parsed`);
    return null;
  }
  const seenHosts = new Set();
  const usedExemptions = new Set();
  const knownPasswordManagers = [];
  for (const [, name, , hostPath] of parsed) {
    if (seenHosts.has(name)) {
      errors.push(`${SYSTEM} lists host ${name} twice`);
      continue;
    }
    seenHosts.add(name);
    if (exemptions.has(name)) {
      usedExemptions.add(name);
      continue;
    }
    const bundle = /^\/Applications\/([^/\n]+)\.app\//.exec(hostPath);
    if (!bundle) {
      errors.push(`${SYSTEM} host ${name} path ${hostPath} does not match /Applications/<App>.app/...`);
      continue;
    }
    knownPasswordManagers.push(bundle[1]);
  }
  for (const exempt of exemptions) {
    if (!usedExemptions.has(exempt)) {
      errors.push(`NON_PASSWORD_MANAGER_HOSTS exemption ${exempt} is unused`);
    }
  }
  const systemMatch = /\bpub const SYSTEM_REGISTERED\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/.exec(code);
  if (!systemMatch) {
    errors.push(`${SYSTEM} no longer declares SYSTEM_REGISTERED`);
    return null;
  }
  const seenSystem = new Set();
  const systemPasswordManagers = [];
  for (const [, name] of systemMatch[1].matchAll(/"([^"\n]+)"/g)) {
    if (seenSystem.has(name)) {
      errors.push(`${SYSTEM} SYSTEM_REGISTERED lists ${name} twice`);
      continue;
    }
    seenSystem.add(name);
    if (!Object.hasOwn(systemMap, name)) {
      errors.push(`${SYSTEM} SYSTEM_REGISTERED host ${name} has no SYSTEM_PASSWORD_MANAGERS entry`);
      continue;
    }
    systemPasswordManagers.push(systemMap[name]);
  }
  return { knownPasswordManagers, systemPasswordManagers };
}

function parseMacNoteApps(copySource, knownPasswordManagers, errors) {
  const body = functionBody(production(copySource), "password_manager_apps_note");
  if (!body) {
    errors.push(`${COPY} no longer declares password_manager_apps_note()`);
    return;
  }
  const macCount = (body.match(/\bPlatform::Mac\b/g) ?? []).length;
  const arms = [
    ...body.matchAll(/\bPlatform::Mac(?:\s+if\s+([^=>\n]+))?\s*=>\s*\{?\s*"([^"\n]+)"\s*\}?/g),
  ];
  if (macCount < 2 || arms.length !== macCount) {
    errors.push(`${COPY} password_manager_apps_note() has ${macCount} Platform::Mac arm(s), but ${arms.length} could be parsed`);
    return;
  }
  for (const [, guard, text] of arms) {
    const label = guard ? `${COPY} (Platform::Mac if ${guard.trim()})` : `${COPY} (Platform::Mac)`;
    const sentence = /^(.+?)\s+extensions connect to their Mac apps\./.exec(text);
    if (!sentence) {
      errors.push(`${label} no longer names apps before "extensions connect to their Mac apps."`);
      continue;
    }
    diffNames(label, parseNameList(sentence[1]), knownPasswordManagers, errors);
  }
}

function parseWhatsSentApps(whatsSentSource, expectedManagers, errors) {
  let parsed;
  try {
    parsed = JSON.parse(whatsSentSource);
  } catch (error) {
    errors.push(`${WHATS_SENT} is not valid JSON: ${error.message}`);
    return;
  }
  const items = (Array.isArray(parsed?.groups) ? parsed.groups : [])
    .flatMap((group) => (Array.isArray(group?.items) ? group.items : []))
    .filter((item) => typeof item === "string");
  const matches = items
    .map((item) =>
      /^At launch on macOS while sharing is on: how many of the password managers Ardia connects to \(([^)]+)\)/.exec(
        item,
      ),
    )
    .filter(Boolean);
  if (matches.length !== 1) {
    errors.push(`${WHATS_SENT} has ${matches.length} macOS password manager disclosure(s), expected 1`);
    return;
  }
  diffNames(WHATS_SENT, parseNameList(matches[0][1]), expectedManagers, errors);
}

function parityErrors({
  systemSource,
  copySource,
  whatsSentSource,
  exemptions = NON_PASSWORD_MANAGER_HOSTS,
  systemMap = SYSTEM_PASSWORD_MANAGERS,
}) {
  const errors = [];
  const hosts = parseKnownHosts(systemSource, errors, exemptions, systemMap);
  if (!hosts) {
    return errors;
  }
  parseMacNoteApps(copySource, hosts.knownPasswordManagers, errors);
  parseWhatsSentApps(
    whatsSentSource,
    [...hosts.knownPasswordManagers, ...hosts.systemPasswordManagers],
    errors,
  );
  return errors;
}

function makeSystem(hosts, systemRegistered = ["com.apple.passwordmanager"]) {
  const knownEntries = hosts
    .map(
      ({ name, description, path }) =>
        `known("${name}", "${description}", "${path}", &["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]),`,
    )
    .join("\n");
  const systemEntries = systemRegistered.map((name) => `"${name}"`).join(", ");
  return `
pub fn known_hosts() -> Vec<KnownHost> {
    vec![
        ${knownEntries}
    ]
}
pub const SYSTEM_REGISTERED: &[&str] = &[${systemEntries}];
`;
}

function makeCopy(inAppsList, elsewhereList = inAppsList) {
  return `
pub const fn password_manager_apps_note(platform: Platform, in_applications: bool) -> &'static str {
    match platform {
        Platform::Linux => "Linux copy.",
        Platform::Windows => "Windows copy.",
        Platform::Mac if in_applications => {
            "${inAppsList} extensions connect to their Mac apps. For 1Password, add Ardia once."
        }
        Platform::Mac => {
            "${elsewhereList} extensions connect to their Mac apps. For 1Password, move Ardia."
        }
    }
}
`;
}

function makeWhatsSent(list) {
  return JSON.stringify({
    groups: [
      {
        title: "Usage",
        items: [
          `At launch on macOS while sharing is on: how many of the password managers Ardia connects to (${list}) have a helper Ardia could register.`,
        ],
      },
    ],
  });
}

test("Mac password manager hosts stay in sync across known_hosts(), platform_copy.rs, and whats_sent.json (#15478)", () => {
  assert.deepEqual(
    parityErrors({
      systemSource: read(SYSTEM),
      copySource: read(COPY),
      whatsSentSource: read(WHATS_SENT),
    }),
    [],
  );
});

test("Mac password manager host parity check rejects drift in every direction", () => {
  const baseHosts = [
    {
      name: "com.1password.1password",
      description: "1Password",
      path: "/Applications/1Password.app/Contents/MacOS/helper",
    },
    {
      name: "com.8bit.bitwarden",
      description: "Bitwarden",
      path: "/Applications/Bitwarden.app/Contents/MacOS/desktop_proxy",
    },
    {
      name: "com.adguard.browser_extension_host.nm",
      description: "AdGuard",
      path: "/Applications/Adguard.app/Contents/MacOS/adguard-nm",
    },
  ];
  const baseCopy = makeCopy("1Password and Bitwarden");
  const baseWhatsSent = makeWhatsSent("1Password, Bitwarden and Apple's Passwords");

  assert.deepEqual(
    parityErrors({
      systemSource: makeSystem(baseHosts),
      copySource: baseCopy,
      whatsSentSource: baseWhatsSent,
    }),
    [],
  );

  const withStrongbox = [
    ...baseHosts,
    {
      name: "com.markmcguill.strongbox",
      description: "Strongbox",
      path: "/Applications/Strongbox.app/Contents/MacOS/afproxy",
    },
  ];
  const missingBoth = parityErrors({
    systemSource: makeSystem(withStrongbox),
    copySource: baseCopy,
    whatsSentSource: baseWhatsSent,
  });
  assert.equal(missingBoth.length, 3);
  assert.ok(missingBoth.some((err) => err.includes("Platform::Mac if in_applications") && err.includes("Strongbox")));
  assert.ok(missingBoth.some((err) => err.includes("(Platform::Mac)") && err.includes("Strongbox")));
  assert.ok(missingBoth.some((err) => err.includes(WHATS_SENT) && err.includes("Strongbox")));

  const oneArmStale = parityErrors({
    systemSource: makeSystem(withStrongbox),
    copySource: makeCopy("1Password, Bitwarden and Strongbox", "1Password and Bitwarden"),
    whatsSentSource: makeWhatsSent("1Password, Bitwarden, Strongbox and Apple's Passwords"),
  });
  assert.deepEqual(oneArmStale, [`${COPY} (Platform::Mac) is missing: Strongbox`]);

  const staleWhatsSent = parityErrors({
    systemSource: makeSystem(withStrongbox),
    copySource: makeCopy("1Password, Bitwarden and Strongbox"),
    whatsSentSource: baseWhatsSent,
  });
  assert.deepEqual(staleWhatsSent, [`${WHATS_SENT} is missing: Strongbox`]);

  const extraNames = parityErrors({
    systemSource: makeSystem(baseHosts),
    copySource: makeCopy("1Password, Bitwarden and Phantom"),
    whatsSentSource: makeWhatsSent("1Password, Bitwarden, Phantom and Apple's Passwords"),
  });
  assert.equal(extraNames.length, 3);
  assert.ok(extraNames.every((err) => err.includes("unexpected: Phantom")));

  const unmappedSystem = parityErrors({
    systemSource: makeSystem(baseHosts, ["com.apple.passwordmanager", "com.example.vault"]),
    copySource: baseCopy,
    whatsSentSource: baseWhatsSent,
  });
  assert.deepEqual(unmappedSystem, [
    `${SYSTEM} SYSTEM_REGISTERED host com.example.vault has no SYSTEM_PASSWORD_MANAGERS entry`,
  ]);

  const missingApple = parityErrors({
    systemSource: makeSystem(baseHosts),
    copySource: baseCopy,
    whatsSentSource: makeWhatsSent("1Password and Bitwarden"),
  });
  assert.deepEqual(missingApple, [`${WHATS_SENT} is missing: Apple's Passwords`]);

  const unusedExemption = parityErrors({
    systemSource: makeSystem(baseHosts.slice(0, 2)),
    copySource: baseCopy,
    whatsSentSource: baseWhatsSent,
  });
  assert.deepEqual(unusedExemption, [
    "NON_PASSWORD_MANAGER_HOSTS exemption com.adguard.browser_extension_host.nm is unused",
  ]);

  const nonLiteralCall = `
pub fn known_hosts() -> Vec<KnownHost> {
    let path = dynamic_path();
    vec![
        known("com.1password.1password", "1Password", path, &["a"]),
    ]
}
pub const SYSTEM_REGISTERED: &[&str] = &["com.apple.passwordmanager"];
`;
  const dynamicErrors = parityErrors({
    systemSource: nonLiteralCall,
    copySource: baseCopy,
    whatsSentSource: baseWhatsSent,
  });
  assert.deepEqual(dynamicErrors, [
    `${SYSTEM} known_hosts() has 1 known() call(s), but 0 could be parsed`,
  ]);
});
