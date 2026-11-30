import { act, create } from "react-test-renderer";
import { Favicon } from "../components/ui";

beforeEach(() => jest.useFakeTimers());
afterEach(() => {
  act(() => jest.runOnlyPendingTimers());
  jest.useRealTimers();
});

test("two favicons for the same site mounted in one commit both show the icon, the second taking the answer the first settled", () => {
  let root: ReturnType<typeof create> | null = null;
  act(() => {
    root = create(
      <>
        <Favicon iconUrl="https://twins.example/favicon.ico" pageUrl="https://twins.example/" size={32} />
        <Favicon iconUrl="https://twins.example/favicon.ico" pageUrl="https://twins.example/" size={16} />
      </>,
    );
  });
  act(() => jest.runOnlyPendingTimers());
  const icons = root!.root.findAll((node) => typeof node.type === "string" && typeof node.props.source?.uri === "string");
  expect(icons.map((node) => node.props.source.uri)).toEqual(["https://twins.example/favicon.ico", "https://twins.example/favicon.ico"]);
  act(() => root!.unmount());
});
