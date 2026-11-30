#!/usr/bin/env node
// Writes the React Native app's telemetry schema, every event and the keys of its properties, as JSON.
//
//   node scripts/telemetry/old-app-fields.mjs [--check]
//
// Writes crates/ardia-telemetry/old-app-fields.json. The keys come from the TypeScript checker: the property
// names of the type of each capture(event, props) argument under apps/browser/src, spreads and helper return
// types included; packages under node_modules are left unresolved, so the result is the same with or without an
// install. --check exits 1 when the checked-in file is out of date. TYPESCRIPT_DIR picks the typescript package.
import { createRequire } from "node:module";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

if (process.argv.includes("--help") || process.argv.includes("-h")) {
  const lines = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
  console.log(lines.slice(0, lines.findIndex((line) => !line.startsWith("//"))).map((line) => line.replace(/^\/\/ ?/, "")).join("\n"));
  process.exit(0);
}

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const out = join(repo, "crates/ardia-telemetry/old-app-fields.json");
const candidates = [process.env.TYPESCRIPT_DIR, join(repo, "node_modules/typescript"), join(process.env.HOME ?? "", "ardia/node_modules/typescript")].filter(Boolean);
const typescriptDir = candidates.find((dir) => existsSync(join(dir, "package.json")));
if (!typescriptDir) {
  console.error("old-app-fields: typescript is not installed (pnpm install)");
  process.exit(69);
}
const ts = createRequire(import.meta.url)(typescriptDir);

const app = join(repo, "apps/browser");
const configPath = join(app, "tsconfig.json");
const config = ts.getParsedCommandLineOfConfigFile(configPath, { noEmit: true }, { ...ts.sys, onUnRecoverableConfigFileDiagnostic: () => {} });
const roots = config.fileNames.filter((file) => /\.(ts|tsx)$/.test(file) && !/\.test\.|\/fixtures\/|\.d\.ts$/.test(file));
const options = { ...config.options, noEmit: true, types: [], paths: {} };
const host = ts.createCompilerHost(options);
const ownFile = (file) => !file.includes("/node_modules/") || resolve(file).startsWith(resolve(typescriptDir));
const fileExists = host.fileExists.bind(host);
host.fileExists = (file) => ownFile(file) && fileExists(file);
host.directoryExists = (dir) => !dir.includes("/node_modules") && ts.sys.directoryExists(dir);
const program = ts.createProgram(roots, options, host);
const checker = program.getTypeChecker();

const events = new Map();
const unresolved = [];

function eventName(node) {
  const type = checker.getTypeAtLocation(node);
  if (type.isStringLiteral()) return [type.value];
  if (type.isUnion() && type.types.every((part) => part.isStringLiteral())) return type.types.map((part) => part.value);
  return [];
}

function keysOf(node) {
  const type = checker.getTypeAtLocation(node);
  const keys = new Set();
  const visit = (part) => {
    if (part.isUnion()) return part.types.forEach(visit);
    for (const property of checker.getPropertiesOfType(part)) keys.add(property.getName());
    if (checker.getIndexInfosOfType(part).length > 0) keys.add("*");
  };
  visit(type);
  return keys;
}

const FORWARDERS = new Set(["noteTopAppsSharing"]);
const PASS_THROUGH = new Set(["src/state/telemetry/client.ts", "src/state/telemetry/topAppsSharing.ts"]);

function isTelemetryCapture(call) {
  const callee = call.expression;
  const name = ts.isIdentifier(callee) ? callee.text : ts.isPropertyAccessExpression(callee) ? callee.name.text : "";
  if (name !== "capture" && !FORWARDERS.has(name)) return false;
  const symbol = checker.getSymbolAtLocation(ts.isIdentifier(callee) ? callee : callee.name);
  const target = symbol && symbol.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(symbol) : symbol;
  const declaration = target?.declarations?.[0];
  if (!declaration) return false;
  const file = relative(app, declaration.getSourceFile().fileName);
  return file.startsWith("src/state/telemetry/");
}

for (const source of program.getSourceFiles()) {
  if (!source.fileName.startsWith(join(app, "src")) || source.isDeclarationFile) continue;
  const visit = (node) => {
    if (ts.isCallExpression(node) && node.arguments.length >= 2 && isTelemetryCapture(node)) {
      const names = eventName(node.arguments[0]);
      const keys = keysOf(node.arguments[1]);
      const at = `${relative(repo, source.fileName)}:${source.getLineAndCharacterOfPosition(node.getStart()).line + 1}`;
      if (names.length === 0 && !PASS_THROUGH.has(relative(app, source.fileName))) unresolved.push(at);
      for (const name of names) {
        const entry = events.get(name) ?? { keys: new Set(), from: new Set() };
        for (const key of keys) entry.keys.add(key);
        entry.from.add(relative(repo, source.fileName));
        events.set(name, entry);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
}

if (unresolved.length > 0) {
  console.error(`old-app-fields: event name not a string literal at ${unresolved.join(", ")}`);
  process.exit(1);
}

const schema = {};
for (const name of [...events.keys()].sort()) {
  const { keys, from } = events.get(name);
  schema[name] = { from: [...from].sort(), fields: [...keys].sort() };
}
const text = `${JSON.stringify(schema, null, 1)}\n`;
if (process.argv.includes("--check")) {
  const current = existsSync(out) ? readFileSync(out, "utf8") : "";
  if (current !== text) {
    console.error(`old-app-fields: ${relative(repo, out)} is out of date; run node scripts/telemetry/old-app-fields.mjs`);
    process.exit(1);
  }
  process.exit(0);
}
writeFileSync(out, text);
console.log(`old-app-fields: ${Object.keys(schema).length} events, ${Object.values(schema).reduce((n, e) => n + e.fields.length, 0)} fields`);
