# NozyWallet REST API Server

REST API server for NozyWallet. This server wraps the Rust wallet backend and exposes it via HTTP endpoints for frontend applications.

**Prerequisites:** depends on **`zeaking`** with `lightwalletd`, which runs **`tonic-prost-build`** in `zeaking/build.rs`. Install **`protoc`** (e.g. Ubuntu/WSL: `sudo apt install protobuf-compiler`) or builds fail with *Could not find `protoc`*. See [`zeaking/README.md`](../zeaking/README.md).

**Shielded sends with Zebrad:** This API provides wallet HTTP and compact-sync routes. Orchard spends use local witness derivation with treestate checks. See [`ZEBRAD_SHIELDED_SEND_LIMIT.md`](../ZEBRAD_SHIELDED_SEND_LIMIT.md).

## Quick Start

**Localhost companion:** default bind is **`http://127.0.0.1:3000`**. Intended for same-machine extension / local apps — not a public hosted wallet API. See [`SEED_POLICY.md`](SEED_POLICY.md) and [`SECURITY_CONFIG.md`](SECURITY_CONFIG.md).

### Download from GitHub Releases

CLI tags attach companion binaries:

| Platform | Asset |
|----------|--------|
| Windows | `nozywallet-api-windows.exe` |
| Linux | `nozywallet-api-linux` |
| macOS Apple Silicon | `nozywallet-api-macos-arm` |
| macOS Intel | `nozywallet-api-macos-intel` |

