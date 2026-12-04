import assert from "node:assert/strict";
import test from "node:test";
import { plateBox } from "./glass-plate-check.mjs";

test("a plate box inside the screenshot is read as given, edges included", () => {
  assert.deepEqual(plateBox("99,0,100,1", 100, 50), [99, 0, 100, 1]);
  assert.deepEqual(plateBox("0,0,100,50", 100, 50), [0, 0, 100, 50]);
});

test("a plate box past the screenshot's edges is refused, not wrapped onto the next row", () => {
  for (const box of ["100,0,101,1", "-1,0,4,4", "0,49,4,51", "0,0,4,51", "0,-1,4,4"]) {
    assert.throws(() => plateBox(box, 100, 50), /outside the 100x50 screenshot/, box);
  }
});

test("a plate box must be four whole pixel coordinates with some area", () => {
  for (const box of ["0,0,4", "0,0,4,4,5", "0.5,0,4,4", "a,0,4,4", "4,0,4,4", "0,4,4,4", "5,0,4,4", ""]) {
    assert.throws(() => plateBox(box, 100, 50), Error, box);
  }
});
