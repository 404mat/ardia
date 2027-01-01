import assert from "node:assert/strict";
import { test } from "node:test";
import { read, withoutComments } from "../../../scripts/lib/gpui-source.mjs";

const TRANSPORT = "mobile/shared/android/src/main/java/com/ardia/browser/HttpDownloadTransport.kt";
const KEYWORDS = new Set(["if", "when", "for", "while", "synchronized", "runCatching", "return"]);

function bracedBlock(code, pattern) {
  const match = pattern.exec(code);
  if (!match) return null;
  const open = code.indexOf("{", match.index + match[0].length - 1);
  if (open < 0) return null;
  const masked = code.replace(/"(?:\\[\s\S]|[^"\\])*"/g, (literal) => " ".repeat(literal.length));
  let depth = 0;
  for (let at = open; at < masked.length; at++) {
    if (masked[at] === "{") depth++;
    else if (masked[at] === "}" && --depth === 0) return code.slice(open, at + 1);
  }
  return null;
}

function guardsPostSendCancel(body) {
  if (!/\bNetworkAttempts::class\.java\b/.test(body)) return false;
  return /\bif\s*\([\s\S]*?\bcount\s*\??\.\s*get\s*\(\s*\)[\s\S]*?>\s*0\b[\s\S]*?\)\s*(?:\{\s*call\.cancel\s*\(\s*\)\s*\}|call\.cancel\s*\(\s*\))/.test(body);
}

function methodCancelsAfterSend(code, listener, name) {
  const body = bracedBlock(listener, new RegExp(`\\boverride\\s+fun\\s+${name}\\s*\\([^)]*\\)\\s*\\{`));
  if (!body) return false;
  if (guardsPostSendCancel(body)) return true;
  for (const [, helper] of body.matchAll(/\b(\w+)\s*\(\s*\w+\s*\)/g)) {
    if (KEYWORDS.has(helper)) continue;
    const helperBody = bracedBlock(code, new RegExp(`\\bfun\\s+${helper}\\s*\\([^)]*\\)[^{]*\\{`));
    if (helperBody && guardsPostSendCancel(helperBody)) return true;
  }
  return false;
}

