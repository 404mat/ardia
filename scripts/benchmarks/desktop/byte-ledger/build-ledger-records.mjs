import { existsSync, readFileSync, realpathSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { UBO_ID } from '../ubo-cache.mjs';

const extension = `chrome-extension://${UBO_ID}`;
const urlhausPaths = new Map([
  ['malware-filter.gitlab.io', '/urlhaus-filter/urlhaus-filter-vivaldi-online.txt'],
  ['curbengh.github.io', '/malware-filter/urlhaus-filter-vivaldi-online.txt'],
]);

export const isUrlhaus = (url) => url.protocol === 'https:' && urlhausPaths.get(url.hostname) === url.pathname;
const hostIsSite = (url) => url?.hostname === 'ardia.dev' || url?.hostname.endsWith('.ardia.dev');
const measures = ['sent', 'received', 'packets'];
const readJSONLines = (path) => readFileSync(path, 'utf8').trimEnd().split('\n').map(JSON.parse);

function httpTiming(log, capture) {
  const types = log.constants.logEventTypes;
  const offset = Number(log.constants.timeTickOffset) - Date.parse(capture.startedAt);
  const requests = new Map();
  const urlhaus = [];
  const timing = new Map();
  for (const { type, time, source, params } of log.events) {
    const requestId = `${source.type}:${source.id}`;
    if (type === types.URL_REQUEST_START_JOB) {
      const url = URL.parse(params.url);
      if (!url?.hostname) {
        requests.delete(requestId);
        continue;
      }
      const isExtension = params.initiator === extension;
      const isSite = hostIsSite(url) || hostIsSite(URL.parse(params.initiator ?? ''));
      const category = isExtension ? 'uBlock Origin' : (isSite && url.pathname.startsWith('/otel/'))
        ? 'ardia.dev telemetry' : isSite ? 'ardia.dev' : params.targetDocument ? 'HTTPS document' : 'other';
      const isURLhaus = isExtension && isUrlhaus(url);
      const response = isURLhaus ? { host: url.hostname, bytes: 0, header: [], status: null, lastReadMs: null } : null;
      if (response) urlhaus.push(response);
      requests.set(requestId, { category, hostname: url.hostname, response });
      continue;
    }
    const request = requests.get(requestId);
    const millis = Number(time) + offset;
    if (!request || !Number.isFinite(millis) || millis < 0 || millis >= capture.seconds * 1000) continue;
    if (type === types.HTTP_TRANSACTION_READ_RESPONSE_HEADERS && request.response) {
      request.response.header = params.headers;
      request.response.status = params.status ?? null;
    }
    if (type !== types.URL_REQUEST_JOB_BYTES_READ || !Number.isSafeInteger(params.byte_count) || params.byte_count <= 0) continue;
    const bytes = params.byte_count;
    if (request.response) {
      request.response.bytes += bytes;
      request.response.lastReadMs = Math.max(request.response.lastReadMs ?? 0, millis);
    }
    const { category, hostname } = request;
    const group = JSON.stringify([category, hostname]);
    const totals = timing.get(group) ?? { category, hostname, first30: 0, after30: 0, lastReadMs: 0 };
    totals[millis < 30000 ? 'first30' : 'after30'] += bytes;
    totals.lastReadMs = Math.max(totals.lastReadMs, millis);
    timing.set(group, totals);
  }
  return { urlhaus: urlhaus.filter(({ bytes }) => bytes > 0), timing: [...timing.values()] };
}

export function publicResponseHeaders(headers) {
  if (!Array.isArray(headers)) return [];
  const lengths = headers.filter((value) => /^content-length:\s*\d+\s*$/i.test(value));
  const encodings = headers.filter((value) => /^content-encoding:/i.test(value));
  if (!encodings.length) return lengths;
  const [encoding] = encodings;
  if (encodings.length !== 1 || !/^content-encoding:\s*(?:br|gzip|identity|deflate|zstd)\s*$/i.test(encoding)) {
    return [...lengths, 'content-encoding: unsupported'];
  }
  return [...lengths, encoding];
}

export function mirrorEncoding(responses) {
  if (responses.length !== 1 || responses[0].status !== 200) return 'unclassified';
  const [response] = responses;
  const lengths = response.header.filter((value) => /^content-length:/i.test(value));
  const encoding = response.header.find((value) => /^content-encoding:/i.test(value));
  if (lengths.length !== 1 || Number(lengths[0].split(':', 2)[1]) !== response.bytes) return 'unclassified';
  const value = encoding ? encoding.split(':', 2)[1].trim().toLowerCase() : 'identity';
  return /^(?:br|gzip|identity|deflate|zstd)$/.test(value) ? value : 'unclassified';
}

export function buildRecords(input) {
  const directory = dirname(resolve(input));
  const peerIds = new Map();
  return readJSONLines(input).map(({ host, mode, scenario, run, netLog, capture }) => {
    if (!/^netlog\/(primary|secondary)\/(tail-)?(blank|site)-[1-9][0-9]*\.netlog\.json$/.test(netLog)) {
      throw new Error(`Unexpected relative NetLog path ${netLog}`);
    }
    const trace = JSON.parse(readFileSync(resolve(directory, netLog), 'utf8'));
    const { urlhaus, timing } = httpTiming(trace, capture);
    const httpResponseBytes = timing.reduce((sum, row) => sum + row.first30 + row.after30, 0);
    if (httpResponseBytes !== capture.httpResponseBytes) throw new Error(`HTTP response bytes changed after redaction for ${netLog}`);
    const aliases = capture.peers.map(({ address, ...counts }) => {
      if (address !== null && !peerIds.has(address)) peerIds.set(address, peerIds.size + 1);
      return [address == null ? null : peerIds.get(address), ...measures.map((key) => counts[key])];
    });
    const { startedAt, seconds, total, processes, dnsPort53, viaEffectivePid, timeBuckets } = capture;
    const record = { host, mode, scenario, run, interface: capture.interface, machine: capture.host, target: capture.target, startedAt, seconds, kernelDrops: capture.capture.kernelDrops,
      mirror: mirrorEncoding(urlhaus), urlhaus, total, processes, dnsPort53, viaEffectivePid, timeBuckets, peers: aliases,
      httpResponseBytes, netLogTiming: timing, netLog,
      build: { appSha256: capture.build.binarySha256, chromiumSha256: capture.build.chromiumSha256,
        benchmarkSha256: capture.benchmark.scriptSha256, reportedSourceRevision: capture.build.reportedSourceRevision } };
    if (seconds > 30) {
      const tail = timeBuckets.filter(({ offsetSeconds }) => offsetSeconds >= 30);
      record.ipAfter30 = Object.fromEntries(measures.map((key) => [key, tail.reduce((sum, bucket) => sum + bucket[key], 0)]));
    }
    return record;
  });
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  for (const record of buildRecords(process.argv[2] ?? 'captures.jsonl')) console.log(JSON.stringify(record));
}
