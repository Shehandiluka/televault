# Recovery Guide

## What you need
* **Any one** backup destination folder (PC folder, external drive, later Telegram/NAS) — it contains `vault.tvk` and the encrypted objects.
* **Your vault password.** Without it (and, from Phase 7, without the Recovery Kit key) nobody — including the developer — can decrypt the data. This is intentional.

## Scenarios
| Situation | What to do |
|---|---|
| PC died / database lost / app reinstalled | `televault recover --target-path <destination> --out <folder>`; enter password. Every file is verified (SHA-256) before it appears. |
| Phone lost | Backups are unaffected. From the PC (or a newly paired device, P5) restore normally. Revoke the lost device (P5). |
| One destination corrupted or unplugged | Restore picks another destination with a verified copy automatically. |
| Restore interrupted | `televault restore-resume <job-id>` continues from the last written chunk. |
| "error [WRONG_PASSWORD]" | Password is wrong. There is no reset. |
| "error [INTEGRITY_FAILED]" | That copy is damaged; nothing incorrect was written under the final name. Try another destination. |

## Tested procedure (automated)
`disaster_recovery_without_database` (engine) and `cli_recover_without_database_and_wrong_password` (process-level) delete the database, recover from the destination folder with the password, and compare bytes; a wrong password is rejected.

## Recommendation
Keep at least two destinations (e.g. PC folder + external HDD), keep the external HDD disconnected when not backing up, and write the password down and store it physically safe. Phase 7 adds a printable Recovery Kit.
