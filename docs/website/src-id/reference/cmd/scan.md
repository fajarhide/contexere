# `contexere scan`

Mencari kunci yang sudah dikirim agent Anda ke penyedia model.

```sh
contexere scan
contexere scan --agent claude --since 2026-11-01
```

Agent yang membaca file `.env`, atau perintah yang mencetak token, menaruh nilai itu
di transkrip, dan transkrip itulah yang diterima penyedia. `scan` membaca transkrip
tersebut dan melaporkan rahasia apa yang ada di dalamnya. Ia tidak pernah mencetak
nilainya. Satu temuan berisi jenis (`aws`, `github`, `private key`) dan sidik jari,
ditambah di bagian sesi mana ia muncul dan rentang tanggalnya.

Ia hanya membaca. Ia tidak menghapus, menyamarkan, atau merotasi apa pun.

## Flag

| flag | efek |
|---|---|
| `--agent <nama>` | `claude`, `codex`, `gemini` atau `all` (bawaan `all`) |
| `--since <tanggal>` | Hanya sesi pada atau setelah `YYYY-MM-DD` |
| `--session <file>` | Pindai satu file transkrip |
| `--report <file>` | Tempat menulis laporan (bawaan `~/.contexere/scan/<tanggal>.md`) |
| `--json` | Keluaran untuk mesin; `report` berisi path laporan, atau `null` bila laporan gagal ditulis |
| `--help`, `-h` | Bantuan |

## Yang dibaca

Sesi Claude Code di `~/.claude/projects` (dan `CLAUDE_CONFIG_DIR` bila diatur), sesi
Codex di `~/.codex/sessions`, dan sesi Gemini di `~/.gemini/tmp`. Claude Code adalah
format yang jadi sasaran utamanya. Codex dan Gemini bersifat upaya terbaik: penelusurannya
generik, jadi perubahan format di sisi mereka bisa menyembunyikan temuan tanpa
memunculkan galat. Baris pertama keluaran menyebut berapa sesi yang dipindai per agent,
dan agent mana yang tidak ditemukan atau tidak bisa dibaca.

## Membaca keluarannya

**Temuan.** Setiap rahasia yang sampai ke penyedia jadi satu baris: jenis, sidik jari,
jalur yang dilaluinya (hasil tool, prompt yang ditempel), jumlah sesi dan tanggalnya,
lalu langkah untuk jenis kunci itu. Rotasi di tempat kunci diterbitkan. Bila nilainya
sama dengan yang tersimpan di file `.env` atau file kredensial di home, baris itu
menyebut file-nya.

**Kunci publik.** Kunci yang memang untuk dibagikan, seperti publishable key, dicantumkan
terpisah di bawah judulnya sendiri dan tidak perlu tindakan.

**Diblokir sebelum terkirim.** Nilai yang hanya muncul di prompt yang ditolak hook Anda
tetap di mesin ini. Ia dicantumkan terpisah, tidak membuat pemindaian gagal, dan tetap
dihitung sebagai temuan bila nilai yang sama muncul di tempat lain.

**Sudah diabaikan.** Sidik jari yang sudah Anda terima dihitung dan disebut di akhir,
dan tidak membuat pemindaian gagal.

Sidik jari adalah hash pendek, jadi Anda bisa membedakan dua kunci dan mengabaikan
salah satunya tanpa laporan pernah menyimpan kuncinya.

## Kode keluar

| kode | arti |
|---|---|
| `0` | Tidak ada yang perlu ditindak: tanpa temuan, atau hanya kunci publik, nilai yang hanya diblokir dan yang diabaikan. Bila transkrip suatu agent tidak bisa dibaca, baris terakhir menyebut agent itu belum diperiksa |
| `1` | Ada setidaknya satu rahasia yang perlu ditindak |
| `2` | Flag atau nilai salah, file `--session` yang tidak bisa dibaca, bagian `[scan]` yang tidak valid, atau `config.toml` yang bukan TOML valid (pemindaian berhenti, bukan membuang daftar abaikan Anda) |

## Mengabaikan sidik jari

Tambahkan ke `~/.contexere/config.toml` setelah kunci dirotasi atau Anda memutuskan
ia aman. `date` dan `note` opsional.

```toml
[scan]
known_sources = ["~/project"]

[[scan.ignore]]
fp = "3fa9c2d1"
date = "2026-12-04"
note = "sudah dirotasi"
```

`known_sources` berisi folder yang dicari untuk file `.env`, supaya Anda tahu bila nilai
yang bocor masih Anda pakai. Tanpanya, yang dicari adalah direktori saat ini serta
`~/project`, `~/code` dan `~/src`. Sidik jari di bawah `ignore` pada
`~/.config/no-leaky/config.json` juga dihormati, jadi satu daftar melayani kedua alat.