From [Releases](https://github.com/LEONINE-DAO/Nozy-wallet/releases): download the asset, verify `.sha256` / `HASHES.txt`, then run (Windows: double-click or terminal; Unix: `chmod +x` then `./nozywallet-api-linux`).

### Operator start (extension / local apps)

1. Run **Zebrad** (RPC, typically `:8232`) and/or **lightwalletd** (typically `:9067`) as needed for your flow.
2. Start `nozywallet-api` (default `127.0.0.1:3000`). Optional: `LIGHTWALLETD_GRPC` if LWD is not on localhost.
3. Point the browser extension **API** tab (or your app) at `http://127.0.0.1:3000`.
4. Smoke: [`scripts/smoke-companion.ps1`](scripts/smoke-companion.ps1) / [`scripts/smoke-companion.sh`](scripts/smoke-companion.sh).

For locked-down local runs set `NOZY_PRODUCTION=true` and `NOZY_API_KEY=…` (required when production mode is on).

### Build from source

```bash
cd api-server
cargo build --release
cargo run
```

The server listens on **`http://127.0.0.1:3000`** by default (`NOZY_BIND_ADDR` to override; `0.0.0.0` requires `NOZY_API_KEY`).

Policy / parity: [`SEED_POLICY.md`](SEED_POLICY.md), [`PARITY.md`](PARITY.md), [`../browser-extension/COMPANION.md`](../browser-extension/COMPANION.md).

### Development

```bash
# Run in development mode with hot reload
cargo run

# Or use cargo watch for auto-reload
cargo install cargo-watch
cargo watch -x run
```

## 📋 API Endpoints

### Health Check
- `GET /health` - Server health check

### Wallet Endpoints
- `GET /api/wallet/exists` - Check if wallet exists
- `POST /api/wallet/create` - Create new wallet
- `POST /api/wallet/restore` - Restore wallet from mnemonic
- `POST /api/wallet/unlock` - Unlock wallet with password

### Address Endpoints
- `POST /api/address/generate` - Default receive address (diversifier 0)
- `POST /api/address/new` - Issue the next diversified deposit address (`POST /api/generate/new_address` is the same handler)
- `GET /api/address/list` - List issued deposit addresses
- `GET /api/transaction/history?address=<shielded_address>` - Deposits paid to one diversified address

### Balance Endpoints
- `GET /api/balance` - Get wallet balance

### Sync Endpoints
- `POST /api/sync` - Sync wallet with blockchain

  **Body (JSON):**

  | Field | Required | Description |
  |-------|----------|-------------|
  | `password` | If wallet encrypted | Unlock wallet for scan |
  | `start_height` | No | Start block for this sync (overrides checkpoint) |
  | `end_height` | No | End block; if omitted with `start_height`, scans to chain tip |
  | `zebra_url` | No | Override Zebra RPC URL for this sync |

  **Default** (password only): incremental from `last_scan_height + 1`, up to **1000 blocks** per call. Repeat until `already_synced: true`.

  **Read checkpoint:** `GET /api/config` → `last_scan_height`. There is no API to set checkpoint; use `start_height`/`end_height` for rescans, or edit config when the API is stopped.

  See [`docs/issues/api-sync-scan-height-response.md`](../docs/issues/api-sync-scan-height-response.md) for rescan patterns and config paths.

### lightwalletd (zeaking — canonical; Chrome/Edge companion)
These routes call **`zeaking::lwd`** in-process (same as Tauri and [`zeaking-ffi`](../zeaking-ffi) on mobile). Chromium MV3 extensions should **not** run gRPC/SQLite in the service worker; use this server on `127.0.0.1` from the extension ([`browser-extension/COMPANION.md`](../browser-extension/COMPANION.md)).

- `GET /api/lwd/info?lightwalletd_url=` — `GetLightdInfo` (optional query; env `LIGHTWALLETD_GRPC` or default `http://127.0.0.1:9067`)
- `GET /api/lwd/chain-tip?lightwalletd_url=` — chain tip height
- `POST /api/lwd/sync/compact` — body JSON `{ "start": u64, "end"?: u64, "lightwalletd_url"?: string, "db_path"?: string }` streams compact blocks to SQLite (default DB: wallet data dir `lwd_compact.sqlite`, or env `NOZY_LWD_DB`)

### Transaction Endpoints
- `POST /api/transaction/send` - Send transaction

### Gift cards
Same wallet as the CLI (`nozy gift-card`). The claim code is returned once by create and is not stored. `api.nozywallet.org` is this operator's wallet, not a shared mint.

- `POST /api/gift-cards` — body `{ "amount_zec": 0.01, "label"?: string, "password"?: string }`
- `GET /api/gift-cards?limit=50` — list cards without the claim code
- `GET /api/gift-cards/{id}`
- `POST /api/gift-cards/{id}/cancel` — cancel an unclaimed record. A paid card must be redeemed
- `POST /api/gift-cards/redeem` — body `{ "claim_code": "NZGC-…", "password"?: string }`. The network fee comes out of the card

### Config Endpoints
- `GET /api/config` - Get configuration
- `POST /api/config/zebra-url` - Set Zebra URL
- `POST /api/config/theme` - Set theme
- `POST /api/config/test-zebra` - Test Zebra connection

### Proving Endpoints
- `GET /api/proving/status` - Check proving parameters status
- `POST /api/proving/download` - Download proving parameters

## 📝 Example Requests

### Create Wallet
```bash
curl -X POST http://localhost:3000/api/wallet/create \
  -H "Content-Type: application/json" \
  -d '{"password": "optional_password"}'
```

### Get Balance
```bash
curl http://localhost:3000/api/balance
```

### Sync Wallet
```bash
# Incremental (up to 1000 blocks per call)
curl -X POST http://localhost:3000/api/sync \
  -H "Content-Type: application/json" \
  -d '{"password": "wallet_password"}'

# Rescan a block range
curl -X POST http://localhost:3000/api/sync \
  -H "Content-Type: application/json" \
  -d '{
    "password": "wallet_password",
    "start_height": 3050000,
    "end_height": 3051000
  }'
```

### Send Transaction
```bash
curl -X POST http://localhost:3000/api/transaction/send \
  -H "Content-Type: application/json" \
  -d '{
    "recipient": "u1...",
    "amount": 0.1,
    "memo": "Optional memo",
    "password": "wallet_password"
  }'
```

## 🔧 Configuration

The API server uses the same wallet data directory as the CLI:
- Wallet data: `wallet_data/`
- Config: `wallet_data/config.json`

## 🔒 Security Features

The API server includes comprehensive security features:

### ✅ Implemented Security Features

1. **API Key Authentication** (Optional)
   - Set `NOZY_API_KEY` environment variable to enable
   - Supports `X-API-Key` header or `Authorization: Bearer <key>` format
   - Health check endpoint excluded from authentication

2. **Rate Limiting**
   - Configurable via `NOZY_RATE_LIMIT_REQUESTS` (default: 100)
   - Time window via `NOZY_RATE_LIMIT_WINDOW` (default: 60 seconds)
   - Returns `429 Too Many Requests` when exceeded
   - Includes rate limit headers in responses

3. **Input Validation**
   - All endpoints validate input data
   - Address validation (shielded addresses only)
   - Amount validation (0 < amount <= 21M ZEC)
   - Mnemonic validation (12/15/18/21/24 words)
   - URL and theme validation

4. **Security Headers**
   - X-Content-Type-Options: nosniff
   - X-Frame-Options: DENY
   - X-XSS-Protection: 1; mode=block
   - Content-Security-Policy
   - Permissions-Policy
   - Referrer-Policy

5. **CORS Configuration**
   - Development: Allows localhost origins dynamically
   - Production: Restricted to specific origins via `NOZY_CORS_ORIGINS`
   - Environment-based configuration

6. **Request Logging**
   - All requests logged with method, path, IP, status, and duration
   - Structured logging for monitoring

### Configuration

See [SECURITY_CONFIG.md](SECURITY_CONFIG.md) for detailed security configuration options.

### Production Deployment

⚠️ **For production use**:
1. Set `NOZY_API_KEY` with a strong, random key
2. Set `NOZY_PRODUCTION=true`
3. Configure `NOZY_CORS_ORIGINS` with your frontend URLs
4. Use HTTPS (configure reverse proxy like Nginx)
5. Review and adjust rate limits based on traffic

## 🐛 Troubleshooting

### Port Already in Use
```bash
# Find process using port 3000
lsof -i :3000  # macOS/Linux
netstat -ano | findstr :3000  # Windows

# Kill the process or change port in main.rs
```

### Wallet Not Found
Make sure you're running from the project root directory where `wallet_data/` exists.

### CORS Issues
- Development: CORS allows localhost origins automatically
- Production: Set `NOZY_CORS_ORIGINS` environment variable with comma-separated allowed origins
- See [SECURITY_CONFIG.md](SECURITY_CONFIG.md) for details

## 📚 Dependencies

- **axum**: HTTP web framework
- **tokio**: Async runtime
- **tower-http**: Middleware (CORS, tracing)
- **serde**: Serialization
- **nozy**: Local wallet library (from parent directory)

## 🚀 Production Deployment

1. Build release binary:
   ```bash
   cargo build --release
   ```

2. Run as service (systemd example):
   ```ini
   [Unit]
   Description=NozyWallet API Server
   After=network.target

   [Service]
   Type=simple
   User=nozywallet
   WorkingDirectory=/opt/nozywallet
   ExecStart=/opt/nozywallet/api-server/target/release/nozywallet-api
   Restart=always

   [Install]
   WantedBy=multi-user.target
   ```

3. Use reverse proxy (nginx) for HTTPS and load balancing

