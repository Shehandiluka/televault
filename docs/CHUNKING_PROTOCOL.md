# Chunking Protocol (v1)

## 1. Layout
* Fixed-size chunks per file version. `chunk_count = ceil(size / chunk_size)`; the last chunk may be short; an empty file has 0 chunks.
* `chunk_size` ∈ [64 KiB, 256 MiB]. Default **8 MiB** (configurable per target; 16–64 MiB is reasonable for local disks and will be evaluated for Telegram in Phase 3).
* The layout is fixed when the version is created and recorded in the DB and the manifest. All destinations store the same chunk layout.
* No global file-size limit. Tested: 0 B … 10 GiB end to end; chunk arithmetic tested to 2 TiB.

## 2. Reading
`ChunkReader` seeks to `index × chunk_size` and fills a reusable buffer of exactly one chunk. Short reads (file truncated since the scan) are an error (`SOURCE_CHANGED`), never silently accepted. Memory per job ≈ 2 × chunk size.

## 3. Encrypted chunk object
```
header  = "TVC1" | protocol_version:u16be | key_version:u32be | nonce[12]       (22 bytes)
object  = header | AES-256-GCM(DEK, nonce, plaintext, AAD) | tag[16]
AAD     = "televault/chunk/v1" | header | asset_id[16] | version_id[16]
          | chunk_index:u64be | plaintext_len:u64be
```
* Overhead per chunk: 38 bytes.
* The AAD binds the chunk to its asset, version, position and length: swapping, re-ordering, moving between files, or truncating chunks fails authentication. Including the header in the AAD authenticates the nonce and key version too.
* The object is self-describing (magic, version, nonce) for recovery tooling; the binding values come from the manifest.

## 4. Per-chunk metadata (table `chunks`)
chunk id · version id · index · file offset · plaintext length · plaintext SHA-256 · ciphertext SHA-256 (of the whole object) · ciphertext size · nonce · auth tag · key version. Per destination (`backup_copies`): remote locator · status · attempts · last error · verified_at.

## 5. Nonces
* DEK is random **per file version**, so the number of AES-GCM invocations per key is ≤ chunk count + 1 (manifest) — far below the 2^32 limit NIST SP 800-38D §8.3 sets for random 96-bit nonces.
* New chunks get a fresh 96-bit nonce from the OS CSPRNG. The DB enforces `UNIQUE(version_id, nonce)`.
* **Second destination / re-upload of a damaged copy**: the stored nonce is reused only to recreate the *byte-identical* object for *byte-identical* plaintext. The engine re-hashes the plaintext and refuses (`SOURCE_CHANGED`) if it differs, then checks the recreated ciphertext hash equals the stored one. Encrypting the same plaintext under the same key+nonce+AAD reveals nothing new (it is the same ciphertext), so this is not nonce misuse.
* An orphan object from a crash between upload and commit was encrypted with a nonce that was never recorded; on resume the chunk is re-encrypted with a *new* nonce and the orphan is atomically replaced at the same key. Its plaintext was the same chunk, so no two different plaintexts are ever exposed under one nonce *in the catalog*; the orphan's ciphertext is overwritten.

## 6. Provider constraints
`StorageCapabilities.max_object_size` lowers the effective chunk size (with a 1 MiB + overhead safety margin). A destination that cannot hold an existing version's chunk size fails with `STORAGE_TOO_LARGE` (Phase 3 adds automatic fallback to another destination).
