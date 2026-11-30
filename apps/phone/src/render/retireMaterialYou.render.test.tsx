import * as database from "../state/store/browserDatabase";
import { retireMaterialYou } from "../state/settings/actions";
import { currentPreferences, usePreferences } from "../state/settings/store";

afterEach(() => jest.restoreAllMocks());

test("retiring Material You at launch turns it off and saves that", () => {
  usePreferences.setState({ materialYou: true });
  const write = jest.spyOn(database, "writePreference");
  expect(() => retireMaterialYou()).not.toThrow();
  expect(currentPreferences().materialYou).toBe(false);
  expect(write).toHaveBeenCalled();
});

test("a failed write while retiring Material You still shows the iPhone design and never stops the browser from starting", () => {
  usePreferences.setState({ materialYou: true });
  jest.spyOn(database, "writePreference").mockImplementation(() => {
    throw new Error("disk I/O error");
  });
  expect(() => retireMaterialYou()).not.toThrow();
  expect(currentPreferences().materialYou).toBe(false);
});

test("retiring Material You when it is already off writes nothing", () => {
  usePreferences.setState({ materialYou: false });
  const write = jest.spyOn(database, "writePreference");
  retireMaterialYou();
  expect(write).not.toHaveBeenCalled();
});
