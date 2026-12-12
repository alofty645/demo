#!/usr/bin/env node
// Mock Microsoft Entra ID for local development and demos. DEV ONLY.
//
// Speaks just enough of Entra's v2.0 endpoints for the PLM app's sign-in:
// discovery, authorize (a page where you pick a test person), token
// (authorization code with PKCE, and refresh), signing keys, and sign-out.
// Keys are generated at start-up and never leave this process. It listens on
// 127.0.0.1 only, and the API accepts a plain-http authority only on localhost.
//
//   node scripts/mock-entra/server.mjs            # port 9400
//   MOCK_ENTRA_PORT=9500 node scripts/mock-entra/server.mjs
//
// Then run the API with the settings this prints (see docs/entra-id-setup.md).
// No dependencies: Node 20+ only.

import { createServer } from 'node:http'
import { createHash, generateKeyPairSync, randomBytes, randomUUID, sign } from 'node:crypto'

const PORT = Number(process.env.MOCK_ENTRA_PORT || 9400)
const TENANT = '00000000-0000-4000-8000-00000000e1d0'
const CLIENT = '00000000-0000-4000-8000-00000000c11e'
const BASE = `http://localhost:${PORT}`
const AUTHORITY = `${BASE}/${TENANT}/v2.0`
const SCOPE = `api://${CLIENT}/access_as_user`

const PEOPLE = [
  { oid: 'mock-oid-casey', name: 'Casey Morgan', email: 'casey@example.test', roles: ['PLM.Engineer'] },
  { oid: 'mock-oid-riley', name: 'Riley Brooks', email: 'riley@example.test', roles: ['PLM.Approver'] },
  { oid: 'mock-oid-drew', name: 'Drew Patel', email: 'drew@example.test', roles: ['PLM.Approver'] },
  { oid: 'mock-oid-quinn', name: 'Quinn Avery (no PLM role)', email: 'quinn@example.test', roles: [] },
]

const { privateKey, publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048 })
const KID = randomBytes(8).toString('hex')
const JWK = { ...publicKey.export({ format: 'jwk' }), kid: KID, use: 'sig', alg: 'RS256' }

const codes = new Map() // code -> { person, clientId, redirectUri, challenge, nonce }
const refreshTokens = new Map() // token -> person

const b64url = (buf) => Buffer.from(buf).toString('base64url')

function jwt(claims) {
  const header = b64url(JSON.stringify({ alg: 'RS256', typ: 'JWT', kid: KID }))
  const body = b64url(JSON.stringify(claims))
  const signature = sign('sha256', Buffer.from(`${header}.${body}`), privateKey)
  return `${header}.${body}.${b64url(signature)}`
}

function tokensFor(person, nonce) {
  const now = Math.floor(Date.now() / 1000)
  const common = {
    iss: AUTHORITY,
    tid: TENANT,
    oid: person.oid,
    sub: `sub-${person.oid}`,
    name: person.name,
    preferred_username: person.email,
    iat: now,
    nbf: now,
    exp: now + 3600,
    ver: '2.0',
  }
  const refresh = randomBytes(24).toString('base64url')
  refreshTokens.set(refresh, person)
  return {
    token_type: 'Bearer',
    scope: `${SCOPE} openid profile offline_access`,
    expires_in: 3600,
    access_token: jwt({ ...common, aud: CLIENT, azp: CLIENT, scp: 'access_as_user', roles: person.roles }),
    id_token: jwt({ ...common, aud: CLIENT, ...(nonce ? { nonce } : {}) }),
    refresh_token: refresh,
  }
}

function send(res, status, body, headers = {}) {
  const isJson = typeof body !== 'string'
  res.writeHead(status, {
    'Content-Type': isJson ? 'application/json' : 'text/html; charset=utf-8',
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Headers': 'Content-Type',
    'Cache-Control': 'no-store',
    ...headers,
  })
  res.end(isJson ? JSON.stringify(body) : body)
}

const escapeHtml = (s) =>
  String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`)

function readBody(req) {
  return new Promise((resolve) => {
    let data = ''
    req.on('data', (chunk) => (data += chunk))
    req.on('end', () => resolve(new URLSearchParams(data)))
  })
}

function pickPage(params) {
  const hidden = [...params].map(
    ([k, v]) => `<input type="hidden" name="${escapeHtml(k)}" value="${escapeHtml(v)}">`
  )
  const buttons = PEOPLE.map(
    (p, i) =>
      `<button name="person" value="${i}">${escapeHtml(p.name)}<small>${escapeHtml(
        p.roles.join(', ') || 'no role'
      )}</small></button>`
  )
  return `<!doctype html><title>Mock sign-in</title>
