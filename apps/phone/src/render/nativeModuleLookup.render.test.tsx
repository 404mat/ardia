import fs from "fs";

const core = require("expo-modules-core") as { requireOptionalNativeModule: (name: string) => unknown };

const ABSENT_MODULE = ["ArdiaPhone", "LookupProbe"].join("");

const lookUpFromHere = () => core.requireOptionalNativeModule(ABSENT_MODULE);

afterEach(() => jest.restoreAllMocks());

test("a native module lookup reads each source file on its stack once per test file, however often a render repeats it", () => {
  const read = jest.spyOn(fs, "readFileSync");
  const readsOfThisFile = () => read.mock.calls.filter(([path]) => path === __filename).length;
  expect(lookUpFromHere()).toBeNull();
  const first = readsOfThisFile();
  expect(first).toBeGreaterThan(0);
  for (let call = 0; call < 50; call++) expect(lookUpFromHere()).toBeNull();
  expect(readsOfThisFile()).toBe(first);
});
