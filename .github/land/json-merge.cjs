#!/usr/bin/env node
const fs = require("node:fs");
const { isDeepStrictEqual } = require("node:util");

const MERGED_FILES = [
  "crates/ardia-telemetry/port-fields.json",
  "crates/ardia-ui/src/settings/whats_sent.json",
  "apps/browser/src/boundaries.json",
];

class Conflict extends Error {}

const ABSENT = Symbol("absent");

function isObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function keyOf(item) {
  return JSON.stringify(item);
}

function isSubsequence(base, side) {
  let at = 0;
  for (const item of side) {
    if (at < base.length && isDeepStrictEqual(base[at], item)) at += 1;
  }
  return at === base.length;
}

function insertionsBetweenAnchors(base, side) {
  const gaps = Array.from({ length: base.length + 1 }, () => []);
  let at = 0;
  for (const item of side) {
    if (at < base.length && isDeepStrictEqual(base[at], item)) at += 1;
    else gaps[at].push(item);
  }
  return gaps;
}

function mergeArrays(base, ours, theirs, where) {
  if (!Array.isArray(base) || !isSubsequence(base, ours) || !isSubsequence(base, theirs)) {
    throw new Conflict(`${where}: both sides changed this list in ways that aren't only insertions`);
  }
  if (ours.length - base.length + theirs.length - base.length === 0) return ours;
  const ourGaps = insertionsBetweenAnchors(base, ours);
  const theirGaps = insertionsBetweenAnchors(base, theirs);
  const merged = [];
  for (let index = 0; index <= base.length; index += 1) {
    const seen = new Set(ourGaps[index].map(keyOf));
    merged.push(...ourGaps[index]);
    for (const item of theirGaps[index]) if (!seen.has(keyOf(item))) merged.push(item);
    if (index < base.length) merged.push(base[index]);
  }
  return merged;
}

function isSorted(keys) {
  for (let index = 1; index < keys.length; index += 1) if (keys[index - 1] > keys[index]) return false;
  return true;
}

function mergeObjects(base, ours, theirs, where) {
  const baseObject = isObject(base) ? base : {};
  const keys = [...Object.keys(ours)];
  for (const key of Object.keys(theirs)) if (!Object.prototype.hasOwnProperty.call(ours, key)) keys.push(key);
  for (const key of Object.keys(baseObject)) if (!keys.includes(key)) keys.push(key);
  const result = {};
  for (const key of keys) {
    const pick = (object) => (Object.prototype.hasOwnProperty.call(object, key) ? object[key] : ABSENT);
    const value = merge(pick(baseObject), pick(ours), pick(theirs), `${where}.${key}`);
    if (value !== ABSENT) result[key] = value;
  }
  const ourKeys = Object.keys(ours);
  if (ourKeys.length > 1 && isSorted(ourKeys) && isSorted(Object.keys(theirs))) {
    return Object.fromEntries(Object.keys(result).sort().map((key) => [key, result[key]]));
  }
  return result;
}

function merge(base, ours, theirs, where = "$") {
  if (isDeepStrictEqual(ours, theirs)) return ours;
  if (isDeepStrictEqual(base, ours)) return theirs;
  if (isDeepStrictEqual(base, theirs)) return ours;
  if (ours === ABSENT || theirs === ABSENT) throw new Conflict(`${where}: one side removed what the other changed`);
  if (isObject(ours) && isObject(theirs) && (base === ABSENT || isObject(base))) return mergeObjects(base, ours, theirs, where);
  if (Array.isArray(ours) && Array.isArray(theirs)) return mergeArrays(base === ABSENT ? [] : base, ours, theirs, where);
  throw new Conflict(`${where}: both sides set different values`);
}

function indentOf(text) {
  const match = /^\{\r?\n([ \t]+)\S/.exec(text);
  return match ? match[1] : 2;
}

function mergeTexts(baseText, ourText, theirText) {
  const parse = (text, side) => {
    try {
      return JSON.parse(text);
    } catch (error) {
      throw new Conflict(`${side} isn't valid JSON: ${error.message}`);
    }
  };
  const merged = merge(baseText.trim() ? parse(baseText, "the common ancestor") : ABSENT, parse(ourText, "ours"), parse(theirText, "theirs"));
  const trailing = /\n$/.test(ourText) ? "\n" : "";
  return JSON.stringify(merged, null, indentOf(ourText)) + trailing;
}

function main(argv) {
  const [basePath, ourPath, theirPath, name] = argv;
  try {
    const text = mergeTexts(fs.readFileSync(basePath, "utf8"), fs.readFileSync(ourPath, "utf8"), fs.readFileSync(theirPath, "utf8"));
    fs.writeFileSync(ourPath, text);
    return 0;
  } catch (error) {
    if (!(error instanceof Conflict)) throw error;
    process.stderr.write(`json-merge ${name || ourPath}: ${error.message}\n`);
    return 1;
  }
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));

module.exports = { MERGED_FILES, Conflict, merge, mergeTexts, main };
