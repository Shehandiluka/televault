# API & IPC Contracts

## Phase 1: CLI (`televault`)
Global: `--db <path>` (default `televault.db`), `--password-stdin`. Password never on argv.

| Command | Effect |
|---|---|
| `init` | create vault (asks password twice) |
| `add-target --name N --path P [--type local\|external_hdd] [--chunk-kib 8192]` | register destination, write marker + vault.tvk |
| `targets` | list destinations |
| `scan <dir>` / `run` / `backup <dir>` | scan, run jobs, or both |
| `status` / `jobs` / `versions` | dashboard, job list, version list with verified-target counts |
| `pause\|resume\|cancel\|retry <job>` | job control (no password needed; works while engine runs) |
| `restore --version V --out DIR` | verified restore |
| `restore-resume <job>` | resume an interrupted restore |
| `recover --target-path DIR --out DIR` | disaster recovery without DB |
Exit code 0 on success; errors print `error [CODE]: message` (CODE = stable `ErrorCode`).

## Phase 2: Windows Named Pipe (design)
Pipe `\\.\pipe\TeleVault.v1.<user-SID>`, ACL: current user SID + SYSTEM only; reject remote clients (`PIPE_REJECT_REMOTE_CLIENTS`). Length-prefixed UTF-8 JSON frames (max 1 MiB).
```json
{ "protocol_version": 1, "request_id": "uuid", "command": "backup.pause",
  "payload": { "job_id": "uuid" }, "timestamp": "RFC3339" }
{ "protocol_version": 1, "request_id": "uuid", "result": { }, "error_code": null,
  "error_message": null, "timestamp": "RFC3339" }
```
Command allowlist: `dashboard.get, assets.list, assets.get, jobs.list, storage.status, backup.start, backup.pause, backup.resume, backup.cancel, backup.retry, restore.create, restore.list, restore.resume, targets.add, vault.unlock, devices.pair, devices.revoke`. Unknown commands ⇒ `INVALID_INPUT`. Secrets (password) only in `vault.unlock`, never logged.

## Phase 4: Mobile local service (logical, in-process via UniFFI — no HTTP server)
`GET /local/dashboard · /local/assets · /local/assets/{id} · /local/backup/jobs · /local/storage/status · /local/restore/jobs` · `POST /local/backup/start|pause|resume · /local/restore/create · /local/devices/pair|revoke` map 1:1 to the same engine calls as the pipe commands.
