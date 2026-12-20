# Deploying the relay

Nothing here has been deployed. This is what the owner signs in for and what the lead then does.

## 1. What the relay is for

The app runs on GitHub Pages and works without the relay (zero-key mode): policies, typed prices, check-live links and the cashier card need no server. A browser can't call Keepa or Best Buy directly (their terms want the key on a server), and the UPCitemdb trial limits calls per IP address. The relay is a small server that holds those keys, calls the three APIs for the phone, caches the answers, and only answers phones that carry a device token.

## 2. Variables

The relay reads these once at startup. All are optional, but with no `RELAY_ALLOWED_ORIGINS` and no `RELAY_TOKEN_SHA256` no browser can use it.

| Variable | What it does | Secret? |
| --- | --- | --- |
| `BIND_ADDR` | Where it listens. Default `0.0.0.0:8080`, which the image uses. A host that hands out a `PORT` needs `BIND_ADDR=0.0.0.0:$PORT`. | no |
| `RELAY_ALLOWED_ORIGINS` | The origins allowed to call it, comma-separated, exactly as a browser sends them: `https://<user>.github.io` for the Pages site (no path, no trailing slash, lower case). | no |
| `RELAY_TOKEN_SHA256` | The device tokens' hashes, as `label:hash` entries separated by commas. A request is accepted only if its token hashes to one of them. To revoke a device, remove its entry and restart. | yes (treat as one) |
| `KEEPA_KEY` | Keepa API key. Keepa is off without it. | yes |
| `BESTBUY_KEY` | Best Buy API key. Best Buy is off without it. | yes |
| `UPCITEMDB_MODE` | `trial` (the default, the keyless endpoint) or `off`. | no |
| `RUST_LOG` | Log filter. Default `info`. Tokens and keys are never logged. | no |

The image holds no secrets. Set the secrets in the host's own secret store, never in a build argument or a file in the repo.

## 3. Device tokens

Run once per device, anywhere the binary runs (a local build is fine):

```sh
pms-relay mint-token --label owner-phone
```

It prints the token once, then a `label:hash` line. The token goes into the app's Settings on that phone; the hash line goes into `RELAY_TOKEN_SHA256` on the host (add it after a comma if there are others). The relay stores only hashes, so a lost token can't be shown again: mint a new one and remove the old entry.

With the image: `docker run --rm <image> mint-token --label owner-phone`.

## 4. Host options

For each: the owner signs in, then the lead does the rest. Prices were not researched, so check them when deciding. Where a flag below is marked "check the host's docs", don't trust this page for it.

The Dockerfile is `crates/pms-relay/Dockerfile`; the build context is the repo root.

### Fly.io

- **Owner:** signs in (`fly auth login` opens a browser page) and approves any billing.
- **Lead:**
  1. `fly launch --no-deploy --dockerfile crates/pms-relay/Dockerfile` from the repo root; check the host's docs for the flags that name the app and region.
  2. In the generated `fly.toml`, set the internal port to 8080 and let machines stop when idle (check the host's docs for the exact keys). Don't commit the file without the lead's review.
  3. `fly secrets set RELAY_ALLOWED_ORIGINS=… RELAY_TOKEN_SHA256=… KEEPA_KEY=… BESTBUY_KEY=…`
  4. `fly deploy`.
- A stopped machine drops the in-memory cache and rate-limit counters; that is expected.

### Render or Railway

- **Owner:** signs in with GitHub in the browser and approves any billing.
- **Lead:** creates a web service from the repo using the Dockerfile at `crates/pms-relay/Dockerfile` with the repo root as context, and sets the variables from section 2 in the dashboard's environment settings. These hosts give a `PORT`: set `BIND_ADDR=0.0.0.0:$PORT` if the host doesn't route to 8080 (check the host's docs). Check each host's docs for how a Dockerfile path is set and how its health check is pointed at `/v1/health`.

### Cloudflare Workers and Vercel

Neither runs this relay as it is. Workers needs an adapter (workers-rs around the relay's core, with the Cache API for the cache); Vercel's Rust runtime needs one too. This repo has neither adapter, so they are not options without new work.

### A small VPS

- **Owner:** creates the server with the provider and signs in, or hands the lead an SSH login for it.
- **Lead:**
  1. Build the binary: `cargo build --locked --profile relay -p pms-relay` on the server (it needs `cmake`, `make` and a C compiler), or build the image elsewhere and copy the binary out.
  2. Put it at `/usr/local/bin/pms-relay`. Make a system user with no login for it.
  3. A systemd unit that runs it as that user, with `EnvironmentFile=/etc/pms-relay.env` (a file owned by root, mode 0600, holding the section 2 variables) and `BIND_ADDR=127.0.0.1:8080` so only Caddy reaches it. Enable it with `systemctl enable --now`.
  4. Caddy in front for TLS, with a site block for the relay's domain: `reverse_proxy 127.0.0.1:8080`. Caddy gets the certificate by itself once the domain's DNS points at the server.

## 5. After the deploy

1. From the phone, open `https://<relay origin>/v1/health`. It should return JSON with the version and which sources are configured.
2. Put the relay origin in `web/config.toml`. It goes into the app's CSP `connect-src`.
3. Rebuild and redeploy Pages.
4. Enter the device token in Settings on the phone and check a product.

## 6. Terms the owner still needs to read

Keep these sources off, or behind a setting, until read (plan section 9):

- **Keepa:** its terms want the key kept on a server; check what a personal tool may show or keep.
- **Best Buy:** its licence grants use "in connection with offers to sell or sales of our products". Showing its prices to win a match at another store may be outside that.
- **UPCitemdb trial:** read the trial's limits (about 100 lookups a day per IP address). A host that shares an IP address with other users may hit the limit sooner.
