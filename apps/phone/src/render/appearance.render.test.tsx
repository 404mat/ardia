import { Platform, StyleSheet } from "react-native";
import { act, type ReactTestInstance } from "react-test-renderer";
import { SettingsView } from "../components/settings/SettingsView";
import { ChromeSurface, chromeInk, DesignProvider, LookFrost, LookGlass, SURFACES_FROST, useTheme } from "../components/ui";
import { GLASS_CLARITY_WORDS } from "../components/settings/glassClarity";
import { setGlassClarity, settleGlassClarity } from "../state/settings/actions";
import * as telemetry from "../state/telemetry/telemetry";
import type { Design } from "../lib/design";
import { setAppearanceDesign } from "../state/settings/appearance";
import { openSettings, pushSettings } from "../state/settings/nav";
import { usePreferences } from "../state/settings/store";
import { PHONE_LAYOUT, useScreenLayout } from "../state/app/screenLayout";
import { OFF_STATUS, useSync } from "../state/sync/store";
import { renderSurface, textOf, unmount, withTabs } from "../../test/render/harness";

const mockSystem = { reduceTransparency: false };
jest.mock("../state/app/systemLook", () => ({ ...jest.requireActual("../state/app/systemLook"), useReduceTransparency: () => mockSystem.reduceTransparency }));

const overrides: ("light" | "dark" | null)[] = [];
jest.mock("../platform/look", () => ({ ...jest.requireActual("../platform/look"), overrideColorScheme: (scheme: "light" | "dark" | null) => overrides.push(scheme) }));

const lookModule = require("@ardia/phone-native/src/look") as typeof import("@ardia/phone-native/src/look");

type Root = ReturnType<typeof renderSurface>;
type MacLook = { interfaceStyle: "glass" | "classic" | null; appearance: "auto" | "light" | "dark" | null };

function withSync(look: MacLook | null, enabled = true) {
  act(() =>
    useSync.setState((state) => ({
      ...state,
      status: { ...OFF_STATUS, isEnabled: enabled, phase: enabled ? "updated" : "off" },
      view: { devices: [], profiles: [], search: null, look, syncedAt: enabled ? 1 : null, selectedProfileId: null, receivers: [] },
    })),
  );
}

function useDesignFor(design: Design) {
  act(() => setAppearanceDesign(design));
}

const onAndroid = Platform.OS === "android" ? test : test.skip;

beforeEach(() => {
  jest.useFakeTimers();
  withTabs(1);
  mockSystem.reduceTransparency = false;
  usePreferences.setState({ interfaceStyle: "glass", schemeChoice: "matchMac", colorChoice: null, glassClarity: 0.5 });
  withSync(null, false);
  useDesignFor("redesigned");
  overrides.length = 0;
});

afterEach(() => {
  act(() => jest.runOnlyPendingTimers());
  jest.useRealTimers();
  jest.restoreAllMocks();
  useDesignFor("original");
});

const settings = (design: Design) =>
  renderSurface(
    <DesignProvider design={design}>
      <SettingsView />
    </DesignProvider>,
  );

const pressable = (root: Root, label: string) => root.root.findAll((node) => node.props.accessibilityLabel === label && typeof node.props.onPress === "function")[0];

function press(root: Root, label: string) {
  const target = pressable(root, label);
  if (!target) throw new Error(`nothing labelled ${label}`);
  act(() => target.props.onPress());
}

const checked = (root: Root, label: string) => pressable(root, label)!.props.accessibilityState?.selected === true;

let seenDark: boolean | null = null;

function ThemeProbe() {
  seenDark = useTheme().dark;
  return null;
}

const surfaces = () =>
  renderSurface(
    <>
      <ThemeProbe />
      <ChromeSurface testID="probeSurface" shape="capsule" cornerRadius={22} />
    </>,
  );

const glassOf = (root: Root) => root.root.findAll((node) => node.type === lookModule.Glass)[0];

function frostUnder(glass: ReactTestInstance) {
  return glass.findAll((node) => node.type === lookModule.Frost)[0];
}

