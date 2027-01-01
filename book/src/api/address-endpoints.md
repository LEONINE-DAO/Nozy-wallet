# Address Endpoints

## `POST /api/address/generate`

Return the default Orchard receiving address (diversifier 0) for the active account.

Body may include `password` if wallet locked.

Response: `{ "address": "zu1…" }` (legacy `u1…` addresses still decode).

CLI equivalent: `nozy receive`.

Tauri: `generate_address`.

## `POST /api/address/new`

Issue the next diversified address on the same seed and account. Each call returns a fresh unified address. The wallet incoming viewing key detects payments to every issued address, including deposits with an empty memo.

Alias: `POST /api/generate/new_address`.

Body:

```json
{
  "password": "optional",
  "account": 0,
  "label": "optional local tag, for example a user id"
}
```

Response:

```json
{
  "address": "zu1…",
  "account": 0,
  "diversifier_index": 1,
  "label": "optional local tag"
}
```

Personal account 0 starts rotated diversifiers at 1. Business account 1 starts at 10_000_000 so invoice and gift-card diversifiers stay separate.

CLI: `nozy receive --new`.

## `GET /api/address/list`

List issued deposit addresses, including the default receive address once it has been generated.

Optional query: `?account=0`.

## Validation

Recipients for send must be unified addresses with Orchard receiver. Transparent addresses rejected.

See [Address Management](../user-guide/address-management.md).
