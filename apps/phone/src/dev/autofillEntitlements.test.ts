import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
const entitlements = (name: string) => read(`../../ios/Config/${name}`);
const groups = (plist: string) => [...(plist.match(/<key>keychain-access-groups<\/key>\s*<array>([\s\S]*?)<\/array>/)?.[1] ?? "").matchAll(/<string>([^<]+)<\/string>/g)].map((match) => match[1]);
const LOGINS = "$(AppIdentifierPrefix)com.ardia.browser.ios.logins";
const AUTOFILL = "com.apple.developer.authentication-services.autofill-credential-provider";

test("only the app and its AutoFill extension can read the mirrored passwords' keychain group", () => {
  for (const app of ["Ardia.entitlements", "Ardia-DefaultBrowser.entitlements"]) {
    assert.deepEqual(groups(entitlements(app)), ["$(AppIdentifierPrefix)com.ardia.browser.ios", LOGINS], `${app}: the app's own group stays first, so the sync key and other items it adds keep landing there`);
  }
  assert.deepEqual(groups(entitlements("AutoFill.entitlements")), [LOGINS]);
  for (const other of ["Share.entitlements", "Widgets.entitlements", "Open.entitlements"]) assert.deepEqual(groups(entitlements(other)), [], other);
});

test("the AutoFill extension is a password provider with no configuration screen; the app holds the provider entitlement too, which iOS needs to list and turn on its extension", () => {
  for (const holder of ["AutoFill.entitlements", "Ardia.entitlements", "Ardia-DefaultBrowser.entitlements"]) assert.match(entitlements(holder), new RegExp(`<key>${AUTOFILL.replaceAll(".", "\\.")}</key>\\s*<true/>`), holder);
  for (const other of ["Share.entitlements", "Widgets.entitlements", "Open.entitlements"]) assert.equal(entitlements(other).includes(AUTOFILL), false, other);
  const info = read("../../ios/Config/AutoFill-Info.plist");
  assert.match(info, /<string>com\.apple\.authentication-services-credential-provider-ui<\/string>/);
  assert.match(info, /<key>ProvidesPasswords<\/key>\s*<true\/>/);
  assert.match(info, /<key>ASCredentialProviderExtensionShowsConfigurationUI<\/key>\s*<false\/>/);
  assert.match(info, /<key>ArdiaLoginsAccessGroup<\/key>\s*<string>\$\(AppIdentifierPrefix\)com\.ardia\.browser\.ios\.logins<\/string>/);
  assert.match(read("../../ios/Ardia/Info.plist"), /<key>ArdiaLoginsAccessGroup<\/key>\s*<string>\$\(AppIdentifierPrefix\)com\.ardia\.browser\.ios\.logins<\/string>/);
  const project = read("../../ios/Ardia.xcodeproj/project.pbxproj");
  assert.equal([...project.matchAll(/PRODUCT_BUNDLE_IDENTIFIER = com\.ardia\.browser\.ios\.autofill;/g)].length, 2);
  assert.match(project, /ArdiaAutoFill\.appex in Embed Foundation Extensions/);
});