onAndroid("the hand-built redesigned Settings lists Appearance as one of iPhone's panes, with no value beside it as on iPhone and no colour row on the root", () => {
  openSettings();
  const root = settings("redesigned");
  const row = pressable(root, "Appearance")!;
  expect(row.props.accessibilityValue).toBeUndefined();
  expect(root.root.findAll((node) => node.props.testID === "swatchRing" && typeof node.type === "string").length).toBe(0);
  press(root, "Appearance");
  act(() => jest.runOnlyPendingTimers());
  expect(textOf(root)).toContain("Interface style");
  unmount(root);
});

onAndroid("on the hand-built Appearance Android keeps, the page has iPhone's choices: Color, Interface style (Glass, Classic) and Light or dark (Match My Mac, System, Light, Dark), with iPhone's footers, and Tab view lives in the Tabs pane", () => {
  openSettings({ page: "appearance" });
  const root = settings("redesigned");
  const text = textOf(root);
  if (Platform.OS === "android") expect(text).toContain("Appearance");
  for (const line of ["Color", "Interface style", "Light or dark", "Glass", "Classic", "System", "Light", "Dark"]) expect(text).toContain(line);
  expect(text).not.toContain("Reduce Transparency");
  expect(text).toContain("Match My Mac follows your Mac. System follows this device.");
  const choices = root.root.findAll((node) => node.props.accessibilityRole === "button" && node.props.accessibilityState?.selected !== undefined && typeof node.props.onPress === "function").map((node) => node.props.accessibilityLabel);
  expect(choices).toEqual(["Glass", "Classic", "Match My Mac", "System", "Light", "Dark"]);
  expect(text).not.toContain("How your open tabs are laid out.");
  expect(root.root.findAll((node) => node.props.testID === "swatchRing" && typeof node.type === "string").length).toBe(10);
  expect(root.root.findAll((node) => node.props.accessibilityRole === "switch" && node.props.accessibilityLabel === "Match My Mac").length).toBe(0);
  unmount(root);
  withSync(null);
  const synced = settings("redesigned");
  expect(synced.root.findAll((node) => node.props.accessibilityRole === "switch" && node.props.accessibilityLabel === "Match My Mac" && typeof node.props.onPress === "function").length).toBe(1);
  unmount(synced);
});

onAndroid("on the hand-built Appearance Android keeps, choosing on the page checks the row and keeps the choice in the settings store", () => {
  openSettings({ page: "appearance" });
  const root = settings("redesigned");
  const styleRows = () => root.root.findAll((node) => node.props.accessibilityRole === "button" && node.props.accessibilityState?.selected !== undefined && typeof node.props.onPress === "function").slice(0, 2);
  expect(styleRows().map((node) => node.props.accessibilityState.selected)).toEqual([true, false]);
  press(root, "Classic");
  expect(usePreferences.getState().interfaceStyle).toBe("classic");
  expect(styleRows().map((node) => node.props.accessibilityState.selected)).toEqual([false, true]);
  press(root, "Dark");
  expect(usePreferences.getState().schemeChoice).toBe("dark");
  expect(checked(root, "Dark")).toBe(true);
  unmount(root);
});

test("choosing Classic makes every chrome surface Classic: the system glass is asked for surface classic, and Glass brings it back", () => {
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  const root = surfaces();
  expect(glassOf(root)!.props.surface).toBe("glass");
  expect(frostUnder(glassOf(root)!)!.props.reduceTransparency).toBeUndefined();
  act(() => usePreferences.setState({ interfaceStyle: "classic" }));
  expect(glassOf(root)!.props.surface).toBe("classic");
  expect(frostUnder(glassOf(root)!)!.props.reduceTransparency).toBe(true);
  act(() => usePreferences.setState({ interfaceStyle: "glass" }));
  expect(glassOf(root)!.props.surface).toBe("glass");
  unmount(root);
});

