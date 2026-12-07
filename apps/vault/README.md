# Cloud Vault service

The zero-knowledge sync server behind the [Cloud Vault plugin](../../extras/plugins/cloud-vault/README.md):
Elysia routes, Better Auth sessions and PostgreSQL. It stores only ciphertext; the design is in
[`spec/cloud-vault.md`](../../spec/cloud-vault.md).

## API

| Route | What it does |
| --- | --- |
| `GET /healthz` | `{ ok, db }`, `503` when Postgres doesn't answer |
| `/api/auth/*` | Better Auth: `sign-up/email`, `sign-in/email`, `get-session`, `sign-out` (bearer tokens in `set-auth-token`) |
| `GET /api/v1/prelogin?email=` | The account's KDF settings, or a stable decoy for an unknown email |
| `GET`, `PUT /api/v1/vault/key` | The wrapped vault key; `PUT` takes `expectedKeyVersion` and answers `409` when it's stale, `403` before the email is verified when verification is on |
| `GET /api/v1/vault/items?since=&limit=` | Envelopes and tombstones after a revision, with `nextRevision` and `hasMore`; a page stops at about 2 MiB (always at least one item), so keep pulling from `nextRevision` while `hasMore` |
| `PUT /api/v1/vault/items/:id` | Upsert with `expectedVersion`; `409` carries the server's envelope (also when the id holds another kind) |
| `DELETE /api/v1/vault/items/:id?expectedVersion=` | Writes a tombstone other devices pull |
| `POST /api/v1/vault/sync` | Up to 100 changes in one transaction, all or none, then a pull page that shares the 2 MiB budget with `applied` |
| `GET /api/v1/vault/devices`, `DELETE /api/v1/vault/devices/:id` | List and sign out sessions |

## Run it locally

You need Node 24 or later, pnpm and a PostgreSQL 15+ database.

```sh
pnpm -C apps/vault install --ignore-workspace
export DATABASE_URL=postgres://vault:vault@localhost:5432/vault
export BETTER_AUTH_SECRET="$(openssl rand -base64 48)"
export BETTER_AUTH_URL=http://localhost:3000
pnpm -C apps/vault migrate
pnpm -C apps/vault start
```

Migrations also run on start (set `VAULT_MIGRATE_ON_START=0` to skip). Instead of `DATABASE_URL` you can set
`PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD` and `PGDATABASE`. `VAULT_ALLOWED_ORIGINS` is a comma-separated
CORS allow-list (empty by default; the plugin doesn't need CORS). `VAULT_DB_POOL` sets the pool size.
Rate limits and Better Auth key on the client's address. Without `VAULT_CLIENT_IP_HEADER` that is the socket
peer and every forwarded header is ignored, so a client can't spoof its way past the limits. Behind a proxy, set
`VAULT_CLIENT_IP_HEADER` to the header the proxy sets (`fly-client-ip` on Fly and Hexclave); only its last hop
counts, and the socket peer covers a request without it. `/healthz` is never rate limited.

Email verification is off by default, which suits self-hosting and tests. `VAULT_REQUIRE_EMAIL_VERIFICATION=1`
makes Better Auth email a 24-hour link at sign-up and refuses `PUT /api/v1/vault/key` with `403` until the
address is verified, so nobody can claim a vault for an email they don't own. The link goes through the
`sendVerificationEmail` hook in `src/auth.ts`; the server posts `{to, subject, text}` to
`VAULT_VERIFICATION_WEBHOOK` (https) with `Authorization: Bearer $VAULT_VERIFICATION_WEBHOOK_TOKEN` (32+
characters), so any SMTP relay or mail API with an HTTPS endpoint works. Verification on without a webhook
refuses to start.

Then install the plugin (copy `extras/plugins/cloud-vault` to `~/.config/ardia/plugins/cloud-vault`), turn it
on, and enter `http://localhost:3000` as the server on its sign-in screen. Only loopback addresses may use http.

## Test

```sh
pnpm -C apps/vault test
```

The suites run every route against both the in-memory repository and PGlite (real Postgres compiled to
WebAssembly), check the migrations against Better Auth's own schema, and drive the plugin's controller against
the server end to end, then scan every stored row for plaintext. No external database is needed.

## Deploy on Hexclave

`infra/vault/hexclave.deploy.ts` declares the `vault` deployment group: `ardia-vault` (serverless, public,
2 to 4 instances, built from this folder's `Dockerfile`) and `ardia-vault-db` (Postgres 17 with a 10 GB
volume, private). Production sets `VAULT_REQUIRE_EMAIL_VERIFICATION=1`, so before the first deploy add four
secrets to the Hexclave project:

| Secret | Value |
| --- | --- |
| `VAULT_BETTER_AUTH_SECRET` | 48 or more random bytes, base64 |
| `VAULT_POSTGRES_PASSWORD` | A random database password |
| `VAULT_VERIFICATION_WEBHOOK` | The mail relay's HTTPS send endpoint (a private Hexclave service holding the SMTP credentials, or the mail provider's send API) |
| `VAULT_VERIFICATION_WEBHOOK_TOKEN` | The relay's bearer token, 32 or more characters |

Hexclave refuses to deploy while any of them has no value, and the service refuses to start with verification
on and no webhook, so production can't come up letting anyone claim an email; see `spec/cloud-vault.md` §7.

Then `infra/vault/deploy.sh build` tests and stages the app and checks the deploy file's environment against
the service's config (`infra/vault/test/deploy.test.mjs`), and `infra/vault/deploy.sh deploy` ships it.
The Deploy workflow doesn't deploy this group, so every release of the service is a deliberate step.
