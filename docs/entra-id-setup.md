# Microsoft Entra ID sign-in: setup guide for IT

The PLM app is ready for single sign-on with Microsoft Entra ID (formerly Azure AD).
Until IT registers it, the app runs in **demo mode** (no sign-in, an "acting as" picker).
This guide is what IT needs to switch it on: one app registration, two app roles, and
a handful of values handed back to whoever runs the server.

Items marked **(assumption)** are our best guess about your environment. Please correct
them when you hand the values back.

## What the app does with Entra

- The web app signs people in with the **authorization code flow with PKCE**
  (a public "single-page application" client). **No client secret or certificate is needed.**
- It asks for `openid profile offline_access` and one API scope,
  `api://<client id>/access_as_user`, and sends the access token to its own API.
- The API checks every request's token: signature against Entra's published signing keys,
  issuer, audience, expiry, tenant ID and the `access_as_user` scope.
- People are matched by their Entra **object ID** (`oid`) and added to the app on first
  sign-in. Their PLM role comes from **app roles** in the token on every request, so
  changing someone's role in Entra takes effect at their next token (within about an hour).
- The app reads only these token claims: `oid`, `tid`, `name`, `preferred_username`,
  `roles`, `scp`. It does not call Microsoft Graph.

## Steps in the Entra admin center

### 1. Register the application

Entra admin center → **Identity → Applications → App registrations → New registration**

| Setting | Value |
|---|---|
| Name | `PLM` (any name; people see it on the sign-in and consent screens) |
| Supported account types | **Accounts in this organizational directory only** (single tenant) |
| Redirect URI | Platform **Single-page application (SPA)**, URI `https://<plm host>/auth/callback` |

`<plm host>` is the address people open the app at **(assumption: an internal HTTPS URL
such as `https://plm.yourcompany.com`; not decided yet)**. It must be HTTPS. For a trial on
one machine you can also add `http://localhost:3000/auth/callback`.

The platform must be **Single-page application**, not **Web**: the browser redeems the code
itself, and a Web platform fails with `AADSTS9002326`.

### 2. Authentication settings

**Authentication** page of the registration:

- Front-channel logout URL: leave empty.
- Implicit grant and hybrid flows: leave **both boxes unticked** (not used).
- Allow public client flows: **No**.

### 3. Expose the API scope

**Expose an API**:

1. Application ID URI → **Add** → accept the default `api://<client id>`.
   (A custom URI such as `api://plm.yourcompany.com` also works; then hand it back, see below.)
2. **Add a scope**:
   - Scope name: `access_as_user`
   - Who can consent: **Admins and users** (admin consent is granted in step 5 anyway)
   - Admin consent display name: `Access PLM as the signed-in user`
   - Admin consent description: `Lets the PLM web app call the PLM API on behalf of the signed-in user.`
   - State: Enabled

### 4. Ask for v2 access tokens

**Manifest**: set the access token version to 2.

- Microsoft Graph App Manifest view: `"api": { "requestedAccessTokenVersion": 2 }`
- AAD Graph (older) view: `"accessTokenAcceptedVersion": 2`

The API also accepts v1 tokens, so this is recommended rather than required.

### 5. Create the app roles

**App roles → Create app role**, twice:

| Display name | Allowed member types | Value | Description |
|---|---|---|---|
| PLM Engineer | Users/Groups | `PLM.Engineer` | Create and edit records, submit them for approval |
| PLM Approver | Users/Groups | `PLM.Approver` | Everything an engineer can do, plus approve or reject records and edit approval flows |

Someone with both roles is treated as an Approver. Someone with neither is signed in by
Microsoft but sees "not set up for PLM" and cannot use the app.
Different role values work too; hand them back if you change them.

### 6. API permissions and consent

**API permissions → Add a permission → My APIs → PLM → Delegated → `access_as_user`**,
then **Grant admin consent for <tenant>** so nobody sees a consent prompt.
The default Microsoft Graph `User.Read` can stay or be removed; the app does not use it.

### 7. Limit who can sign in and assign roles

Entra admin center → **Enterprise applications → PLM**:

1. **Properties → Assignment required? → Yes**. Only assigned people can sign in; others
   are stopped by Microsoft with `AADSTS50105`.
2. **Users and groups → Add user/group**: assign people or groups to *PLM Engineer* or
   *PLM Approver*.

Assigning **groups** needs Entra ID P1 or higher **(assumption: you have P1)**; without it,
assign people individually. The app reads app roles only, not group membership, so there is
no group-overage limit to worry about.

Conditional Access and MFA policies apply as for any other app; nothing app-specific is needed.

### 8. Network and hosting