test("without the system glass the surface draws its own Classic fill whatever the choice", () => {
  act(() => usePreferences.setState({ interfaceStyle: "classic" }));
  const root = surfaces();
  expect(glassOf(root)).toBeUndefined();
  const drawn = root.root.findAll((node) => node.props.testID === "probeSurface" && typeof node.type === "string")[0]!;
  expect(StyleSheet.flatten(drawn.props.style).backgroundColor).toBe(chromeInk.light.surface);
  unmount(root);
});

test("Reduce Transparency forces Classic even when Glass is chosen", () => {
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  act(() => usePreferences.setState({ interfaceStyle: "glass" }));
  mockSystem.reduceTransparency = true;
  const root = surfaces();
  expect(glassOf(root)!.props.surface).toBe("classic");
  unmount(root);
});

test("choosing Dark makes the theme dark and asks the window for dark; Light makes it light; System hands it back to the device", () => {
  const root = surfaces();
  expect(seenDark).toBe(false);
  act(() => usePreferences.setState({ schemeChoice: "dark" }));
  expect(seenDark).toBe(true);
  act(() => usePreferences.setState({ schemeChoice: "light" }));
  expect(seenDark).toBe(false);
  const system = jest.spyOn(require("react-native"), "useColorScheme").mockReturnValue("dark");
  act(() => usePreferences.setState({ schemeChoice: "system" }));
  expect(seenDark).toBe(true);
  system.mockRestore();
  expect(overrides).toEqual(["dark", "light", null]);
  unmount(root);
});

test("a synced Mac on Classic keeps the phone's Glass, while Match My Mac still takes the Mac's Dark and Light, and the device again when sync is off", () => {
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  const root = surfaces();
  withSync({ interfaceStyle: "classic", appearance: "dark" });
  expect(glassOf(root)!.props.surface).toBe("glass");
  expect(seenDark).toBe(true);
  expect(glassOf(root)!.props.dark).toBe(true);
  withSync({ interfaceStyle: "glass", appearance: "light" });
  expect(glassOf(root)!.props.surface).toBe("glass");
  expect(seenDark).toBe(false);
  withSync({ interfaceStyle: "classic", appearance: "auto" });
  expect(glassOf(root)!.props.surface).toBe("glass");
  expect(seenDark).toBe(false);
  withSync({ interfaceStyle: "classic", appearance: "dark" }, false);
  expect(glassOf(root)!.props.surface).toBe("glass");
  expect(seenDark).toBe(false);
  expect(overrides).toEqual(["dark", "light", null]);
  act(() => usePreferences.setState({ interfaceStyle: "classic", schemeChoice: "light" }));
  withSync({ interfaceStyle: "glass", appearance: "dark" });
  expect(glassOf(root)!.props.surface).toBe("classic");
  expect(seenDark).toBe(false);
  unmount(root);
});

test("in the original design neither choice applies and the window is never overridden", () => {
  useDesignFor("original");
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  act(() => usePreferences.setState({ interfaceStyle: "classic", schemeChoice: "dark" }));
  withSync({ interfaceStyle: "classic", appearance: "dark" });
  mockSystem.reduceTransparency = true;
  const root = surfaces();
  expect(glassOf(root)!.props.surface).toBe("glass");
  expect(seenDark).toBe(false);
  expect(overrides).toEqual([]);
  unmount(root);
});

onAndroid("Android's Appearance never offers Page Border or Corner Radius, even if a wide layout were reported", () => {
  act(() => useScreenLayout.setState({ layout: { name: "wide" } }));
  openSettings({ page: "appearance" });
  const root = settings("redesigned");
  const text = textOf(root);
  expect(text).not.toContain("Page Border");
  expect(text).not.toContain("Corner Radius");
  unmount(root);
  act(() => useScreenLayout.setState({ layout: PHONE_LAYOUT }));
});

const onIos = Platform.OS === "ios" ? test : test.skip;

const glassClarities = (root: Root) => root.root.findAll((node) => node.type === lookModule.Glass).map((node) => node.props.clarity);

