# Test-only signing keys

`oidc-key-*.pem` are throwaway RSA keys generated for `entra_auth_tests.rs`, which
runs a mock Entra ID (discovery document + JWKS) and signs access tokens with them.
They protect nothing and must never be used outside tests. `-a` and `-b` are
published by the mock (the `.jwk.json` files are their public halves); `-forged`
is never published, so tokens signed with it must be rejected.