- **The API server** needs outbound HTTPS to `login.microsoftonline.com` to fetch Entra's
  signing keys (cached for 24 hours, refetched when Microsoft rotates them). It honours the
  standard `HTTPS_PROXY` / `NO_PROXY` environment variables for a corporate proxy (add them
  to the `api` service's `environment` in `docker-compose.yml`).
  If it cannot reach Microsoft and has no cached keys, requests get 503, not a sign-in loop.
- **People's browsers** need to reach `login.microsoftonline.com` (sign-in page and token
  requests). The app's Content-Security-Policy already allows it.
- The app should be served over HTTPS behind your reverse proxy, at the same address as the
  redirect URI.

## What to hand back

| Value | Where to find it | Example |
|---|---|---|
| Directory (tenant) ID | Registration → Overview | `72f988bf-…` |
| Application (client) ID | Registration → Overview | `3c1e5a0d-…` |
| App URL | The `<plm host>` used in the redirect URI | `https://plm.yourcompany.com` |
| Application ID URI | Only if not the default `api://<client id>` | `api://plm.yourcompany.com` |
| Role values | Only if not `PLM.Engineer` / `PLM.Approver` | |

None of these are secrets. There is no client secret to hand over.

## Switching it on (whoever runs the server)

Add to `.env` next to `docker-compose.yml`:

```bash
AUTH_MODE=entra
ENTRA_TENANT_ID=<Directory (tenant) ID>
ENTRA_CLIENT_ID=<Application (client) ID>
ALLOWED_ORIGIN=https://plm.yourcompany.com
# Only if IT changed the defaults:
# ENTRA_API_SCOPE=api://plm.yourcompany.com/access_as_user
# ENTRA_ENGINEER_ROLE=PLM.Engineer
# ENTRA_APPROVER_ROLE=PLM.Approver
```

Then `docker compose up -d`. The API refuses to start if `AUTH_MODE=entra` and a value is
missing or malformed (for example a tenant name instead of the tenant GUID), so a typo
cannot silently leave the app open. To go back to the demo picker, set `AUTH_MODE=demo`.

### Check it works

1. `curl https://plm.yourcompany.com/api/auth/config` shows `"mode": "entra"` and your client ID.
2. `curl -i https://plm.yourcompany.com/api/item-types` returns `401`.
3. Open the app: you are sent to Microsoft, then back, with your name and role at top right.
4. Someone assigned *PLM Approver* sees "Waiting on me" approvals and can edit approval flows.
5. Someone not assigned is stopped by Microsoft (`AADSTS50105`).

### Troubleshooting

| Symptom | Likely cause |
|---|---|
| `AADSTS50011` redirect URI mismatch | The URL people open differs from the registered redirect URI (check https, host, `/auth/callback`) |
| `AADSTS9002326` cross-origin token redemption | Redirect URI registered under **Web** instead of **Single-page application** |
| `AADSTS65001` consent required | Admin consent (step 6) not granted |
| `AADSTS50105` not assigned | Working as intended, or the person needs assigning (step 7) |
| App says "not set up for PLM" | Signed in fine, but no PLM app role assigned |
| Every API call 401 right after sign-in | API log says why (`Rejected access token: …`): usually a custom Application ID URI not set in `ENTRA_API_SCOPE`, or a wrong tenant/client ID |
| 503 "Cannot reach Microsoft sign-in" | API server cannot reach `login.microsoftonline.com` (proxy/firewall) |

## Trying it without a tenant (developers)

`scripts/mock-entra/server.mjs` is a dev-only stand-in for Entra (Node, no dependencies,
localhost only) with four test people: an engineer, two approvers and one with no role.

```bash
node scripts/mock-entra/server.mjs        # prints the AUTH_MODE / ENTRA_* values to use
# run the API with those values (cargo run, or docker-compose.dev.yml), then
cd frontend && npm run dev                # http://localhost:5173
```

The API accepts a plain-http authority only on `localhost`/`127.0.0.1`, so the mock can
never be pointed at from a real deployment by mistake. The backend tests
(`backend/tests/entra_auth_tests.rs`) run their own mock in CI.

## Known limits and decisions to confirm

- **One app registration** for both the web app and its API (simplest for IT). Two
  registrations (SPA + API) also work: hand back the SPA's client ID as `ENTRA_CLIENT_ID`
  and set `ENTRA_API_SCOPE` to the API's scope **(we would need a small change to accept
  the API's client ID as the token audience; ask us first)**.
- **Roles are two app roles** (Engineer, Approver). There is no admin or read-only role yet.
- New users get their role as their job title in the app (there is no title claim by default).
- **Demo users are hidden** once sign-in is on, and people show up in approver pickers only
  after they have signed in once. The seeded demo records stay and still show the demo
  users' names in their history.
- Tokens are kept in the browser tab's session storage and cleared when the tab closes.
  Sign-out ends the Microsoft session too. Removing someone's access in Entra stops them at
  their next token refresh (about an hour at most), not instantly.
