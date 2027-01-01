import assert from "node:assert/strict";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import { readTarGz, TarError } from "../src/tar.ts";

function makeTarGz(name: string, content: string): Buffer {
  const data = Buffer.from(content, "utf8");
  const header = Buffer.alloc(512);
  header.write(name, 0, Math.min(100, Buffer.byteLength(name, "utf8")), "utf8");
  header.write("0000644\0", 100, 8, "ascii");
  header.write("0000000\0", 108, 8, "ascii");
  header.write("0000000\0", 116, 8, "ascii");
  header.write(`${data.length.toString(8).padStart(11, "0")}\0`, 124, 12, "ascii");
  header.write("00000000000\0", 136, 12, "ascii");
  header.fill(0x20, 148, 156);
  header.write("0", 156, 1, "ascii");
  header.write("ustar\0", 257, 6, "ascii");
  header.write("00", 263, 2, "ascii");
  let sum = 0;
  for (let i = 0; i < 512; i += 1) sum += header[i] as number;
  header.write(`${sum.toString(8).padStart(6, "0")}\0 `, 148, 8, "ascii");
  const padded = Buffer.alloc(Math.ceil(data.length / 512) * 512);
  data.copy(padded);
  return gzipSync(Buffer.concat([header, padded, Buffer.alloc(1024)]));
}

test("readTarGz reads a valid small archive", () => {
  const members = readTarGz(makeTarGz("hello.txt", "hello\n"));
  assert.equal(members.length, 1);
  assert.equal(members[0]?.name, "hello.txt");
  assert.equal(members[0]?.data.toString("utf8"), "hello\n");
});

test("readTarGz refuses archives exceeding maxOutputLength", () => {
  const bomb = gzipSync(Buffer.alloc(4096));
  assert.throws(
    () => readTarGz(bomb, 1024),
    (error: unknown) => error instanceof TarError && error.message === "archive too large",
  );
  const archive = makeTarGz("hello.txt", "hello\n");
  assert.equal(readTarGz(archive, 2048).length, 1);
  assert.throws(
    () => readTarGz(archive, 2047),
    (error: unknown) => error instanceof TarError && error.message === "archive too large",
  );
});

test("readTarGz reports invalid gzip input as not a gzip file", () => {
  assert.throws(
    () => readTarGz(Buffer.from("not gzip")),
    (error: unknown) => error instanceof TarError && error.message === "not a gzip file",
  );
});
