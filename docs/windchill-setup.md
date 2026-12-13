# Windchill connection: setup guide for IT and the Windchill admin

The PLM app can show Windchill parts, documents and change notices next to its own
tables. Engineers add a **Windchill reference** column to a table and paste or search a
Windchill number; the app keeps a read-only copy of a few fields (name, revision,
lifecycle state, owner, latest change notice), links back to the Windchill page, and
re-reads them on a schedule. When Windchill revises an object or changes its state,
every record that refers to it is flagged for review.

**Windchill stays the master.** The app never writes to Windchill: it sends only HTTP
`GET` requests. Parts, documents and change requests are still created, revised and
released in Windchill.

Until the values below are set, the connection is **off** and the rest of the app works
as before. For demos there is a stand-in server (see the end of this page).

Items marked **(assumption)** are our best guess about your Windchill. Please correct
them when you hand the values back.

## What we need from you

1. **Windchill REST Services (WRS) enabled** with the `ProdMgmt`, `DocMgmt` and
   `ChangeMgmt` domains. WRS ships with Windchill 11.0 M030 and later
   **(assumption: Windchill 12.x or 13.x)**. Check by opening
   `https://<windchill host>/Windchill/servlet/odata/ProdMgmt/$metadata` while signed in.
2. **A read-only service account**, for example `plm-reader`:
   - Read access to the contexts (products and libraries) whose parts, documents and
     change notices the app should see. Nothing else; it never needs to modify anything.
   - A password that does not expire, or a rotation plan (see "Changing the password").
   - Basic authentication allowed for this account on the WRS endpoints
     **(assumption: your Windchill accepts basic auth on `/servlet/odata`; if it only
     allows SSO or OAuth, tell us and we will add that)**.
3. **Network access** from the server that runs the PLM app to the Windchill web server
   over HTTPS (normally port 443).
4. **Which object types matter most.** The app supports parts, documents and change
   notices; we started with parts **(assumption)**.

## What to hand back

| Variable | Example | Meaning |
|---|---|---|
| `WINDCHILL_URL` | `https://windchill.yourcompany.com/Windchill` | Windchill web app address, up to and including `/Windchill`. Empty = off. |
| `WINDCHILL_USER` | `plm-reader` | The service account |
| `WINDCHILL_PASSWORD` | (secret) | Its password. Give it to whoever runs the server, not by email. |
| `WINDCHILL_LINK_URL` | `https://windchill.yourcompany.com/Windchill` | Optional. Address people's browsers use, if different from the server's. |
| `WINDCHILL_ODATA_PATH` | `servlet/odata` | Optional. Only if WRS lives somewhere else. |
| `WINDCHILL_SYNC_MINUTES` | `60` | Optional. Minutes between scheduled syncs; `0` = only when someone clicks *Sync now*. |
| `WINDCHILL_TIMEOUT_SECS` | `20` | Optional. Per-request timeout, 1 to 120. |

The server operator puts these in `.env` next to `docker-compose.yml` (the file is never
committed) and removes the `COMPOSE_PROFILES=windchill-mock` line so the stand-in no
longer starts. Then `docker compose up -d`. A typo (a URL with a password in it, a
missing password, a non-number) stops the API at startup with a message naming the
variable, rather than running half-configured.

## What the app sends to Windchill

All requests are `GET`, with `Accept: application/json` and basic auth, to
`<WINDCHILL_URL>/servlet/odata/`:

| When | Request |
|---|---|
| Someone pastes a number | `ProdMgmt/Parts?$filter=Number eq 'BRK-1001'&$top=…` (or `DocMgmt/Documents`, `ChangeMgmt/ChangeNotices`) |
| Someone searches | `ProdMgmt/Parts?$filter=startswith(Number,'BRK') or contains(Name,'BRK')&$top=…` |
| Latest change notice | `ProdMgmt/Parts('<object id>')/ResultedByChangeObjects` |
| Sync (scheduled or *Sync now*) | The number lookup above, once for each object the app holds |
| Scheduled pulls (each sync, and *How many match?*) | `ChangeMgmt/ChangeNotices?$filter=startswith(Number,'CN-') and contains(Name,'pump')&$top=200`, following `@odata.nextLink` (same server only) or `$skip` page by page, up to the pull's limit (max 5,000); then the change-notice lookup above only for objects that are new or whose revision, state or last-modified date moved |
| Start-up health check | `ProdMgmt/Parts?$top=1` |

