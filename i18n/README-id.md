<div align="center">
  <img src="../media/logo.png" alt="Logo Contexere" width="160" />

<h1>Contexere</h1>
<p align="center">
    <em><b>Agent AI kamu, sama di environment mana pun: workflow, tools, dan aksesnya ikut, dan key-nya tidak pernah sampai ke agent.</b> Itu arah yang dituju. Hari ini ia memperkecil output tool yang bising, melipat apa yang sudah dibaca agent, dan menyamarkan kredensial pada output yang ia tulis ulang. Tidak ada yang hilang.</em>
</p>

[🇺🇸 English](../README.md) | [🇯🇵 日本語](README-ja.md) | [🇨🇳 简体中文](README-zh.md) | [🇸🇦 العربية](README-ar.md) | [🇮🇩 Bahasa Indonesia](README-id.md) | [🇻🇳 Tiếng Việt](README-vi.md) | [🇰🇷 한국어](README-ko.md)

[![CI](https://github.com/fajarhide/contexere/actions/workflows/ci.yml/badge.svg)](https://github.com/fajarhide/contexere/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/fajarhide/contexere)](https://github.com/fajarhide/contexere/releases)
[![License: Apache 2.0](https://img.shields.io/github/license/fajarhide/contexere)](https://github.com/fajarhide/contexere/blob/main/LICENSE)
</br></br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../media/contexere-poster-dark.png" />
  <img src="../media/contexere-poster-light.png" alt="Contexere sebagai satu lapisan yang menenun Claude Code, Codex, Cursor, Gemini CLI, OpenClaw, Hermes, Pi dan VS Code. Reduce sudah tersedia; skill, key dan memori sedang menyusul." width="820" />
</picture>
<br/><br/>
<img src="../media/demo-keys.gif" alt="File .env dibaca apa adanya, lalu lewat Contexere dengan setiap key diganti [REDACTED]; satu key dipindah ke vault dan diberikan ke program tanpa ditampilkan; contexere scan menemukan key yang sudah terkirim di sesi sebelumnya" width="820" />
<p><sub>Output asli, key palsu: <a href="../media/demo-keys.tape">media/demo-keys.tape</a>. Contexere menyembunyikan apa yang dibaca model, tapi tidak menghentikan key yang dikirim lewat jaringan. Perintah vault hadir di 0.10.0.</sub></p>
</div>

---

> OMNI sekarang bernama **Contexere**, bahasa Latin untuk "menenun bersama" dan akar kata "context". 0.9.0 menghapus perintah `omni` dan nama lama lainnya; kalau masih ada agent yang memanggil `omni`, jalankan `contexere init --<host>` untuknya. Data Anda pindah sendiri ke `~/.contexere`.

## Ke mana arahnya

Tujuannya: bawa Contexere ke VPS atau laptop baru, dan agent Anda langsung paham workflow-nya, dengan akses ke server MCP dan API tetap berjalan. Key di balik akses itu tidak pernah diperlihatkan ke agent, jadi tidak pernah bocor. Di sekelilingnya ada skill yang cukup diatur sekali untuk semua agent, dan memori yang terbawa lintas agent dan mesin. Bagian itu sedang dikerjakan. Yang tersedia hari ini adalah bagian pertamanya, lapisan konteks dan token yang dijelaskan di bawah.

## Kenapa

Agent coding membaca semua yang dicetak sebuah perintah: progress bar, hash layer, file yang sepuluh menit lalu sudah ia baca. Setiap byte ditagih dan memakan ruang yang dibutuhkan agent untuk pekerjaan sebenarnya.

Contexere membuang apa yang tidak dibutuhkan model, sebelum model membacanya. Tidak ada yang dihapus: apa pun yang ia buang tetap ada di mesin kamu, dan satu perintah mengembalikannya.

## Fitur

- Agent membaca file yang sudah pernah dibacanya: mengirim satu baris berisi handle, bukan file-nya lagi.
- Menjalankan build atau test yang bising: menyimpan hasil dan kegagalannya, membuang noise progress.
- Mencetak token atau password pada output yang ia tulis ulang: menggantinya dengan `[REDACTED]` sebelum model melihatnya.
- Perintah gagal: diteruskan persis seperti yang dicetak, supaya error yang sebenarnya sampai ke agent. Sebagian besar jalur tetap menyensor output perintah yang gagal seperti output lain (`contexere exec`, MCP `contexere_run`, post-tool hook). Celahnya ada di Claude Code: exit code bukan nol memicu `PostToolUseFailure`, yang handler-nya tidak bisa menulis ulang output host, dan Claude Code tidak mendapat rewrite pre-hook, jadi kredensial yang dicetak perintah gagal di sana sampai ke agent.
- Membaca JSON, YAML atau CSV: dibiarkan byte demi byte.
- `contexere doctor` memeriksa bahwa Hook tiap agent berjalan dan melakukan redaksi. `--mcp` menjalankan tiap MCP server stdio dan memeriksa server itu menjawab, dan ia membaca apakah Claude Code dan Codex menyalakan masking kunci bawaannya (sebuah pengaturan, bukan bukti kuncinya tetap tersembunyi).
- `contexere scan` menampilkan kunci yang sudah terlanjur dikirim agent kamu ke AI, lewat sidik jari, tidak pernah kuncinya sendiri.

Biayanya sekitar 21 ms per perintah. Penghematan tergantung pada apa yang dikerjakan agent kamu; jalankan `contexere stats` untuk angka kamu sendiri. Metode dan angka lengkap ada di [halaman benchmark](https://omni.weekndlabs.com/docs/develop/benchmarks).

## Instalasi

```bash
brew install fajarhide/tap/contexere
```

Di Mac Apple silicon, perintah ini sekaligus memasang aplikasi desktop, dan `brew upgrade fajarhide/tap/contexere` menjaga keduanya di versi yang sama. Buka dengan `contexere app`.

<img src="../media/demo-keys-vault.png" alt="Layar Vault di aplikasi desktop: dua key hanya dengan namanya, kapan terakhir dipakai, dan satu pembacaan yang ditahan guard" width="720" />

| Di mana | Perintah |
|---|---|
| macOS, Linux, WSL | `curl -fsSL omni.weekndlabs.com/install \| bash` |
| Windows (PowerShell) | `irm omni.weekndlabs.com/install.ps1 \| iex` |

0.9.0 tidak lagi memasang perintah `omni`. Agent yang hook-nya masih memanggilnya perlu `contexere init --<host>`.

Di dalam Claude Code, `/plugin marketplace add fajarhide/contexere` lalu `/plugin install contexere@omni` menambahkan skill yang memasang dan memeriksanya untuk Anda.

## Penggunaan

```bash
contexere init      # pilih agent kamu: Claude Code, Codex, Cursor, VS Code dan lainnya (`--plan` untuk pratinjau)
contexere doctor    # periksa keterpasangannya, atau `contexere doctor --fix`
contexere stats     # apa yang dihemat Contexere di riwayat kamu sendiri
contexere scan      # kunci yang sudah terkirim ke AI, dan apa yang perlu diganti
```

<img src="../media/doctor.svg" alt="contexere doctor: each agent's hooks are run with a canary credential to prove they fire and redact" width="720" />

Setelah `init`, Hook berjalan sendiri. Tidak ada yang perlu diberi awalan.

## Agent yang didukung

| Tier | Agent |
|---|---|
| **Full** (menulis ulang output tool sebelum model membacanya) | Claude Code, Codex CLI, Gemini CLI, OpenClaw, Hermes, Pi, Aider (lewat `cmd \| contexere`) |
| **Handoff-first** (memendekkan apa yang dijalankan agent lewat `contexere_run`) | Cursor, Windsurf |
| **MCP-only** (memori dan recall, plus `contexere_run`) | Cline, Roo, OpenCode, VS Code, Zed, Copilot, Antigravity |

Codex hanya menjalankan hook yang ia percaya: setelah `contexere init --codex`, jalankan `codex` sekali dan setujui hook-nya ([#359](https://github.com/fajarhide/contexere/issues/359)).

## Dokumentasi

- [Manual](https://omni.weekndlabs.com/docs)
- [CHANGELOG.md](../CHANGELOG.md)

## Kontribusi

Issue dan pull request diterima. Mulai dari [CONTRIBUTING.md](../CONTRIBUTING.md).

## Keamanan

Jangan buka issue publik. [Laporkan secara privat](https://github.com/fajarhide/contexere/security/advisories/new); rinciannya ada di [SECURITY.md](../SECURITY.md).

## Lisensi

[Apache License 2.0](../LICENSE).
