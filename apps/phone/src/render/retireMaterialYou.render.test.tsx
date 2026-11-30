import * as database from "../state/store/browserDatabase";
import * as telemetry from "../state/telemetry/telemetry";
import { retireMaterialYou } from "../state/settings/actions";
import { currentPreferences, usePreferences } from "../state/settings/store";

afterEach(() => jest.restoreAllMocks());

test("retiring Material You at launch turns it off, saves that and counts it once", () => {
  usePreferences.setState({ materialYou: true });
  const write = jest.spyOn(database, "writePreference");
  const counted = jest.spyOn(telemetry, "countUsage");
  expect(() => retireMaterialYou()).not.toThrow();
  expect(currentPreferences().materialYou).toBe(false);
  expect(write).toHaveBeenCalled();
  expect(counted).toHaveBeenCalledWith("material_you_turned_off");
  retireMaterialYou();
  expect(counted).toHaveBeenCalledTimes(1);
});

test("a failed write while retiring Material You still shows the iPhone design, counts nothing and never stops the browser from starting", () => {
  usePreferences.setState({ materialYou: true });
  jest.spyOn(database, "writePreference").mockImplementation(() => {
    throw new Error("disk I/O error");
  });
  const counted = jest.spyOn(telemetry, "countUsage");
  expect(() => retireMaterialYou()).not.toThrow();
  expect(currentPreferences().materialYou).toBe(false);
  expect(counted).not.toHaveBeenCalled();
});

test("a counter that throws while retiring Material You never stops the browser from starting", () => {
  usePreferences.setState({ materialYou: true });
  jest.spyOn(telemetry, "countUsage").mockImplementation(() => {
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
