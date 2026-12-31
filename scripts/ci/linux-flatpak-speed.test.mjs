import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { STUCK } from "../lib/stuck.mjs";

const encoder = fileURLToPath(new URL("../build/linux/flatpak-xz.c", import.meta.url));
const compile = (...args) => spawnSync("cc", args, { encoding: "utf8", timeout: STUCK });

test("the encoder asks OSTree for parts that fill 16 threads and stay below the 309 MB app binary", () => {
  const source = readFileSync(encoder, "utf8");
  const [, megabytes] = source.match(/"max-chunk-size", g_variant_new_uint32\((\d+)\)/) ?? [];
  const [, block] = source.match(/block_size = (\d+) << 20/);
  assert.ok(Number(megabytes) >= 16 * Number(block), `a part of ${megabytes} MB leaves threads idle at ${block} MiB a block`);
  assert.ok(Number(megabytes) <= 309, `a part of ${megabytes} MB is larger than the app binary and raises the memory an install needs`);
});

test("the preloaded encoder adds the part size, passes everything else through and compresses on up to 16 threads", { skip: process.platform !== "linux" && "needs Linux" }, (t) => {
  const dir = mkdtempSync(join(tmpdir(), "flatpak-xz-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const write = (name, text) => writeFileSync(join(dir, name), text);
  write("lzma.h", `#include <stdint.h>
typedef int lzma_ret;
typedef int lzma_check;
typedef struct { int id; } lzma_stream;
typedef struct { uint32_t threads; uint64_t block_size; uint32_t preset; lzma_check check; } lzma_mt;
uint32_t lzma_cputhreads(void);
lzma_ret lzma_stream_encoder_mt(lzma_stream *stream, const lzma_mt *options);
lzma_ret lzma_easy_encoder(lzma_stream *stream, uint32_t preset, lzma_check check);
`);
  write("lzma.c", `#include <lzma.h>
#include <stdio.h>
#include <stdlib.h>
uint32_t lzma_cputhreads(void) { return atoi(getenv("CPUS")); }
lzma_ret lzma_easy_encoder(lzma_stream *stream, uint32_t preset, lzma_check check) { puts("stock encoder"); return 1; }
lzma_ret lzma_stream_encoder_mt(lzma_stream *stream, const lzma_mt *options) {
  printf("stream %d threads %u block %u preset %u check %d\\n", stream->id, options->threads, (unsigned)options->block_size, options->preset, options->check);
  return 0;
}
`);
  write("variant.h", `#include <stdint.h>
typedef struct { const char *kept, *key; uint32_t number; } variant;
`);
  write("ostree.c", `#include <lzma.h>
#include <stdio.h>
#include <stdlib.h>
#include "variant.h"
static variant *copy(const variant *from) { variant *made = calloc(1, sizeof *made); if (from) *made = *from; return made; }
void *g_variant_dict_new(void *from) { return copy(from); }
void *g_variant_new_uint32(uint32_t value) { variant *made = copy(0); made->number = value; return made; }
void g_variant_dict_insert_value(void *dict, const char *key, void *value) { ((variant *)dict)->key = key; ((variant *)dict)->number = ((variant *)value)->number; }
void *g_variant_dict_end(void *dict) { return copy(dict); }
int ostree_repo_static_delta_generate(void *repo, int optimize, const char *from, const char *to, void *metadata, void *params, void *cancellable, void **error) {
  const variant *given = params;
  lzma_stream stream = { 5 };
  printf("%s %d %s %s %s %s %s %s %s=%u\\n", (char *)repo, optimize, from, to, (char *)metadata, given->kept ? given->kept : "dropped", (char *)cancellable, (char *)*error, given->key ? given->key : "none", given->number);
  return lzma_easy_encoder(&stream, 8, 4) ? 1 : 7;
}
`);
  write("main.c", `#include "variant.h"
int ostree_repo_static_delta_generate(void *, int, const char *, const char *, void *, void *, void *, void **);
int main(void) {
  void *error = "error";
  variant params = { "params", 0, 0 };
  return ostree_repo_static_delta_generate("repo", 1, "from", "commit", "metadata", &params, "cancellable", &error);
}
`);
  const here = [`-I${dir}`, `-L${dir}`, `-Wl,-rpath,${dir}`];
  for (const args of [
    ["-shared", "-fPIC", ...here, join(dir, "lzma.c"), "-o", join(dir, "liblzma.so")],
    ["-shared", "-fPIC", ...here, encoder, "-llzma", "-o", join(dir, "encoder.so")],
    ["-shared", "-fPIC", ...here, join(dir, "ostree.c"), "-llzma", "-o", join(dir, "libostree.so")],
    [...here, join(dir, "main.c"), "-lostree", "-o", join(dir, "main")],
  ]) {
    const { status, stderr } = compile(...args);
    assert.equal(status, 0, stderr);
  }
  for (const [cpus, threads] of [[0, 1], [8, 8], [16, 16], [64, 16]]) {
    const run = spawnSync(join(dir, "main"), [], { encoding: "utf8", timeout: STUCK, env: { ...process.env, CPUS: String(cpus), LD_PRELOAD: join(dir, "encoder.so") } });
    assert.equal(run.status, 7, run.stdout + run.stderr);
    assert.equal(run.stdout, `repo 1 from commit metadata params cancellable error max-chunk-size=300\nstream 5 threads ${threads} block ${16 << 20} preset 8 check 4\n`);
  }
});
