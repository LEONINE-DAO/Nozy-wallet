# Transaction Endpoints

## `POST /api/transaction/send`

Shielded Orchard send.

Body (typical):

```json
{
  "recipient": "u1…",
  "amount": 0.0001,
  "memo": "optional",
  "password": "…",
  "zebra_url": "optional override"
}
```

Response: `{ "success": true, "txid": "…" }` or error with message/code.

## Send guards

Same as CLI:

- Witness lag limit
- Sync-to-tip recommendations
- Insufficient funds
- Invalid unified address

## Confirmations

Use Zebrad `getrawtransaction` or explorer; optional CLI `check-confirmations`.

## History

`GET /api/transaction/history` returns sent and received rows for this wallet.

Filter deposits to one diversified address:

```
GET /api/transaction/history?address=<shielded_address>
```

Each received row includes `deposit_address` and `my_addresses` as unified addresses. A memo is optional; the address identifies the deposit. The amount is only the notes paid to that Orchard receiver. A `t1` query is rejected.

CLI: `nozy history` for sends, `nozy history --address <shielded_address>` for deposits to one address.

See [Transaction Commands](../cli/transaction-commands.md).
