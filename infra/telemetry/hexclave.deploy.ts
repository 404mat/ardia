import { SECRETS, SEAWEEDFS_4_51, SERVICES } from "../shared";

export const deploymentGroupId = "posthog";

const OBJECTS_TTL = "30d";
const OBJECTS_RULES = [
  { prefix: "/buckets/replays/", options: `-ttl=${OBJECTS_TTL}`, applied: `"ttl": *"${OBJECTS_TTL}"` },
  { prefix: "/topics/.system/log/", options: "-collection=filerlog -volumeGrowthCount=1", applied: '"collection": *"filerlog"' },
];
const OBJECTS_PRUNE_AFTER_DAYS = 32;
const WEED_SERVER = "weed server -dir=/data/weed -filer -master.volumePreallocate=false -master.volumeSizeLimitMB=1024 -volume.max=14 -volume.minFreeSpace=2GiB";
const WEED_SHELL = "weed shell -master=localhost:9333";
const rulesApplied = `[ "$(printf 'fs.configure\\n' | ${WEED_SHELL} 2>/dev/null | grep -cE '${OBJECTS_RULES.map((rule) => rule.applied).join("|")}')" = ${OBJECTS_RULES.length} ]`;
const applyRules = `printf '${OBJECTS_RULES.map((rule) => `fs.configure -locationPrefix=${rule.prefix} ${rule.options} -apply\\n`).join("")}' | ${WEED_SHELL} >/dev/null 2>&1`;
const OBJECTS_PRUNE_ONCE =
  `cutoff=$(date -u -d "@$(( $(date +%s) - ${OBJECTS_PRUNE_AFTER_DAYS * 86400} ))" +%F); ` +
  `for root in ${OBJECTS_RULES.map((rule) => rule.prefix.replace(/\/$/, "")).join(" ")}; do ` +
  `printf 'fs.ls %s/\\n' "$root" | ${WEED_SHELL} 2>/dev/null | awk -v cutoff="$cutoff" '/^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/ && $0 < cutoff' | ` +
  `while read -r day; do printf 'fs.rm -r %s/%s\\n' "$root" "$day" | ${WEED_SHELL} >/dev/null 2>&1 && echo "[ac] pruned $root/$day"; done; done`;
const OBJECTS_START =
  "mkdir -p /data/weed && cd /data/weed || exit 1; " +
  `{ ${WEED_SERVER} -filer.port=18888 & } ; boot=$!; tries=0; ` +
  `until ${rulesApplied}; do ` +
  `kill -0 $boot 2>/dev/null || { echo '[ac] weed exited before the storage rules were set'; exit 1; }; ` +
  `tries=$((tries + 1)); [ $tries -le 90 ] || { echo '[ac] storage rules not set after 90 tries, not opening the filer'; kill $boot; exit 1; }; ` +
  `${applyRules}; sleep 2; done; ` +
  `kill $boot; wait $boot; echo '[ac] replays kept ${OBJECTS_TTL}, filer log in its own volume'; ` +
  `{ (while sleep 3600; do ${OBJECTS_PRUNE_ONCE}; done) & } ; ` +
  `exec ${WEED_SERVER}`;

export const deploy = ({ secret, service }: any) => ({
  services: {
    [SERVICES.clickhouse]: {
      type: "server",
      minInstances: 1,
      memory: "8GB",
      ports: { 8123: { protocol: "tcp" }, 9000: { protocol: "tcp" } },
      dockerfilePath: "clickhouse/Dockerfile",
      persistentVolumes: { chdata: { path: "/data", sizeGb: 20 } },
      env: {
        CLICKHOUSE_ADMIN_PASSWORD: secret(SECRETS.clickhouseAdmin),
        CLICKHOUSE_OTEL_PASSWORD: secret(SECRETS.clickhouseOtel),
        CLICKHOUSE_READER_PASSWORD: secret(SECRETS.clickhouseReader),
        CLICKHOUSE_SANDBOX_PASSWORD: secret(SECRETS.clickhouseAdmin),
      },
    },

    [SERVICES.collector]: {
      type: "server",
      minInstances: 1,
      memory: "512MB",
      ports: { 4318: { protocol: "tcp" }, 13133: { protocol: "tcp" } },
      dockerfilePath: "collector/Dockerfile",
      env: {
        CLICKHOUSE_HOST: service(SERVICES.clickhouse).hostname(),
        CLICKHOUSE_OTEL_PASSWORD: secret(SECRETS.clickhouseOtel),
      },
    },

    [SERVICES.objects]: {
      type: "server",
      minInstances: 1,
      memory: "1GB",
      ports: { 8888: { protocol: "tcp" } },
      image: SEAWEEDFS_4_51,
      startCommand: OBJECTS_START,
      persistentVolumes: { objects: { path: "/data", sizeGb: 20 } },
      env: {},
    },
  },
});
