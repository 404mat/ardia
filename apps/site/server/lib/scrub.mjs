const URL_PATTERN = /\b[a-z][a-z0-9+.-]{1,20}:\/\/[^\s<>"'`]+/gi;
const EMAIL_PATTERN = /(?<![A-Za-z0-9._%+-])[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9-]{1,63}(?:\.[A-Za-z0-9-]{1,63}){0,8}\.[A-Za-z]{2,24}\b/g;
const HOME_PATTERN = /(\/(?:Users|home)\/)(?!\[user\])[^/\s"'`<>]+/g;
const WIN_PREFIX = /(?<![A-Za-z0-9_.+-])[a-z]:(?:\\+|\/(?!\/))users(?:\\+|\/)|(?<![A-Za-z0-9_.:\\])\\\\(?:[?.]\\unc\\)?(?!\.+\\)[^\\/:*?"<>|\s]+\\(?:[a-z]\$\\)?users\\(?!\\)|(?<![A-Za-z0-9_.:\\])\\\\\\\\(?:[?.]\\\\unc\\\\)?(?!\.+\\\\)[^\\/:*?"<>|\s]+\\\\(?:[a-z]\$\\\\)?users\\\\/gi;
const WIN_LEAD_PREFIX = /(?:file:\/\/[^/\s"'`<>]*\/+|(?:\\\\\\\\|\\\\|\/\/)[?.](?:\\\\|\\|\/))$/i;
const WIN_SKIP_USER = /^\[user\](?:\.(?=\s|$)|[\\/"'`<>|*\s,;:!?)\]}]|$)/i;
const WIN_SKIP_DOT = /^\.+(?:[\\/]|$)/;
const WIN_ASSIGN_BEFORE = /^[ \t]*[A-Za-z0-9_.-]+[ \t]*=[ \t]*$/;
const WIN_LINE_START = /^[ \t]*$/;
const WIN_BARE_TOKEN = /[^\s\\/:*?"<>|"'`]+(?:'[^\s\\/:*?"<>|"'`]+)*/y;
const WIN_BARE_TRIM = /[.,;:!?)\]}]+$/;
const WIN_NAME_WORD = /^\p{Lu}[\p{L}\p{N}'._-]*$/u;
const WIN_INITIAL = /^\p{Lu}\.$/u;
const WIN_PARTICLES = new Set(["de", "del", "della", "da", "do", "dos", "das", "la", "las", "los", "le", "du", "di", "van", "von", "der", "den", "ten", "ter", "al", "bin", "ibn"]);
const WIN_CLOSERS = { '"': '"', "'": "'", "`": "`", "(": ")", "[": "]", "<": ">" };

const SECRET_PATTERNS = [
  /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|$)/g,
  /\bgh[pousr]_[A-Za-z0-9]{36,255}\b/g,
  /\bgithub_pat_[A-Za-z0-9_]{22,255}\b/g,
  /\bsk-(?:ant-|proj-|svcacct-)?[A-Za-z0-9_-]{20,}/g,
  /\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/g,
  /\bAIza[0-9A-Za-z_-]{35}\b/g,
  /\bxox[abeprs]-[A-Za-z0-9-]{10,}\b/g,
  /\b[rsp]k_(?:live|test)_[A-Za-z0-9]{16,}\b/g,
  /\bnpm_[A-Za-z0-9]{36}\b/g,
  /\bglpat-[A-Za-z0-9_-]{20,}\b/g,
  /\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g,
  /\bFB-[2-9A-HJ-NP-Z]{4,5}\.[0-9]{1,12}\.[A-Za-z0-9_-]{43}/g,
];
const AUTH_HEADER_PATTERN = /\b(Bearer|Basic|Token)([ \t]+)(?=[A-Za-z0-9._~+/=-]*[0-9._~+/=-]|[A-Za-z]{20})[A-Za-z0-9._~+/=-]+/gi;
const BT = "`";
const QUOTED = String.raw`"(?:[^"\\\r\n]|\\.)*"|'(?:[^'\\\r\n]|\\.)*'|${BT}[^${BT}\r\n]*${BT}`;
const DIGEST_PATTERN = new RegExp(String.raw`\bdigest(\s+)(?:[a-z][a-z0-9-]*\s*=\s*(?:${QUOTED}|[^,\s]+)(?:\s*,\s*)?)+`, "gi");
const HEADER_PATTERN = new RegExp(String.raw`(?<![A-Za-z0-9-])((?:proxy-)?authorization|(?:set-)?cookie|x-[a-z0-9-]*(?:token|key|secret|auth|session|password)[a-z0-9-]*|api-key|private-token)(["'${BT}]?[ \t]*:[ \t]*)(?![ \t]*(?:Digest\s+)?\[secret\])((?:[^\r\n'"${BT}\\]|\\.|"(?:[^"\\\r\n]|\\.)*")+)`, "gi");
const SECRET_KEY = "[A-Za-z0-9_.-]*(?:password|passwd|pwd|passphrase|secret|token|api[_-]?key|apikey|access[_-]?key|private[_-]?key|credentials?|session[_-]?(?:id|key|token|secret)|sessionid|auth[_-]?(?:token|key|code)|cookie|signature|otp)[A-Za-z0-9_-]*";
const KEY_VALUE_PATTERN = new RegExp(String.raw`(?<![A-Za-z0-9_.-])(["'${BT}]?${SECRET_KEY}["'${BT}]?\]?)([ \t]*(?:=>|:=|=|:)[ \t]*)(?!\[secret\])(${QUOTED}|[^\s,;&'"${BT}<>(){}\[\]]+)`, "gi");
const SECRET_FLAG_PATTERN = new RegExp(String.raw`(?<![A-Za-z0-9_-])(--?${SECRET_KEY})([ \t]+|=)(?!\[secret\])(${QUOTED}|[^\s'"${BT}]+)`, "gi");
const COOKIE_PAIR_PATTERN = new RegExp(String.raw`(?<![A-Za-z0-9_.-])(session|sess|sid|connect\.sid|phpsessid|jsessionid|asp\.net_sessionid|csrftoken|xsrf-token|_[a-z0-9_]*session[a-z0-9_]*)(=)(?!\[secret\])(${QUOTED}|[^\s;,&'"${BT}]+)`, "gi");
const USER_FLAG_PATTERN = new RegExp(String.raw`(?<!\S)(-u|--user|--proxy-user)([ \t]+|=)(${QUOTED}|[^\s'"${BT}]+)`, "g");

function trimUrl(url) {
  let trail = "";
  while (/[.,;:!?)\]}]$/.test(url)) {
    trail = url.slice(-1) + trail;
    url = url.slice(0, -1);
  }
  const cut = url.search(/[?#]/);
  const bare = cut === -1 ? url : url.slice(0, cut);
  return bare.replace(/^([a-z][a-z0-9+.-]*:\/\/)[^/@\s]*@/i, "$1") + trail;
}

const CREDENTIAL_START = new RegExp(
  String.raw`(?:(?<![A-Za-z0-9_.-])(?:${SECRET_KEY}|(?:proxy-)?authorization|(?:set-)?cookie|x-[a-z0-9-]*(?:token|key|secret|auth|session|password)[a-z0-9-]*|api-key|private-token)(?:\\?["'${BT}])?\]?[ \t]*(?:=>|:=|=|:)|(?<!\S)--?${SECRET_KEY}(?:[ \t]+|=)|(?<!\S)(?:-u|--user|--proxy-user)(?:[ \t]+|=)|(?<!\S)-u(?=[^\s:]*:))[ \t]*`,
  "i",
);
const TRIPLE_QUOTES = ['"""', "'''"];

function openQuote(text, open = null) {
  for (let i = 0; i < text.length; i++) {
    if (open && open.length === 3) {
      if (text.startsWith(open, i)) {
        open = null;
        i += 2;
      }
      continue;
    }
    const c = text[i];
    const triple = open ? null : TRIPLE_QUOTES.find((q) => text.startsWith(q, i));
    const apostrophe = c === "'" && /\p{L}/u.test(text[i - 1] ?? "") && /\p{L}/u.test(text[i + 1] ?? "");
    if (c === "\\") i++;
    else if (apostrophe) continue;
    else if (open) open = c === open ? null : open;
    else if (triple) {
      open = triple;
      i += 2;
    } else if (c === '"' || c === "'" || c === BT) open = c;
  }
  return open;
}

function redactCredentialLines(text) {
  let quote = null;
  let continued = false;
  let folding = false;
  let listValue = false;
  const kept = [];
  for (const line of text.split("\n")) {
    if (quote) {
      quote = openQuote(line, quote);
      continue;
    }
    if (continued) {
      quote = openQuote(line);
      continued = /\\[ \t]*$/.test(line);
      continue;
    }
    if (folding && listValue && /^[ \t]*(?:#.*)?$/.test(line)) {
      if (!line.trim()) kept.push(line);
      continue;
    }
    if (folding && (/^[ \t]/.test(line) || (listValue && /^-(?:[ \t]|$)/.test(line)))) continue;
    folding = false;
    const match = CREDENTIAL_START.exec(line);
    if (!match) {
      kept.push(line);
      continue;
    }
    const cut = match.index + match[0].length;
    quote = openQuote(line);
    continued = /\\[ \t]*$/.test(line);
    folding = true;
    listValue = /^[ \t]*(?:#.*)?$/.test(line.slice(cut));
    kept.push(`${line.slice(0, cut)}[secret]`);
  }
  return kept.join("\n");
}

function isApostrophe(text, index) {
  return text[index] === "'" && /[\p{L}\p{N}]/u.test(text[index - 1] ?? "") && /[\p{L}\p{N}]/u.test(text[index + 1] ?? "");
}

function bareTokenAt(text, index) {
  WIN_BARE_TOKEN.lastIndex = index;
  return WIN_BARE_TOKEN.exec(text)?.[0] ?? "";
}

function bareWindowsUserLen(rest) {
  const firstRaw = bareTokenAt(rest, 0);
  if (!firstRaw) return 0;
  const firstTrimmed = firstRaw.replace(WIN_BARE_TRIM, "");
  if (!firstTrimmed) return 0;

  let end = firstTrimmed.length;
  if ((firstTrimmed.length < firstRaw.length && !WIN_INITIAL.test(firstRaw)) || !/^\p{Lu}/u.test(firstTrimmed)) return end;

  let cursor = firstRaw.length;
  while (rest[cursor] === " ") {
    let nextPos = cursor;
    while (rest[nextPos] === " ") nextPos++;
    let raw = "";
    let trimmed = "";
    while (true) {
      raw = bareTokenAt(rest, nextPos);
      if (!raw) break;
      trimmed = raw.replace(WIN_BARE_TRIM, "");
      if (trimmed.length === raw.length && WIN_PARTICLES.has(trimmed)) {
        let afterParticle = nextPos + raw.length;
        if (rest[afterParticle] !== " ") {
          raw = "";
          break;
        }
        while (rest[afterParticle] === " ") afterParticle++;
        nextPos = afterParticle;
        continue;
      }
      break;
    }
    if (!raw || !trimmed || !WIN_NAME_WORD.test(trimmed)) break;
    const afterRaw = nextPos + raw.length;
    if (rest[afterRaw] === ":" && (rest[afterRaw + 1] === "\\" || rest[afterRaw + 1] === "/")) break;
    end = nextPos + trimmed.length;
    cursor = afterRaw;
    if (trimmed.length < raw.length && !WIN_INITIAL.test(raw)) break;
  }
  return end;
}

function windowsUserEnd(text, matchStart, afterPrefix) {
  const rest = text.slice(afterPrefix);
  if (!rest || /^\s/.test(rest) || WIN_SKIP_USER.test(rest) || WIN_SKIP_DOT.test(rest)) return 0;

  const before = text.slice(0, matchStart);
  const lead = before.match(WIN_LEAD_PREFIX)?.[0].length ?? 0;
  const pathStart = matchStart - lead;
  const opener = text[pathStart - 1] ?? "";
  const closer = Object.hasOwn(WIN_CLOSERS, opener) ? WIN_CLOSERS[opener] : "";
  const quote = opener === '"' || opener === "'" || opener === "`" ? opener : "";

  let end = 0;
  let depth = 0;
  while (end < rest.length) {
    const ch = rest[end];
    if (quote && ch === quote && !isApostrophe(rest, end)) break;
    if (!quote && closer) {
      if (ch === opener) depth++;
      else if (ch === closer) {
        if (depth === 0) break;
        depth--;
      }
    }
    if (ch === "\\" || ch === "/" || ch === ":" || ch === "*" || ch === "?" || ch === '"' || ch === "<" || ch === ">" || ch === "|" || ch === "\r" || ch === "\n") break;
    end++;
  }

  const segment = rest.slice(0, end);
  const stop = rest[end] ?? "";
  const nonEmptyNoTrailSpace = segment.length > 0 && !/\s/.test(segment[segment.length - 1]);
  const words = segment.trim() ? segment.trim().split(/\s+/).length : 0;

  if (nonEmptyNoTrailSpace && (stop === "/" || stop === "\\")) return end;
  if (quote && stop === quote && segment.length > 0) return end;
  if (!quote && closer && stop === closer && segment.length > 0) return end;

  const lineStart = text.lastIndexOf("\n", pathStart - 1) + 1;
  const lineBefore = text.slice(lineStart, pathStart);
  const isAssign = WIN_ASSIGN_BEFORE.test(lineBefore);
  const isLineStart = WIN_LINE_START.test(lineBefore);
  if ((isLineStart || isAssign) && nonEmptyNoTrailSpace && stop === ">" && words <= 4) return end;
  if (stop === "" || stop === "\r" || stop === "\n") {
    const acceptLine = isAssign || (isLineStart && words > 0 && words <= 3 && !/[.,;:!?()[\]{}<>]/.test(segment));
    if (acceptLine) {
      let trimmedEnd = end;
      while (trimmedEnd > 0 && (rest[trimmedEnd - 1] === " " || rest[trimmedEnd - 1] === "\t")) trimmedEnd--;
      if (trimmedEnd > 0) return trimmedEnd;
    }
  }

  return bareWindowsUserLen(rest);
}

function redactWindowsHomePaths(text) {
  let out = "";
  let pos = 0;
  WIN_PREFIX.lastIndex = 0;
  let match;
  while ((match = WIN_PREFIX.exec(text)) !== null) {
    const prefix = match[0];
    const afterPrefix = match.index + prefix.length;
    const len = windowsUserEnd(text, match.index, afterPrefix);
    out += text.slice(pos, afterPrefix);
    if (len > 0) {
      out += "[user]";
      pos = afterPrefix + len;
      WIN_PREFIX.lastIndex = pos;
    } else {
      pos = afterPrefix;
    }
  }
  return out + text.slice(pos);
}

export function scrubText(text) {
  let out = String(text ?? "");
  for (const pattern of SECRET_PATTERNS) out = out.replace(pattern, "[secret]");
  out = redactCredentialLines(out.replace(URL_PATTERN, trimUrl));
  out = out.replace(DIGEST_PATTERN, "Digest$1[secret]");
  out = out.replace(HEADER_PATTERN, (match, name, gap, value) => `${name}${gap}${value.match(/^(?:Bearer|Basic|Token)[ \t]+/i)?.[0] ?? ""}[secret]`);
  out = out.replace(URL_PATTERN, trimUrl);
  out = out.replace(KEY_VALUE_PATTERN, "$1$2[secret]");
  out = out.replace(SECRET_FLAG_PATTERN, "$1$2[secret]");
  out = out.replace(USER_FLAG_PATTERN, "$1$2[secret]");
  out = out.replace(COOKIE_PAIR_PATTERN, "$1$2[secret]");
  out = out.replace(AUTH_HEADER_PATTERN, (match, scheme, gap) => (match.endsWith("[secret]") ? match : `${scheme}${gap}[secret]`));
  out = out.replace(EMAIL_PATTERN, "[email]");
  out = redactWindowsHomePaths(out);
  out = out.replace(HOME_PATTERN, "$1[user]");
  return out;
}

export function quietMentions(text) {
  return String(text ?? "").replace(/(^|[^A-Za-z0-9_`])@(?=[A-Za-z0-9])/g, "$1@\u200b");
}

export function scrubForIssue(text) {
  return quietMentions(scrubText(text));
}
