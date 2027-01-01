import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read, rust } from "../../../scripts/lib/gpui-source.mjs";

const windows = "third_party/gpui/gpui_windows/src";
const borrowPath = `${windows}/fast/app_borrow.rs`;
const dispatcherPath = `${windows}/dispatcher.rs`;
const eventsPath = `${windows}/events.rs`;
const platformPath = `${windows}/platform.rs`;
const teardownPath = `${windows}/fast/teardown.rs`;
const windowPath = `${windows}/window.rs`;

function checkTasksWaitForTheApp(source) {
  const running = rust(windows).filter((path) => /\bexecute_runnable\s*\(/.test(production(source(path))));
  assert.deepEqual(running, [dispatcherPath, borrowPath, platformPath], "a window's messages run foreground tasks only through fast::app_borrow, which knows whether the app is borrowed (#20379)");
  assert.match(functionBody(production(source(borrowPath)), "run_tasks_in_move_loop"), /^\{\s*if gpui::app_is_borrowed\(\) \{\s*return;\s*\}/, "the timer of a move loop leaves the tasks queued while the app is borrowed");
}

function checkClosedWindowsDropTheirFrame(source) {
  const clears = functionBody(production(source(teardownPath)), "clear_frame_callbacks");
  for (const kept of ["callbacks.request_frame", "restore_from_minimized"]) assert.ok(clears.includes(`state.${kept}.take();`), `a closed window lets go of ${kept}`);
  const window = production(source(windowPath));
  const closing = functionBody(window.slice(window.indexOf("impl Drop for WindowsWindow {")), "drop");
  const cleared = closing.indexOf("teardown::clear_frame_callbacks(&self.0.state);");
  assert.ok(cleared > 0 && cleared < closing.indexOf("teardown::hide_window("), "a closed window drops its frame callbacks before it is hidden");
  const draw = functionBody(production(source(eventsPath)), "draw_window");
  assert.match(draw, /if self\.state\.fast_teardown\.dropped\(\) \{\s*drop\(request_frame\);\s*\} else if /, "a window that closed in its own frame doesn't get the callback back");
}

const changed = (target, from, to) => (path) => {
  if (path !== target) return read(path);
  assert.ok(read(path).includes(from), `${target} still has ${from}`);
  return read(path).replace(from, to);
};

test("foreground tasks wait while a nested message loop runs inside an app update", () => {
  checkTasksWaitForTheApp(read);
  for (const source of [
    changed(eventsPath, "crate::fast::app_borrow::run_tasks_in_move_loop(&self.main_receiver);", "while let Ok(Some(runnable)) = self.main_receiver.clone().try_pop() { WindowsDispatcher::execute_runnable(runnable); }"),
    changed(borrowPath, "    if gpui::app_is_borrowed() {\n        return;\n    }\n    let mut runnables", "    let mut runnables"),
  ]) assert.throws(() => checkTasksWaitForTheApp(source), assert.AssertionError);
});

test("a closed Windows window draws no more frames", () => {
  checkClosedWindowsDropTheirFrame(read);
  for (const source of [
    changed(teardownPath, "    state.restore_from_minimized.take();\n", ""),
    changed(teardownPath, "    state.callbacks.request_frame.take();\n", ""),
    changed(windowPath, "        crate::fast::teardown::clear_frame_callbacks(&self.0.state);\n", ""),
    changed(eventsPath, "if self.state.fast_teardown.dropped() {\n            drop(request_frame);\n        } else if", "if"),
  ]) assert.throws(() => checkClosedWindowsDropTheirFrame(source), assert.AssertionError);
});