test("one Glass Clarity reaches every native glass: the chrome's ChromeSurface, the deck's LookGlass and a glass LookFrost, from the standard 0.5, held to 0 to 1", () => {
  jest.spyOn(lookModule, "lookIsNative").mockImplementation(() => true);
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  const root = renderSurface(
    <>
      <ChromeSurface testID="probeSurface" shape="capsule" cornerRadius={22} />
      <LookGlass shape="rounded" source={SURFACES_FROST} variant="glass" cornerRadius={12} fill="transparent" />
      <LookFrost source={SURFACES_FROST} name="probeFrost" variant="glass" cornerRadius={12} fill="transparent" />
    </>,
  );
  expect(glassClarities(root)).toEqual([0.5, 0.5, 0.5]);
  act(() => setGlassClarity(0.2));
  expect(glassClarities(root)).toEqual([0.2, 0.2, 0.2]);
  act(() => setGlassClarity(7));
  expect(glassClarities(root)).toEqual([1, 1, 1]);
  act(() => setGlassClarity(Number.NaN));
  expect(glassClarities(root)).toEqual([0.5, 0.5, 0.5]);
  unmount(root);
});

test("a drag shows each Glass Clarity at once but saves and counts it once, when it lets go, and only if it moved", () => {
  const counted = jest.spyOn(telemetry, "countUsage").mockImplementation(() => undefined);
  act(() => setGlassClarity(0.3, false));
  act(() => setGlassClarity(0.35, false));
  expect(usePreferences.getState().glassClarity).toBe(0.35);
  expect(counted).not.toHaveBeenCalled();
  act(() => setGlassClarity(0.4, true));
  expect(usePreferences.getState().glassClarity).toBe(0.4);
  expect(counted).toHaveBeenCalledTimes(1);
  expect(counted).toHaveBeenCalledWith("glass_clarity_changed");
  act(() => setGlassClarity(0.6, false));
  act(() => setGlassClarity(0.4, false));
  act(() => settleGlassClarity());
  expect(counted).toHaveBeenCalledTimes(1);
  act(() => setGlassClarity(0.45));
  expect(counted).toHaveBeenCalledTimes(2);
  act(() => setGlassClarity(0.45));
  expect(counted).toHaveBeenCalledTimes(2);
  act(() => settleGlassClarity());
  expect(counted).toHaveBeenCalledTimes(2);
});

onAndroid("Android's Appearance has a Glass section under Interface style with a Frosted to Clear slider while the glass draws, and none for Classic, Material You or a phone without the glass", () => {
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  act(() => usePreferences.setState({ interfaceStyle: "glass" }));
  openSettings({ page: "appearance" });
  const root = settings("redesigned");
  const text = textOf(root);
  for (const line of [GLASS_CLARITY_WORDS.clarity, GLASS_CLARITY_WORDS.frosted, GLASS_CLARITY_WORDS.clear, GLASS_CLARITY_WORDS.standard]) expect(text).toContain(line);
  expect(text.indexOf(GLASS_CLARITY_WORDS.frosted)).toBeGreaterThan(text.indexOf("Interface style"));
  expect(text.indexOf(GLASS_CLARITY_WORDS.frosted)).toBeLessThan(text.indexOf("Light or dark"));
  const slider = root.root.findAll((node) => node.props.accessibilityRole === "adjustable" && node.props.accessibilityLabel === GLASS_CLARITY_WORDS.accessibility)[0]!;
  expect(slider.props.accessibilityValue).toEqual({ min: 0, max: 100, now: 50, text: GLASS_CLARITY_WORDS.standard });
  act(() => slider.props.onAccessibilityAction({ nativeEvent: { actionName: "increment" } }));
  expect(usePreferences.getState().glassClarity).toBe(0.6);
  expect(textOf(root)).toContain("60%");
  press(root, "Classic");
  expect(textOf(root)).not.toContain(GLASS_CLARITY_WORDS.frosted);
  unmount(root);
  act(() => usePreferences.setState({ interfaceStyle: "glass" }));
  const material = settings("material");
  expect(textOf(material)).not.toContain(GLASS_CLARITY_WORDS.frosted);
  unmount(material);
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => false);
  const flat = settings("redesigned");
  expect(textOf(flat)).not.toContain(GLASS_CLARITY_WORDS.frosted);
  unmount(flat);
});