Numbers are checked against `^[A-Za-z0-9-_./ ]{1,64}$` and every value is quoted as an
OData string, so typed text can't change a query. Redirects are not followed. A sync runs
one request at a time, so 1,000 referenced objects is about 2,000 small requests per
sync **(assumption: acceptable load once an hour; lower `WINDCHILL_SYNC_MINUTES` only if
you're happy with more)**.

Scheduled pulls are set up in the app (sidebar, under the Windchill tables: *Scheduled
pulls*), not in `.env`. Each names a kind (parts, documents, change notices) and optional
conditions: number starts with, name contains, and lifecycle state. The state is checked
by the app on each number's latest version rather than sent to Windchill, because a
`State` filter would match older released iterations of a part that is now in work. A
pull of 1,000 objects that mostly didn't change costs about 5 list requests per sync.

Fields read: `ID`, `Number`, `Name`, `Revision`, `Version`, `State`, `CreatedBy`,
`ModifiedBy`, `LastModified`. Where Windchill returns several iterations of one number,
the app keeps the highest version.

## TLS and proxies

- The API trusts the operating system's certificate store. If Windchill uses a
  certificate from your company CA, add that CA to the API image (copy the `.crt` into
  `/usr/local/share/ca-certificates/` and run `update-ca-certificates` in
  `backend/Dockerfile`). Certificate checks are never switched off.
- The API honours `HTTPS_PROXY` / `NO_PROXY`. If the server has a proxy set for the
  internet, add the Windchill host to `NO_PROXY`.

## Changing the password

Update `WINDCHILL_PASSWORD` in `.env` and run `docker compose up -d api`. Syncs fail with
"Windchill refused the service account" between the change in Windchill and the restart;
nothing is lost, the next sync catches up.

## What people see when something is wrong

- Windchill down or slow: the search and *Sync now* say "Windchill could not be reached"
  (HTTP 502 `WINDCHILL_UNAVAILABLE`). Records already copied stay visible.
- Wrong password: "Windchill refused the service account". The password is never written
  to logs, error messages or the database.
- An object deleted or moved out of the account's reach: the sync lists it as *missing*
  and leaves the last copy in place.

## To confirm with you (our guesses)

1. Windchill version, and that WRS is installed and licensed.
2. Basic auth is allowed for a service account on `/servlet/odata`, or which of SSO/OAuth to use instead.
3. `CreatedBy` / `ModifiedBy` are returned on parts and documents (some versions need
   `$expand`; the app leaves the owner columns blank if they're missing).
4. `ResultedByChangeObjects` is the navigation from a part or document to its change
   notices in your version. If not, the *Latest change notice* column stays blank.
5. `Version` looks like `A.1 (Design)` (revision.iteration and view).
6. Whether `Number eq` is case sensitive in your setup (the app matches numbers it already
   holds case-insensitively either way).
7. Which object types to switch on first: parts, then documents, then change notices.
8. Scheduled pulls filter by number prefix and name. If your parts are better split by
   product or context, tell us the WRS property (for example `Context/Name`) and we'll add it.
9. Which deep link format your users open: the app uses
   `/Windchill/app/#ptc1/tcomp/infoPage?oid=<object id>`.

## The stand-in Windchill (demos only)

`docker compose up` with the `.env.example` defaults also starts `windchill-mock`, a small
server that answers the same WRS requests with the demo parts and drawings. Its page at
<http://localhost:8090/Windchill/app/> (published on 127.0.0.1 only) lets a presenter
revise a part or change its state, so the next sync has something to flag. It is not
Windchill and must not be pointed at real data.
