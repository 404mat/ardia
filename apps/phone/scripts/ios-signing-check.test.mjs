import assert from "node:assert/strict";
import test from "node:test";
import { parsePlist, plutil, signingProblems } from "./ios-signing-check.mjs";

const onMac = process.platform === "darwin";
const needsPlutil = { skip: onMac ? false : "plutil exists only on macOS, where release-ios runs this check" };

const TEAM = "ABCDE12345";
const LOGINS = `${TEAM}.com.ardia.browser.ios.logins`;

const converted = new Map();

const fixtureConvert = (document) => (converted.has(document) ? { status: 0, stdout: converted.get(document) } : { status: 1, stdout: "" });

const plist = (entries) => {
  const value = (v) =>
    v === true ? "<true/>" : v === false ? "<false/>" : Array.isArray(v) ? `<array>${v.map(value).join("")}</array>` : `<string>${String(v).replace(/&/g, "&amp;")}</string>`;
  return `<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<dict>\n${Object.entries(entries)
    .map(([k, v]) => `\t<key>${k}</key>\n\t${value(v)}`)
    .join("\n")}\n</dict>\n</plist>\n`;
};

const known = (entries) => {
  const document = plist(entries);
  converted.set(document, JSON.stringify(entries));
  return document;
};

const good = () => ({
  "Ardia.app": {
    "application-identifier": `${TEAM}.com.ardia.browser.ios`,
    "com.apple.security.application-groups": ["group.com.ardia.browser.ios"],
    "com.apple.developer.authentication-services.autofill-credential-provider": true,
    "keychain-access-groups": [`${TEAM}.com.ardia.browser.ios`, LOGINS],
    "com.apple.developer.web-browser": true,
  },
  "ArdiaAutoFill.appex": {
    "application-identifier": `${TEAM}.com.ardia.browser.ios.autofill`,
    "com.apple.security.application-groups": ["group.com.ardia.browser.ios"],
    "com.apple.developer.authentication-services.autofill-credential-provider": true,
    "keychain-access-groups": [LOGINS],
  },
  "ArdiaShare.appex": { "application-identifier": `${TEAM}.com.ardia.browser.ios.share`, "com.apple.security.application-groups": ["group.com.ardia.browser.ios"] },
  "ArdiaWidgets.appex": { "application-identifier": `${TEAM}.com.ardia.browser.ios.widgets` },
  "ArdiaOpen.appex": { "application-identifier": `${TEAM}.com.ardia.browser.ios.open` },
});

const check = (bundles, { failing = {}, info = { "Ardia.app": LOGINS, "ArdiaAutoFill.appex": LOGINS }, defaultBrowser = "YES", convert = fixtureConvert } = {}) =>
  signingProblems({
    app: "/build/Ardia.app",
    defaultBrowser,
    convert,
    entitlementsOf: (path) => {
      const name = path.split("/").pop();
      if (name in failing) return failing[name];
      return bundles[name] ? { status: 0, stdout: known(bundles[name]) } : { status: 1, stdout: "" };
    },
    infoValue: (path) => info[path.split("/").pop()],
  });

test("a correctly signed app passes", () => {
  assert.deepEqual(check(good()), []);
});

test("plutil reads exact values, entities and nesting, and refuses a malformed document", needsPlutil, () => {
  assert.deepEqual(parsePlist(plist({ a: ["x&y", "z"], b: true, c: false, d: "" })), { a: ["x&y", "z"], b: true, c: false, d: "" });
  assert.throws(() => parsePlist("<plist><dict><key>a</key><string>x</dict></plist>"));
  assert.deepEqual(check(good(), { convert: plutil }), []);
});

test("round 6: an unclosed <true> and a closing </dict/> are refused", needsPlutil, () => {
  const body = plist({ "keychain-access-groups": [LOGINS], b: true });
  for (const stdout of [body.replace("<true/>", "<true>"), body.replace("</dict>\n</plist>", "</dict/>\n</plist>")]) {
    assert.throws(() => parsePlist(stdout), undefined, stdout);
    const problems = check(good(), { convert: plutil, failing: { "ArdiaOpen.appex": { status: 0, stdout } } });
    assert.match(problems.join("\n"), /ArdiaOpen's entitlements aren't a readable plist/, stdout);
  }
});

const afterFirstPlist = () => {
  const body = plist({ "keychain-access-groups": [LOGINS] });
  return [body.replace("</plist>", "</plist>trailing</plist>"), body.replace("</plist>", "</plist></plist>"), body.replace("</plist>", "</plist>\n<!-- -->")];
};

test("round 7: a second </plist>, or anything after the first, is refused before any converter runs", () => {
  for (const stdout of afterFirstPlist()) {
    assert.throws(() => parsePlist(stdout, () => { throw new Error("the converter ran"); }), /malformed plist/, stdout);
  }
});

test("round 7: plutil never gets to read past the first </plist>", needsPlutil, () => {
  for (const stdout of afterFirstPlist()) assert.throws(() => parsePlist(stdout), undefined, stdout);
  assert.doesNotThrow(() => parsePlist(plist({ "keychain-access-groups": [LOGINS] })));
});

test("the check reads the converter's JSON and requires a dictionary root on every host", () => {
  converted.set("<plist><array/></plist>", "[]");
  converted.set("<plist><true/></plist>", "true");
  for (const stdout of ["<plist><array/></plist>", "<plist><true/></plist>", "<plist><dict/></plist>trailing"]) {
    assert.match(check(good(), { failing: { "ArdiaOpen.appex": { status: 0, stdout } } }).join("\n"), /ArdiaOpen's entitlements aren't a readable plist/, stdout);
  }
});

