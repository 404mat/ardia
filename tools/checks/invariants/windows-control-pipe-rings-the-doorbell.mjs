import assert from "node:assert/strict";
import { test } from "node:test";
import { app, functionBody, production, read, rust } from "../../../scripts/lib/gpui-source.mjs";

const sources = () => rust(app).map((path) => [path, production(read(path))]);

test("every program on the Windows control pipe goes through the doorbell's admission (#8065)", () => {
  const pipe = production(read(`${app}/ipc_pipe.rs`));
  const serve = functionBody(pipe, "serve");
  const admitted = serve.indexOf(".admit_control_peer(connection, &pipe, &shared.stop)");
  assert.ok(admitted >= 0 && admitted < serve.indexOf("serve_connection("), "nothing is served before it is admitted");
  assert.match(serve, /if let Err\(refused\) = admitted \{[\s\S]*?return settled\(\);\s*\}/);
  const loop = functionBody(pipe, "serve_connection");
  assert.match(loop, /pipe\.lease\([\s\S]*control_time_left\(connection\)/, "reads and writes both ask how long the approval has left");
  assert.match(loop, /control_may_run\(connection\)[\s\S]*match read_line\(&mut reader, &mut line\) \{\s*Ok\(true\) if !may_run\(\) => return,/, "a line sent after an approval ended is never run");
});

test("only the doorbell's admission lets a control connection in, on every system (#8065)", () => {
  const callers = sources().filter(([, text]) => /\.register_live\(/.test(text)).map(([path]) => path);
  assert.deepEqual(callers, [`${app}/control_doorbell/admission.rs`]);
  for (const [path, text] of sources()) assert.doesNotMatch(text, /admit_same_user_peer/, path);
});

test("Windows identifies a pipe client by the file it runs, never by the stub (#8065)", () => {
  assert.match(read(`${app}/platform/windows.rs`), /#\[path = "\.\.\/control_peer\/windows\.rs"\]\s*pub\(crate\) mod control_peer;/);
  const peer = production(read(`${app}/control_peer/windows.rs`));
  assert.match(functionBody(peer, "peer_token"), /GetNamedPipeClientProcessId\(/);
  assert.match(functionBody(production(read(`${app}/control_doorbell/admission/windows.rs`)), "own_launch"), /launch_only: true/, "a file put at Ardia's own path can only open links");
  assert.match(read(`${app}/platform/windows.rs`), /#\[path = "\.\.\/ipc\/platform\/linux\.rs"\]\s*pub\(crate\) mod ipc_launch;/);
  const pinned = functionBody(peer, "pinned_image");
  assert.match(pinned, /is_really_at\(&file, &path\)/, "a swapped folder can't lend its file");
  assert.match(pinned, /!on_a_local_drive\(&path\)\s*\{\s*return None;[\s\S]*\.open\(&path\)/, "a stalled share never holds up the quit");
  assert.match(pinned, /\.share_mode\(FILE_SHARE_READ\)/, "nobody can replace the file while it is hashed");
  assert.equal(pinned.match(/process_image\(pid\)/g)?.length, 2, "the process still names that file once it is open");
  assert.match(functionBody(peer, "resolve"), /pinned_image\(pid\)[\s\S]*fingerprint\([\s\S]*if !alive\(token\) \{\s*return ControlPeer::unknown/);
  assert.match(functionBody(production(read(`${app}/control_doorbell/transport/peers/windows.rs`)), "identify"), /peer_token\(pipe\)\?[\s\S]*resolve\(&token/);
});

test("Windows runner scan skips untrusted mount points without swallowing unexpected errors (#20481)", () => {
  const peer = production(read(`${app}/control_peer/windows.rs`));
  const shared = production(read(`${app}/control_peer/mod.rs`));
  assert.match(
    functionBody(peer, "copies_a_runner"),
    /copies_a_runner_reading\(folders,\s*size,\s*hash,\s*left,\s*\|folder\|\s*(?:\{\s*)?std::fs::read_dir\(folder\)(?:\s*\})?\)/,
  );
  const scan = functionBody(peer, "copies_a_runner_reading");
  assert.match(scan, /Err\(problem\)\s+if\s+windows_folder_not_searchable\(&problem\)\s*=>\s*continue,/);
  assert.match(scan, /let path = entry\?\.path\(\);/);
  assert.match(scan, /File::open\(&path\)\?/);
  assert.doesNotMatch(peer, /ErrorKind::PermissionDenied/);
  assert.match(shared, /pub const WINDOWS_ERROR_UNTRUSTED_MOUNT_POINT: i32 = 448;/);
  const predicate = functionBody(shared, "windows_folder_not_searchable");
  assert.match(predicate, /problem\.raw_os_error\(\)/);
  assert.match(predicate, /WINDOWS_ERROR_UNTRUSTED_MOUNT_POINT/);
  assert.doesNotMatch(predicate, /\b123\b/);
});

test("Windows runner scan splits PATH on UTF-16 units without raw std::env::split_paths (#20517)", () => {
  const peer = production(read(`${app}/control_peer/windows.rs`));
  const shared = production(read(`${app}/control_peer/mod.rs`));
  assert.doesNotMatch(peer, /\bstd::env::split_paths\b|\bsplit_paths\s*\(/);
  const adapter = functionBody(peer, "search_path_folders");
  assert.match(adapter, /\.encode_wide\(\)/);
  assert.match(adapter, /split_windows_search_path_units\(/);
  assert.match(adapter, /OsString::from_wide\(/);
  assert.doesNotMatch(adapter, /\.to_str\(\)/);
  const fp = functionBody(peer, "fingerprint");
  assert.match(fp, /search_path_folders\(&searched\)[\s\S]*\.filter\(\|path\| on_a_local_drive\(path\)\)/);
  const splitter = functionBody(shared, "split_windows_search_path_units");
  assert.ok(splitter, "shared UTF-16 Windows PATH splitter exists in control_peer/mod.rs");
  assert.match(shared, /pub fn split_windows_search_path_units\(units: &\[u16\]\) -> Vec<Vec<u16>>/);
});