const expoSliders = (root: Root) => root.root.findAll((node) => typeof node.type === "string" && typeof node.props.onValueChanged === "function" && node.props.max === 1);
const expoTexts = (root: Root) => root.root.findAll((node) => typeof node.type === "string" && typeof node.props.text === "string").map((node) => node.props.text as string);
const sectionsTitled = (root: Root) => root.root.findAll((node) => typeof node.type === "string" && typeof node.props.title === "string" && !("systemImage" in node.props)).map((node) => node.props.title as string);

test("a synced Mac on Classic still leaves the Glass section and its Clarity slider on the phone's Appearance", () => {
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  withSync({ interfaceStyle: "classic", appearance: "dark" });
  openSettings({ page: "appearance" });
  const root = Platform.OS === "ios" ? renderSurface(<SettingsView />) : settings("redesigned");
  if (Platform.OS === "ios") expect(sectionsTitled(root)).toContain(GLASS_CLARITY_WORDS.section);
  else expect(textOf(root)).toContain(GLASS_CLARITY_WORDS.frosted);
  unmount(root);
});

onIos("iPhone's Appearance has a Glass section right after Interface style with a 0 to 1 Glass Clarity slider labelled Frosted and Clear, shown only while the glass draws and disabled under Reduce Transparency", () => {
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => true);
  act(() => usePreferences.setState({ interfaceStyle: "glass" }));
  openSettings({ page: "appearance" });
  const root = renderSurface(<SettingsView />);
  const titles = sectionsTitled(root);
  expect(titles.indexOf(GLASS_CLARITY_WORDS.section)).toBe(titles.indexOf("Interface style") + 1);
  expect(expoTexts(root)).toEqual(expect.arrayContaining([GLASS_CLARITY_WORDS.standard, GLASS_CLARITY_WORDS.frosted, GLASS_CLARITY_WORDS.clear]));
  expect(root.root.findAll((node) => typeof node.type === "string" && node.props.label === GLASS_CLARITY_WORDS.clarity)).toHaveLength(1);
  const slider = expoSliders(root)[0]!;
  expect(slider.props).toMatchObject({ value: 0.5, min: 0, max: 1 });
  expect(JSON.stringify(slider.props.modifiers)).toContain(GLASS_CLARITY_WORDS.accessibility);
  act(() => slider.props.onEditingChanged({ nativeEvent: { isEditing: true } }));
  act(() => slider.props.onValueChanged({ nativeEvent: { value: 1, eventCount: 1 } }));
  expect(usePreferences.getState().glassClarity).toBe(1);
  expect(expoTexts(root)).toContain(GLASS_CLARITY_WORDS.clear);
  act(() => expoSliders(root)[0]!.props.onEditingChanged({ nativeEvent: { isEditing: false } }));
  expect(usePreferences.getState().glassClarity).toBe(1);
  act(() => usePreferences.setState({ interfaceStyle: "classic" }));
  expect(sectionsTitled(root)).not.toContain(GLASS_CLARITY_WORDS.section);
  expect(expoSliders(root)).toHaveLength(0);
  unmount(root);
  act(() => usePreferences.setState({ interfaceStyle: "glass" }));
  mockSystem.reduceTransparency = true;
  const reduced = renderSurface(<SettingsView />);
  expect(JSON.stringify(expoSliders(reduced)[0]!.props.modifiers)).toMatch(/disabled/);
  unmount(reduced);
  jest.spyOn(lookModule, "glassIsNative").mockImplementation(() => false);
  mockSystem.reduceTransparency = false;
  const flat = renderSurface(<SettingsView />);
  expect(sectionsTitled(flat)).not.toContain(GLASS_CLARITY_WORDS.section);
  unmount(flat);
});