test("round 3 finding 12: a sibling whose signature can't be read fails instead of passing as empty", () => {
  for (const failure of [{ status: 1, stdout: "" }, { status: 0, stdout: "" }, { status: null, stdout: "" }, { status: 0, stdout: "not a plist" }]) {
    const problems = check(good(), { failing: { "ArdiaWidgets.appex": failure } });
    assert.equal(problems.length, 1, JSON.stringify(failure));
    assert.match(problems[0], /ArdiaWidgets/);
  }
  const reading = good();
  reading["ArdiaShare.appex"]["keychain-access-groups"] = [LOGINS];
  assert.match(check(reading).join("\n"), /ArdiaShare can read a keychain group other than its own/);
});

test("a sibling may carry only Xcode's default keychain group, its own identifier, never the logins group", () => {
  const defaults = good();
  for (const name of ["ArdiaShare", "ArdiaWidgets", "ArdiaOpen"]) {
    const bundle = `${name}.appex`;
    defaults[bundle]["keychain-access-groups"] = [defaults[bundle]["application-identifier"]];
  }
  assert.deepEqual(check(defaults), [], "the default group Xcode signs into each extension passes");
  const cases = [
    [LOGINS],
    [`${TEAM}.com.ardia.browser.ios.share`, LOGINS],
    [`${TEAM}.com.ardia.browser.ios`],
    [`${TEAM}.com.ardia.browser.ios.open`],
    [`OTHER12345.com.ardia.browser.ios.share`],
    [],
    "not-a-list",
  ];
  for (const groups of cases) {
    const bundles = good();
    bundles["ArdiaShare.appex"]["keychain-access-groups"] = groups;
    assert.match(check(bundles).join("\n"), /ArdiaShare can read a keychain group other than its own/, JSON.stringify(groups));
  }
});

test("round 3 finding 12: app groups and keychain groups must be exactly the expected values", () => {
  const cases = [
    ["Ardia.app", "com.apple.security.application-groups", ["group.com.ardia.browser.ios.other"], /app's app groups/],
    ["Ardia.app", "com.apple.security.application-groups", ["group.com.ardia.browser.ios", "group.evil"], /app's app groups/],
    ["ArdiaAutoFill.appex", "com.apple.security.application-groups", ["xgroup.com.ardia.browser.ios"], /ArdiaAutoFill's app groups/],
    ["Ardia.app", "keychain-access-groups", [LOGINS, `${TEAM}.com.ardia.browser.ios`], /own group first/],
    ["Ardia.app", "keychain-access-groups", [`${TEAM}.com.ardia.browser.ios`, `${TEAM}.com.ardia.browser.ios.logins.x`], /own group first/],
    ["ArdiaAutoFill.appex", "keychain-access-groups", [LOGINS, `${TEAM}.com.ardia.browser.ios`], /expected only/],
    ["ArdiaAutoFill.appex", "application-identifier", `OTHER12345.com.ardia.browser.ios.autofill`, /application-identifier/],
    ["ArdiaAutoFill.appex", "com.apple.developer.authentication-services.autofill-credential-provider", false, /credential provider/],
    ["Ardia.app", "com.apple.developer.authentication-services.autofill-credential-provider", false, /credential provider/],
  ];
  for (const [bundle, key, value, problem] of cases) {
    const bundles = good();
    bundles[bundle][key] = value;
    assert.match(check(bundles).join("\n"), problem, `${bundle} ${key}`);
  }
  assert.match(check(good(), { info: { "Ardia.app": LOGINS, "ArdiaAutoFill.appex": `${TEAM}.com.ardia.browser.ios` } }).join("\n"), /ArdiaAutoFill's ArdiaLoginsAccessGroup/);
  assert.match(check(good(), { defaultBrowser: "NO" }).join("\n"), /default browser/);
});

test("an unreadable app or extension signature is a failure, not a pass", () => {
  assert.match(check(good(), { failing: { "Ardia.app": { status: 1, stdout: "" } } }).join("\n"), /Ardia.app's signature can't be read/);
  assert.match(check(good(), { failing: { "ArdiaAutoFill.appex": { status: 0, stdout: " " } } }).join("\n"), /ArdiaAutoFill's signature can't be read/);
});

test("entitlements whose root isn't a dictionary are a failure", needsPlutil, () => {
  for (const stdout of ['<plist version="1.0"><array><string>x</string></array></plist>', '<plist version="1.0"><string>x</string></plist>', '<plist version="1.0"><true/></plist>']) {
    const problems = check(good(), { convert: plutil, failing: { "ArdiaOpen.appex": { status: 0, stdout } } });
    assert.equal(problems.length, 1, stdout);
    assert.match(problems[0], /ArdiaOpen's entitlements aren't a readable plist/);
  }
});

test("a document with anything after its root dictionary is refused", needsPlutil, () => {
  const body = plist({ "keychain-access-groups": [LOGINS] });
  for (const stdout of [body.replace("</plist>", "</plist><dict><key>x</key><true/></dict>"), body.replace("</dict>\n</plist>", "</dict><dict></dict>\n</plist>"), body.replace("</plist>", "</plist>trailing"), body.replace("<plist", "<plist><plist")]) {
    assert.throws(() => parsePlist(stdout), undefined, stdout);
  }
  assert.doesNotThrow(() => parsePlist(body));
});

test("stray text between or after tags is refused", needsPlutil, () => {
  const body = plist({ "keychain-access-groups": [LOGINS] });
  for (const stdout of [body.replace("</key>", "</key>stray"), body.replace("<array>", "<array>stray"), body.replace("<dict>", "<dict>stray")]) {
    assert.throws(() => parsePlist(stdout), undefined, stdout);
  }
});