<style>body{font-family:system-ui;background:#f3f2f1;display:grid;place-items:center;height:100vh;margin:0}
main{background:#fff;padding:32px 40px;box-shadow:0 2px 6px #0003;width:360px}
h1{font-size:20px;margin:0 0 4px}p{color:#605e5c;font-size:13px;margin:0 0 20px}
button{display:flex;justify-content:space-between;width:100%;padding:10px 12px;margin:6px 0;border:1px solid #8a8886;background:#fff;cursor:pointer;font-size:14px}
button:hover{background:#f3f2f1}small{color:#605e5c}</style>
<main><h1>Mock sign-in</h1><p>Development stand-in for Microsoft Entra ID. Pick who to sign in as.</p>
<form method="post" action="/${TENANT}/oauth2/v2.0/authorize">${hidden.join('')}${buttons.join('')}</form></main>`
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url, BASE)
  const path = url.pathname
  if (req.method === 'OPTIONS') return send(res, 204, '')

  if (path === `/${TENANT}/v2.0/.well-known/openid-configuration`) {
    return send(res, 200, {
      issuer: AUTHORITY,
      authorization_endpoint: `${BASE}/${TENANT}/oauth2/v2.0/authorize`,
      token_endpoint: `${BASE}/${TENANT}/oauth2/v2.0/token`,
      jwks_uri: `${BASE}/${TENANT}/discovery/v2.0/keys`,
      end_session_endpoint: `${BASE}/${TENANT}/oauth2/v2.0/logout`,
      response_types_supported: ['code'],
      code_challenge_methods_supported: ['S256'],
      id_token_signing_alg_values_supported: ['RS256'],
      scopes_supported: ['openid', 'profile', 'email', 'offline_access'],
    })
  }
  if (path === `/${TENANT}/discovery/v2.0/keys`) {
    return send(res, 200, { keys: [JWK] })
  }
  if (path === `/${TENANT}/oauth2/v2.0/authorize` && req.method === 'GET') {
    const p = url.searchParams
    if (p.get('client_id') !== CLIENT) return send(res, 400, '<p>Unknown client_id</p>')
    if (p.get('code_challenge_method') !== 'S256') return send(res, 400, '<p>PKCE (S256) required</p>')
    return send(res, 200, pickPage(p))
  }
  if (path === `/${TENANT}/oauth2/v2.0/authorize` && req.method === 'POST') {
    const p = await readBody(req)
    const person = PEOPLE[Number(p.get('person'))]
    const redirect = new URL(p.get('redirect_uri'))
    const code = randomBytes(16).toString('base64url')
    codes.set(code, {
      person,
      clientId: p.get('client_id'),
      redirectUri: p.get('redirect_uri'),
      challenge: p.get('code_challenge'),
      nonce: p.get('nonce'),
    })
    redirect.searchParams.set('code', code)
    if (p.get('state')) redirect.searchParams.set('state', p.get('state'))
    res.writeHead(302, { Location: redirect.toString() })
    return res.end()
  }
  if (path === `/${TENANT}/oauth2/v2.0/token` && req.method === 'POST') {
    const p = await readBody(req)
    const fail = (error) => send(res, 400, { error })
    if (p.get('grant_type') === 'authorization_code') {
      const entry = codes.get(p.get('code'))
      codes.delete(p.get('code'))
      if (!entry) return fail('invalid_grant')
      const verifier = p.get('code_verifier') || ''
      const challenge = createHash('sha256').update(verifier).digest('base64url')
      if (challenge !== entry.challenge) return fail('invalid_grant')
      if (p.get('client_id') !== entry.clientId || p.get('redirect_uri') !== entry.redirectUri) {
        return fail('invalid_grant')
      }
      return send(res, 200, tokensFor(entry.person, entry.nonce))
    }
    if (p.get('grant_type') === 'refresh_token') {
      const person = refreshTokens.get(p.get('refresh_token'))
      refreshTokens.delete(p.get('refresh_token'))
      if (!person) return fail('invalid_grant')
      return send(res, 200, tokensFor(person))
    }
    return fail('unsupported_grant_type')
  }
  if (path === `/${TENANT}/oauth2/v2.0/logout`) {
    const back = url.searchParams.get('post_logout_redirect_uri')
    res.writeHead(302, { Location: back || BASE })
    return res.end()
  }
  send(res, 404, { error: 'not_found', id: randomUUID() })
})

server.listen(PORT, '127.0.0.1', () => {
  console.log(`Mock Entra ID (DEV ONLY) on ${BASE}`)
  console.log('Run the API with:')
  console.log('  AUTH_MODE=entra')
  console.log(`  ENTRA_TENANT_ID=${TENANT}`)
  console.log(`  ENTRA_CLIENT_ID=${CLIENT}`)
  console.log(`  ENTRA_AUTHORITY=${AUTHORITY}`)
})
