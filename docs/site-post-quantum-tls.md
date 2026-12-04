# Post-quantum TLS for ardia.dev

This is a rollout plan, not an active configuration. Review it before making
any provider, certificate, or DNS change.

## Where public TLS is handled

The apex points at the same address as `www.ardia.dev`, whose CNAME points at
`*.fly.dev`. Spaceship is authoritative for DNS. The
[Hexclave site service](../infra/site/hexclave.deploy.ts) exposes HTTP on port
8080, and [nginx](../infra/site/nginx.conf) serves that HTTP and redirects
`www.ardia.dev` to the apex. HTTPS is negotiated at Fly Proxy before a request
reaches nginx, even when it ends in a redirect.

The [December 4 public check](https://arewepostquantum.com/ardia.dev) reported
classical X25519 on the apex and no hybrid key exchange on either hostname.
Treat this as the reported baseline and recheck both hosts before rollout.

## Proposed change

1. **Keep the existing edge if it can support hybrid key exchange.** Ask
   Hexclave/Fly whether the managed public edge can prefer
   `X25519MLKEM768` on both hostnames while retaining `X25519` and TLS 1.2
   fallback. Fly's [documented TLS settings](https://docs.fly.io/reference/configuration#servicesportstls_options)
   do not expose a group list. Do not add an nginx TLS setting or an
   undocumented Hexclave/Fly option to try to fix the public handshake.
2. **If the current edge cannot do it, stage a managed HTTPS proxy.** A
   [Cloudflare proxied hostname with TLS 1.3](https://developers.cloudflare.com/ssl/post-quantum-cryptography/)
   is one option. Before proposing a DNS cutover, confirm domain/certificate
   ownership, proxy both names in a staging-equivalent setup, and use
   [Full (strict)](https://developers.cloudflare.com/ssl/origin-configuration/ssl-modes/full-strict/)
   with a trusted Fly origin certificate and matching hostname. Do not use
   Flexible TLS. Check that the existing authoritative DNS setup can support
   both names; a [partial setup](https://developers.cloudflare.com/dns/zone-setups/partial-setup/)
   has plan and apex-flattening constraints, and moving nameservers is a separate
   change. Preserve mail, verification, certificate-renewal, and unrelated
   records. Do not hardcode the current Fly IP as a new origin.
3. **Keep TLS 1.2 for this rollout.** Modern clients can negotiate the hybrid
   group. TLS 1.3 clients without it still need classical key exchange, and
   older updaters, browsers, and CLI runtimes may need TLS 1.2. Large hybrid
   handshakes can also expose middlebox issues. Only consider raising the
   minimum TLS version after representative client checks. A hybrid key
   exchange at a new edge would not prove post-quantum protection between
   that edge and Fly or change certificate signatures.

## Verify and roll back

Record pre-change DNS, certificate and HTTP behavior, then use
[OpenSSL 3.5 or later](https://docs.openssl.org/3.5/man1/openssl-s_client/) with a
normal trust store. Run against staging first, then both public names after
approval. For each host require certificate validation, hybrid negotiation, and
successful classical fallback:

```sh
for host in ardia.dev www.ardia.dev; do
  openssl s_client -connect "$host:443" -servername "$host" \
    -verify_hostname "$host" -verify_return_error -tls1_3 \
    -groups X25519MLKEM768 -brief </dev/null || exit 1
  openssl s_client -connect "$host:443" -servername "$host" \
    -verify_hostname "$host" -verify_return_error -tls1_3 \
    -groups X25519 -brief </dev/null || exit 1
  openssl s_client -connect "$host:443" -servername "$host" \
    -verify_hostname "$host" -verify_return_error -tls1_2 \
    -brief </dev/null || exit 1
done
```

Also test that offering both groups works and selects the hybrid group with a
current client. Compare that with a fresh public scanner result; record the
negotiated group separately from certificate verification. Check the apex page,
`www` redirect including a path and query string, `/appcast.xml` and
`/nightly` redirects, and the current released updater and CLI. If a proxy
changes the client IP seen by nginx, verify that client attribution and rate
limits still behave correctly before approving a cutover. Use synthetic staging
requests for write paths.

If TLS or those HTTP paths regress, restore the previous provider setting or
DNS records and verify both names again. Keep the previous certificates and
origin ready through the rollback window. No production action is part of this PR.