function violations(raw) {
  const code = withoutComments(raw, TRANSPORT);
  const found = [];

  const client = bracedBlock(code, /\bfun\s+newClient\s*\([^)]*\)[^{]*\{/);
  if (!client) {
    found.push("newClient() is missing");
  } else {
    if (/\.retryOnConnectionFailure\(\s*false\s*\)/.test(client) || !/\.retryOnConnectionFailure\(\s*true\s*\)/.test(client)) {
      found.push("newClient() must set retryOnConnectionFailure(true)");
    }
    if (!/\.addNetworkInterceptor\(\s*OneNetworkAttempt\s*\)/.test(client)) {
      found.push("newClient() must install OneNetworkAttempt with addNetworkInterceptor");
    }
    const listenerMatch = /\.eventListener\(\s*(\w+)\s*\)/.exec(client);
    if (!listenerMatch) {
      found.push("newClient() must install an EventListener");
    } else {
      const listener = bracedBlock(code, new RegExp(`\\bval\\s+${listenerMatch[1]}\\b[^={]*=\\s*object\\s*:\\s*EventListener\\s*\\(\\s*\\)\\s*\\{`));
      if (!listener) {
        found.push(`EventListener ${listenerMatch[1]} is missing`);
      } else {
        if (!methodCancelsAfterSend(code, listener, "requestFailed")) {
          found.push("EventListener.requestFailed must cancel the call once NetworkAttempts.count > 0");
        }
        if (!methodCancelsAfterSend(code, listener, "responseFailed")) {
          found.push("EventListener.responseFailed must cancel the call once NetworkAttempts.count > 0");
        }
      }
    }
  }

  const interceptor = bracedBlock(code, /\bobject\s+OneNetworkAttempt\s*:\s*Interceptor\s*\{/);
  if (!interceptor) {
    found.push("OneNetworkAttempt interceptor is missing");
  } else {
    if (!/\bNetworkAttempts::class\.java\b/.test(interceptor) || !/\.count\.incrementAndGet\(\s*\)\s*>\s*1\b[\s\S]*?\bthrow\s+IOException\s*\(/.test(interceptor)) {
      found.push("OneNetworkAttempt must reject attempts.count.incrementAndGet() > 1 with IOException");
    }
    if (/\.removeHeader\(\s*"Retry-After"\s*\)/.test(interceptor)) {
      found.push("OneNetworkAttempt must not remove Retry-After instead of suppressing 408/503 retries");
    }
    if (/chain\.proceed\([^)]*\)\s*\.newBuilder\(\)\s*\.header\(\s*"Retry-After"/.test(interceptor)) {
      found.push("OneNetworkAttempt must not unconditionally add Retry-After to every response");
    }
    const constants = new Map(
      [...interceptor.matchAll(/\bconst\s+val\s+(\w+)\s*=\s*"([^"]*)"/g)].map(([, name, value]) => [name, value]),
    );
    const headerArgs = [...interceptor.matchAll(/\.header\(\s*"Retry-After"\s*,\s*("[^"]*"|\w+)\s*\)/g)].map(([, arg]) => arg);
    const resolve = (arg) => (arg.startsWith('"') ? arg.slice(1, -1) : constants.get(arg) ?? "");
    if (!headerArgs.length || !headerArgs.every((arg) => /^[1-9]\d*$/.test(resolve(arg)))) {
      found.push("OneNetworkAttempt must set Retry-After to a positive integer string");
    }
    const negatedBoth =
      /\bif\s*\(\s*(?:response\.code\s*!=\s*408\s*&&\s*response\.code\s*!=\s*503|response\.code\s*!=\s*503\s*&&\s*response\.code\s*!=\s*408)\s*\)\s*(?:\{\s*return\s+response\s*\}|return\s+response)\b/.test(interceptor) &&
      /\breturn\s+response\.newBuilder\(\)\.header\(\s*"Retry-After"\s*,/.test(interceptor);
    const positiveBoth =
      /\bif\s*\(\s*(?:response\.code\s*==\s*408\s*\|\|\s*response\.code\s*==\s*503|response\.code\s*==\s*503\s*\|\|\s*response\.code\s*==\s*408)\s*\)\s*(?:\{\s*return\s+response\.newBuilder\(\)\.header\(\s*"Retry-After"\s*,[^}]*\}\s*return\s+response\b|return\s+response\.newBuilder\(\)\.header\(\s*"Retry-After"\s*,[^\n]*\n\s*return\s+response\b)/.test(interceptor);
    if (!negatedBoth && !positiveBoth) {
      found.push("OneNetworkAttempt must set Retry-After only for 408 and 503 responses and return other responses untouched");
    }
  }

  return found;
}

test("HttpDownloadTransport allows address fallback while sending each download once (#20435)", () => {
  assert.deepEqual(violations(read(TRANSPORT)), []);
});

test("the Android download transport fallback invariant catches every regression and accepts equivalent forms", () => {
  const source = read(TRANSPORT);
  const mutate = (label, from, to) => {
    const mutated = source.replace(from, to);
    assert.notEqual(mutated, source, `mutation did not apply: ${label}`);
    assert.ok(violations(mutated).length > 0, `expected violation for mutation: ${label}`);
  };

  mutate("retryOnConnectionFailure(false)", ".retryOnConnectionFailure(true)", ".retryOnConnectionFailure(false)");
  mutate("application interceptor instead of network interceptor", ".addNetworkInterceptor(OneNetworkAttempt)", ".addInterceptor(OneNetworkAttempt)");
  mutate("missing OneNetworkAttempt", ".addNetworkInterceptor(OneNetworkAttempt)\n", "");
  mutate(
    "missing single-send guard",
    'if (attempts.count.incrementAndGet() > 1) throw IOException("A download request is sent once")',
    "attempts.count.incrementAndGet()",
  );
  mutate(
    "reverted to removeHeader(Retry-After)",
    'if (response.code != 408 && response.code != 503) return response\n            return response.newBuilder().header("Retry-After", NOT_RIGHT_AWAY).build()',
    'if (response.header("Retry-After") == null) return response\n            return response.newBuilder().removeHeader("Retry-After").build()',
  );
  mutate(
    "unconditional Retry-After on every response",
    'val response = chain.proceed(chain.request())\n            if (response.code != 408 && response.code != 503) return response\n            return response.newBuilder().header("Retry-After", NOT_RIGHT_AWAY).build()',
    'return chain.proceed(chain.request()).newBuilder().header("Retry-After", NOT_RIGHT_AWAY).build()',
  );
  mutate("drops 408 suppression", "response.code != 408 && response.code != 503", "response.code != 503");
  mutate("drops 503 suppression", "response.code != 408 && response.code != 503", "response.code != 408");
  mutate("Retry-After set to zero", 'private const val NOT_RIGHT_AWAY = "1"', 'private const val NOT_RIGHT_AWAY = "0"');
  mutate(
    "missing requestFailed override",
    "        override fun requestFailed(call: Call, ioe: IOException) {\n            stopRetriesAfterSend(call)\n        }\n\n",
    "",
  );
  mutate(
    "missing responseFailed override",
    "        override fun responseFailed(call: Call, ioe: IOException) {\n            stopRetriesAfterSend(call)\n        }\n",
    "",
  );
  mutate(
    "missing call.cancel() in stopRetriesAfterSend",
    "            call.cancel()",
    "            Unit",
  );
  mutate(
    "unconditional call.cancel() breaking pre-send fallback",
    "        if ((call.request().tag(NetworkAttempts::class.java)?.count?.get() ?: 0) > 0) {\n            call.cancel()\n        }",
    "        call.cancel()",
  );

  const equivalent = source
    .replace(
      '        override fun requestFailed(call: Call, ioe: IOException) {\n            stopRetriesAfterSend(call)\n        }\n\n        override fun responseFailed(call: Call, ioe: IOException) {\n            stopRetriesAfterSend(call)\n        }',
      '        override fun requestFailed(call: Call, ioe: IOException) {\n            if ((call.request().tag(NetworkAttempts::class.java)?.count?.get() ?: 0) > 0) call.cancel()\n        }\n\n        override fun responseFailed(call: Call, ioe: IOException) {\n            if ((call.request().tag(NetworkAttempts::class.java)?.count?.get() ?: 0) > 0) call.cancel()\n        }',
    )
    .replace(
      '        private const val NOT_RIGHT_AWAY = "1"\n\n        override fun intercept(chain: Interceptor.Chain): Response {\n            val attempts = chain.request().tag(NetworkAttempts::class.java) ?: throw IOException("A download request carries its attempt count")\n            if (attempts.count.incrementAndGet() > 1) throw IOException("A download request is sent once")\n            val response = chain.proceed(chain.request())\n            if (response.code != 408 && response.code != 503) return response\n            return response.newBuilder().header("Retry-After", NOT_RIGHT_AWAY).build()\n        }',
      '        override fun intercept(chain: Interceptor.Chain): Response {\n            val attempts = chain.request().tag(NetworkAttempts::class.java) ?: throw IOException("A download request carries its attempt count")\n            if (attempts.count.incrementAndGet() > 1) throw IOException("A download request is sent once")\n            val response = chain.proceed(chain.request())\n            if (response.code == 408 || response.code == 503) return response.newBuilder().header("Retry-After", "1").build()\n            return response\n        }',
    );
  assert.notEqual(equivalent, source);
  assert.deepEqual(violations(equivalent), []);
});
